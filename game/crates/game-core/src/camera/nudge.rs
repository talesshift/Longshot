//! Relative free-camera nudging (`camera.nudge`) and manual look telemetry (`camera.lookDelta`).
//!
//! Works alongside `#4786` (`camera.setAutoTurn`, `camera.setLockOnMode`) and `#4388` (`input.pad.transform`):
//! - `camera.nudge({ yaw, pitch })` queues a bounded relative rotation applied at the next free-camera update while
//!   keeping wall collision, cutscenes, aiming, riding, and lock-on untouched.
//! - `camera.lookDelta()` exposes per-frame menu-filtered mouse delta, right-stick activity, and free-camera status
//!   so mods can detect mouse-flick target switches even while `input.pad.transform` zeros mouse orbiting.
//!
//! When no mod calls `camera.nudge`, the camera update reads one relaxed atomic zero and does nothing.

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU64, Ordering};

/// Maximum per-frame camera nudge magnitude in degrees.
pub const NUDGE_MAX_DEG: f32 = 30.0;

struct NudgeState {
    packed: AtomicU64,
}

impl NudgeState {
    const fn new() -> Self {
        Self { packed: AtomicU64::new(0) }
    }
}

/// Snapshot of manual camera look activity and whether the gameplay camera is in free third-person control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LookDelta {
    /// Raw horizontal mouse motion counts since the last sample.
    pub mouse_dx: i32,
    /// Raw vertical mouse motion counts since the last sample.
    pub mouse_dy: i32,
    /// Whether the player's right stick is actively steering the camera.
    pub stick_active: bool,
    /// Whether the player camera is in free control (not in lock-on, aiming, riding, or cutscene).
    pub free_camera: bool,
    /// Milliseconds elapsed since the last manual mouse or right-stick look activity.
    pub last_manual_ms: i64,
}

struct LookTelemetry {
    mouse_dx: AtomicI32,
    mouse_dy: AtomicI32,
    stick_active: AtomicBool,
    free_camera: AtomicBool,
    last_manual_ns: AtomicI64,
}

impl LookTelemetry {
    const fn new() -> Self {
        Self {
            mouse_dx: AtomicI32::new(0),
            mouse_dy: AtomicI32::new(0),
            stick_active: AtomicBool::new(false),
            free_camera: AtomicBool::new(true),
            last_manual_ns: AtomicI64::new(0),
        }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static NUDGE: NudgeState = NudgeState::new();
#[cfg(not(any(test, feature = "fake")))]
static TELEMETRY: LookTelemetry = LookTelemetry::new();

#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static NUDGE: NudgeState = const { NudgeState::new() };
    static TELEMETRY: LookTelemetry = const { LookTelemetry::new() };
}

fn with_nudge<R>(f: impl FnOnce(&NudgeState) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&NUDGE)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        NUDGE.with(f)
    }
}

fn with_telemetry<R>(f: impl FnOnce(&LookTelemetry) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&TELEMETRY)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        TELEMETRY.with(f)
    }
}

/// Applies a mod's `camera.nudge` deltas (`+nudge_yaw` turns counter-clockwise/+x from +z; `+nudge_pitch` tilts down).
pub(crate) fn apply_nudge_angles(
    yaw: f32,
    pitch: f32,
    nudge_yaw: f32,
    nudge_pitch: f32,
    lo: f32,
    hi: f32,
) -> (f32, f32) {
    super::mouse::apply(yaw, pitch, -nudge_yaw, nudge_pitch, lo, hi)
}

/// Queues a smooth yaw/pitch nudge (clamped to `[-NUDGE_MAX_DEG, NUDGE_MAX_DEG]`) for the next camera update.
pub fn queue_nudge(_main: &game_sites::MainThread, dyaw: f32, dpitch: f32) {
    if !dyaw.is_finite() || !dpitch.is_finite() {
        return;
    }
    with_nudge(|n| {
        let mut cur = n.packed.load(Ordering::Relaxed);
        loop {
            let cy = f32::from_bits(cur as u32);
            let cp = f32::from_bits((cur >> 32) as u32);
            let ny = (cy + dyaw).clamp(-NUDGE_MAX_DEG, NUDGE_MAX_DEG);
            let np = (cp + dpitch).clamp(-NUDGE_MAX_DEG, NUDGE_MAX_DEG);
            let next = u64::from(ny.to_bits()) | (u64::from(np.to_bits()) << 32);
            match n.packed.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break,
                Err(v) => cur = v,
            }
        }
    });
}

/// Drains and returns the accumulated `(yaw, pitch)` nudge deltas in degrees.
pub(crate) fn take_nudge() -> (f32, f32) {
    let bits = with_nudge(|n| n.packed.swap(0, Ordering::Relaxed));
    (f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32))
}

