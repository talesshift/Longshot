//! Link's horizontal attention direction override (`player.setAttentionDirection`, `player.clearAttentionDirection`).
//!
//! When a mod sets a yaw (degrees in Link's yaw convention: `0` toward `+z`, `90` toward `+x`), worker-thread callbacks
//! at `player.attentionBasis`, `player.attentionBasisOther`, and `player.attentionScore` replace Link's horizontal
//! forward direction while leaving actor-owned attention zones (chests, signs, NPCs) untouched. When no mod sets an
//! override, each callback returns immediately after a single atomic load.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::actor;
use crate::layout::player as layout;

/// The most mods that may set an attention direction at once.
pub const ATTENTION_DIR_MAX: usize = 64;

/// Active horizontal attention direction override, shared lock-free between the main thread and worker-thread hooks.
struct AttentionDirState {
    on: AtomicBool,
    /// Packed `fx: f32` (low 32 bits) and `fz: f32` (high 32 bits).
    xz: AtomicU64,
}

impl AttentionDirState {
    const fn new() -> Self {
        Self { on: AtomicBool::new(false), xz: AtomicU64::new(0) }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static ATTENTION_DIR: AttentionDirState = AttentionDirState::new();

#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static ATTENTION_DIR: AttentionDirState = const { AttentionDirState::new() };
}

fn with_attention_dir<R>(f: impl FnOnce(&AttentionDirState) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&ATTENTION_DIR)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        ATTENTION_DIR.with(f)
    }
}

fn pack_xz(fx: f32, fz: f32) -> u64 {
    u64::from(fx.to_bits()) | (u64::from(fz.to_bits()) << 32)
}

fn unpack_xz(bits: u64) -> [f32; 2] {
    [f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32)]
}

/// Whether this build places all attention direction sites (`player.attentionBasis`, `player.attentionBasisOther`,
/// `player.attentionScore`).
#[must_use]
pub fn attention_direction_available() -> bool {
    game_sites::placed("player.attentionBasis")
        && game_sites::placed("player.attentionBasisOther")
        && game_sites::placed("player.attentionScore")
}

/// Publishes the mods' winning horizontal attention direction (`yaw_deg`: 0 toward +z, 90 toward +x) or clears it.
pub fn set_attention_direction(_main: &game_sites::MainThread, yaw_deg: Option<f64>) {
    with_attention_dir(|s| match yaw_deg {
        Some(yaw) if yaw.is_finite() => {
            let (sy, cy) = yaw.to_radians().sin_cos();
            s.xz.store(pack_xz(sy as f32, cy as f32), Ordering::Relaxed);
            s.on.store(true, Ordering::Release);
        }
        _ => s.on.store(false, Ordering::Release),
    });
}

/// Resets the fake game's attention direction state at world start.
#[cfg(feature = "fake")]
pub fn fake_reset_attention_direction() {
    with_attention_dir(|s| {
        s.on.store(false, Ordering::Relaxed);
        s.xz.store(0, Ordering::Relaxed);
    });
}

/// Current active horizontal forward unit vector `[fx, fz]`, if any mod sets it. Lock-free, any thread.
#[must_use]
pub fn attention_direction() -> Option<[f32; 2]> {
    with_attention_dir(|s| {
        if !s.on.load(Ordering::Acquire) {
            return None;
        }
        let [fx, fz] = unpack_xz(s.xz.load(Ordering::Relaxed));
        if !fx.is_finite() || !fz.is_finite() {
            return None;
        }
        let len2 = fx * fx + fz * fz;
        ((len2 - 1.0).abs() <= 1e-3).then_some([fx, fz])
    })
}

/// Replaces `v0..v2` rotation columns with the horizontal basis for `[fx, fz]`, preserving lane 3 (receiver position).
pub fn apply_attention_basis(g: &mut guest::GuestCtx<'_>, dir: Option<[f32; 2]>, receiver_is_link: bool) {
    if !receiver_is_link {
        return;
    }
    let Some([fx, fz]) = dir else { return };
    // (row 0 = [fz, 0, fx, px], row 1 = [0, 1, 0, py], row 2 = [-fx, 0, fz, pz], matching ROT layout)
    let replace = |g: &mut guest::GuestCtx<'_>, reg: usize, x: f32, y: f32, z: f32| {
        let [_, hi] = g.vreg(reg);
        let lo = u64::from(x.to_bits()) | (u64::from(y.to_bits()) << 32);
        let hi = u64::from(z.to_bits()) | (hi & 0xffff_ffff_0000_0000);
        g.set_vreg(reg, [lo, hi]);
    };
    replace(g, 0, fz, 0.0, fx);
    replace(g, 1, 0.0, 1.0, 0.0);
    replace(g, 2, -fx, 0.0, fz);
}