/// Records raw mouse motion counts and updates the last manual-look timestamp.
pub(crate) fn record_mouse_motion(dx: i32, dy: i32, now_ns: i64) {
    with_telemetry(|t| {
        t.mouse_dx.fetch_add(dx, Ordering::Relaxed);
        t.mouse_dy.fetch_add(dy, Ordering::Relaxed);
        t.last_manual_ns.store(now_ns, Ordering::Relaxed);
    });
}

/// Updates the last manual-look timestamp (e.g., right-stick steering).
pub(crate) fn record_manual_activity(now_ns: i64) {
    with_telemetry(|t| {
        t.last_manual_ns.store(now_ns, Ordering::Relaxed);
    });
}

/// Updates whether the gameplay camera is currently in free third-person control and whether the stick is held.
pub(crate) fn set_telemetry_camera_state(free_camera: bool, stick_active: bool) {
    with_telemetry(|t| {
        t.free_camera.store(free_camera, Ordering::Relaxed);
        t.stick_active.store(stick_active, Ordering::Relaxed);
    });
}

/// Samples accumulated mouse motion and free/manual telemetry, resetting the per-frame mouse delta to 0.
#[must_use]
pub fn sample_look_delta() -> LookDelta {
    let now = host_sys::time::now_ns();
    with_telemetry(|t| {
        let last = t.last_manual_ns.load(Ordering::Relaxed);
        let last_manual_ms = if last <= 0 { 1_000_000 } else { now.saturating_sub(last) / 1_000_000 };
        LookDelta {
            mouse_dx: t.mouse_dx.swap(0, Ordering::Relaxed),
            mouse_dy: t.mouse_dy.swap(0, Ordering::Relaxed),
            stick_active: t.stick_active.load(Ordering::Relaxed),
            free_camera: t.free_camera.load(Ordering::Relaxed),
            last_manual_ms,
        }
    })
}

/// Resets fake-game nudge and look telemetry state at world start.
#[cfg(any(test, feature = "fake"))]
pub fn fake_reset_nudge() {
    with_nudge(|n| n.packed.store(0, Ordering::Relaxed));
    with_telemetry(|t| {
        t.mouse_dx.store(0, Ordering::Relaxed);
        t.mouse_dy.store(0, Ordering::Relaxed);
        t.stick_active.store(false, Ordering::Relaxed);
        t.free_camera.store(true, Ordering::Relaxed);
        t.last_manual_ns.store(0, Ordering::Relaxed);
    });
}

/// Drains fake-game nudges queued by `camera.nudge`.
#[cfg(feature = "fake")]
pub fn fake_take_nudge() -> (f32, f32) {
    take_nudge()
}

/// Sets fake-game look telemetry fields (used by `modtool`'s FakeGame harness).
#[cfg(feature = "fake")]
pub fn fake_set_look_delta(
    mouse_dx: Option<i32>,
    mouse_dy: Option<i32>,
    stick_active: Option<bool>,
    free_camera: Option<bool>,
    last_manual_ms: Option<i64>,
) {
    with_telemetry(|t| {
        if let Some(dx) = mouse_dx {
            t.mouse_dx.store(dx, Ordering::Relaxed);
        }
        if let Some(dy) = mouse_dy {
            t.mouse_dy.store(dy, Ordering::Relaxed);
        }
        if let Some(sa) = stick_active {
            t.stick_active.store(sa, Ordering::Relaxed);
        }
        if let Some(fc) = free_camera {
            t.free_camera.store(fc, Ordering::Relaxed);
        }
        if let Some(ms) = last_manual_ms {
            let now = host_sys::time::now_ns();
            t.last_manual_ns.store(now.saturating_sub(ms.saturating_mul(1_000_000)), Ordering::Relaxed);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nudge_accumulates_clamps_ignores_non_finite_and_tracks_telemetry() {
        let main = game_sites::MainThread::for_tests();
        fake_reset_nudge();

        queue_nudge(&main, f32::NAN, 5.0);
        queue_nudge(&main, 12.0, -4.0);
        queue_nudge(&main, 25.0, -40.0);
        let (ny, np) = take_nudge();
        assert_eq!(ny, NUDGE_MAX_DEG);
        assert_eq!(np, -NUDGE_MAX_DEG);
        assert_eq!(take_nudge(), (0.0, 0.0));

        let (yaw, pitch) = apply_nudge_angles(0.0, 10.0, 5.0, -2.0, -30.0, 45.0);
        assert!((yaw - 5.0).abs() < 1e-5);
        assert!((pitch - 8.0).abs() < 1e-5);

        let now = host_sys::time::now_ns();
        record_mouse_motion(15, -3, now);
        set_telemetry_camera_state(false, true);
        let d = sample_look_delta();
        assert_eq!((d.mouse_dx, d.mouse_dy, d.free_camera, d.stick_active), (15, -3, false, true));
        let d2 = sample_look_delta();
        assert_eq!((d2.mouse_dx, d2.mouse_dy), (0, 0), "mouse delta resets per sample");
    }
}