/// Replaces `s0` (`fx`) and `s2` (`fz`) in the candidate priority scorer for Link.
pub fn apply_attention_score(g: &mut guest::GuestCtx<'_>, dir: Option<[f32; 2]>, receiver_is_link: bool) {
    if !receiver_is_link {
        return;
    }
    let Some([fx, fz]) = dir else { return };
    g.set_vreg_f32(0, fx);
    g.set_vreg_f32(2, fz);
}

/// Engine callback for `player.attentionBasis` and `player.attentionBasisOther` (worker thread).
pub fn on_attention_basis(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(dir) = attention_direction() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_BASIS_RECEIVER_REG);
    let is_link = actor() == Some(receiver);
    apply_attention_basis(cx.guest(), Some(dir), is_link);
    0
}

/// Engine callback for `player.attentionScore` (worker thread).
pub fn on_attention_score(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(dir) = attention_direction() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_SCORE_RECEIVER_REG);
    let is_link = actor() == Some(receiver);
    apply_attention_score(cx.guest(), Some(dir), is_link);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_direction_updates_basis_and_score_for_link_only() {
        fn lanes(v: [u64; 2]) -> [f32; 4] {
            [
                f32::from_bits(v[0] as u32),
                f32::from_bits((v[0] >> 32) as u32),
                f32::from_bits(v[1] as u32),
                f32::from_bits((v[1] >> 32) as u32),
            ]
        }
        fn pack_vreg(l: [f32; 4]) -> [u64; 2] {
            [
                u64::from(l[0].to_bits()) | (u64::from(l[1].to_bits()) << 32),
                u64::from(l[2].to_bits()) | (u64::from(l[3].to_bits()) << 32),
            ]
        }

        let main = game_sites::MainThread::for_tests();
        set_attention_direction(&main, None);
        assert_eq!(attention_direction(), None);

        set_attention_direction(&main, Some(f64::NAN));
        assert_eq!(attention_direction(), None, "non-finite yaw ignored");

        set_attention_direction(&main, Some(90.0));
        let dir = attention_direction().expect("90 deg set");
        assert!((dir[0] - 1.0).abs() < 1e-6 && dir[1].abs() < 1e-6);

        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        g.set_vreg(0, pack_vreg([1.0, 2.0, 3.0, 10.0]));
        g.set_vreg(1, pack_vreg([4.0, 5.0, 6.0, 20.0]));
        g.set_vreg(2, pack_vreg([7.0, 8.0, 9.0, 30.0]));
        apply_attention_basis(&mut g, Some(dir), false);
        assert_eq!(lanes(g.vreg(0)), [1.0, 2.0, 3.0, 10.0], "non-Link receiver untouched");

        for (yaw, exp_fx, exp_fz) in [(0.0, 0.0, 1.0), (90.0, 1.0, 0.0), (180.0, 0.0, -1.0), (-90.0, -1.0, 0.0)] {
            set_attention_direction(&main, Some(yaw));
            let d = attention_direction().expect("finite yaw");
            assert!((d[0] - exp_fx).abs() < 1e-6 && (d[1] - exp_fz).abs() < 1e-6, "yaw {yaw}");
            g.set_vreg(0, pack_vreg([9.0, 9.0, 9.0, 1.0]));
            g.set_vreg(1, pack_vreg([9.0, 9.0, 9.0, 2.0]));
            g.set_vreg(2, pack_vreg([9.0, 9.0, 9.0, 3.0]));
            apply_attention_basis(&mut g, Some(d), true);
            assert_eq!(lanes(g.vreg(0))[3], 1.0);
            assert_eq!(lanes(g.vreg(1))[3], 2.0);
            assert_eq!(lanes(g.vreg(2))[3], 3.0);
            assert!((lanes(g.vreg(0))[2] - exp_fx).abs() < 1e-6);
            assert!((lanes(g.vreg(2))[2] - exp_fz).abs() < 1e-6);
            g.set_vreg_f32(0, 7.0);
            g.set_vreg_f32(2, 8.0);
            apply_attention_score(&mut g, Some(d), false);
            assert_eq!((g.vreg_f32(0), g.vreg_f32(2)), (7.0, 8.0), "non-Link scorer untouched");
            apply_attention_score(&mut g, Some(d), true);
            assert!((g.vreg_f32(0) - exp_fx).abs() < 1e-6);
            assert!((g.vreg_f32(2) - exp_fz).abs() < 1e-6);
        }

        set_attention_direction(&main, None);
        assert_eq!(attention_direction(), None);
    }
}
