//! Customizable attention scoring weights (player.setAttentionScoring, player.clearAttentionScoring).
//!
//! Adjusts lock-on candidate ranking (angle, radial proximity, perpendicular aim-corridor decay, range scale/ceiling,
//! cone angle, native [s1, s2] band blending, and s15 hysteresis) strictly for LockOn candidates while leaving
//! (A) interaction prompts, Ocarina triggers, and boss/actor-owned cones safe by default. Returns immediately when
//! no mod sets an override.

use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use super::{PICK_TABLE, PickTable, actor, ptr_at};
use crate::layout::player as layout;
use crate::mem;

/// The most mods that may set attention scoring weights at once.
pub const ATTENTION_SCORING_MAX: usize = 64;

/// How `player.setAttentionScoring` treats actor-owned attention zones (`exp=False` / `receiver_owned == 0`),
/// such as Ganon's 145 deg lock-on cone, shopkeepers, signs, and tombstones.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReceiverOwnedMode {
    /// Leave native actor-owned ranges and cones untouched (progression-safe default).
    #[default]
    Keep = 0,
    /// Allow gentle up to 1.5x range expansion without altering actor-owned cones or shrinking below native radius.
    ExpandRange = 1,
    /// Apply `range_scale` and widened `max_angle` to actor-owned zones too, never shrinking below native cone or radius when enlarging.
    Full = 2,
}

impl ReceiverOwnedMode {
    /// Decodes a byte stored in [`AttentionScoringState`], falling back to [`Self::Keep`].
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ExpandRange,
            2 => Self::Full,
            _ => Self::Keep,
        }
    }
}

/// Custom candidate priority scoring weights, range multiplier/ceiling, cone override, and priority-band controls (`player.setAttentionScoring`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttentionScoring {
    /// Exponent on normalized angle alignment `(0.5 * (1 + cos(theta))).powf(angle_weight)` (0..=32).
    pub angle_weight: f32,
    /// Exponent on native distance decay `dist_factor.powf(distance_weight)` (0..=8).
    pub distance_weight: f32,
    /// Half-angle cone limit in degrees (5..=180); overrides native cone & sets out-of-cone score to 0.
    pub max_angle: f32,
    /// Exponential decay per metre of perpendicular distance from the forward center aim ray (`2^(-line_weight * d_ray)`, 0..=4).
    pub line_weight: f32,
    /// Multiplier on native client detection radius in `f_807a9600` (0.25..=4.0, default 1.0).
    pub range_scale: f32,
    /// Hard maximum distance ceiling in metres (0 = disabled, otherwise capped to `<= max_distance` up to 60 m; when `range_scale >= 1.0`, bosses with larger native radii keep at least their native radius).
    pub max_distance: f32,
    /// Blend weight for native actor `[s1, s2]` priority bands on LockOn candidates (`0.0` = pure Multiply gradient, `1.0` = vanilla bands).
    pub native_priority_weight: f32,
    /// Scale factor for native `s15` lock-on/Navi stability hysteresis bonus on LockOn candidates (`0.0` = none, `1.0` = vanilla).
    pub hysteresis_scale: f32,
    /// How to handle actor-owned zones (`receiver_owned == 0`).
    pub receiver_owned_mode: ReceiverOwnedMode,
}

impl Default for AttentionScoring {
    fn default() -> Self {
        Self {
            angle_weight: 1.0,
            distance_weight: 1.0,
            max_angle: 180.0,
            line_weight: 0.0,
            range_scale: 1.0,
            max_distance: 0.0,
            native_priority_weight: 1.0,
            hysteresis_scale: 1.0,
            receiver_owned_mode: ReceiverOwnedMode::Keep,
        }
    }
}

/// Active attention scoring override, shared lock-free between the main thread and `player.attention*` sites.
struct AttentionScoringState {
    on: AtomicBool,
    angle_bits: AtomicU32,
    dist_bits: AtomicU32,
    max_angle_bits: AtomicU32,
    line_weight_bits: AtomicU32,
    range_scale_bits: AtomicU32,
    max_dist_bits: AtomicU32,
    native_priority_bits: AtomicU32,
    hysteresis_bits: AtomicU32,
    receiver_owned_mode: AtomicU8,
}

impl AttentionScoringState {
    const fn new() -> Self {
        Self {
            on: AtomicBool::new(false),
            angle_bits: AtomicU32::new(1.0f32.to_bits()),
            dist_bits: AtomicU32::new(1.0f32.to_bits()),
            max_angle_bits: AtomicU32::new(180.0f32.to_bits()),
            line_weight_bits: AtomicU32::new(0.0f32.to_bits()),
            range_scale_bits: AtomicU32::new(1.0f32.to_bits()),
            max_dist_bits: AtomicU32::new(0.0f32.to_bits()),
            native_priority_bits: AtomicU32::new(1.0f32.to_bits()),
            hysteresis_bits: AtomicU32::new(1.0f32.to_bits()),
            receiver_owned_mode: AtomicU8::new(ReceiverOwnedMode::Keep as u8),
        }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static ATTENTION_SCORING: AttentionScoringState = AttentionScoringState::new();

#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static ATTENTION_SCORING: AttentionScoringState = const { AttentionScoringState::new() };
}

fn with_attention_scoring<R>(f: impl FnOnce(&AttentionScoringState) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&ATTENTION_SCORING)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        ATTENTION_SCORING.with(f)
    }
}

/// Whether this build places `player.attentionScoreWeight`.
#[must_use]
pub fn attention_scoring_available() -> bool {
    game_sites::placed("player.attentionScoreWeight")
}

/// Whether this build places `player.attentionLockOnSwitch` (native atomic `mode == 2` ForcePriorityActor switch).
#[must_use]
pub fn direct_lock_switch_available() -> bool {
    game_sites::placed("player.attentionLockOnSwitch")
}

fn attention_scoring_valid(c: AttentionScoring) -> bool {
    c.angle_weight.is_finite()
        && c.distance_weight.is_finite()
        && c.max_angle.is_finite()
        && c.line_weight.is_finite()
        && c.range_scale.is_finite()
        && c.max_distance.is_finite()
        && c.native_priority_weight.is_finite()
        && c.hysteresis_scale.is_finite()
        && (0.0..=32.0).contains(&c.angle_weight)
        && (0.0..=8.0).contains(&c.distance_weight)
        && (5.0..=180.0).contains(&c.max_angle)
        && (0.0..=4.0).contains(&c.line_weight)
        && (0.25..=4.0).contains(&c.range_scale)
        && (0.0..=60.0).contains(&c.max_distance)
        && (0.0..=1.0).contains(&c.native_priority_weight)
        && (0.0..=1.0).contains(&c.hysteresis_scale)
}

/// Publishes the mods' winning attention scoring parameters or clears them.
pub fn set_attention_scoring(_main: &game_sites::MainThread, cfg: Option<AttentionScoring>) {
    with_attention_scoring(|s| match cfg {
        Some(c) if attention_scoring_valid(c) => {
            s.angle_bits.store(c.angle_weight.to_bits(), Ordering::Relaxed);
            s.dist_bits.store(c.distance_weight.to_bits(), Ordering::Relaxed);
            s.max_angle_bits.store(c.max_angle.to_bits(), Ordering::Relaxed);
            s.line_weight_bits.store(c.line_weight.to_bits(), Ordering::Relaxed);
            s.range_scale_bits.store(c.range_scale.to_bits(), Ordering::Relaxed);
            s.max_dist_bits.store(c.max_distance.to_bits(), Ordering::Relaxed);
            s.native_priority_bits.store(c.native_priority_weight.to_bits(), Ordering::Relaxed);
            s.hysteresis_bits.store(c.hysteresis_scale.to_bits(), Ordering::Relaxed);
            s.receiver_owned_mode.store(c.receiver_owned_mode as u8, Ordering::Relaxed);
            s.on.store(true, Ordering::Release);
        }
        _ => s.on.store(false, Ordering::Release),
    });
}

/// Resets the fake game's attention scoring state at world start.
#[cfg(feature = "fake")]
pub fn fake_reset_attention_scoring() {
    with_attention_scoring(|s| {
        s.on.store(false, Ordering::Relaxed);
        s.angle_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.dist_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.max_angle_bits.store(180.0f32.to_bits(), Ordering::Relaxed);
        s.line_weight_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        s.range_scale_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.max_dist_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        s.native_priority_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.hysteresis_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.receiver_owned_mode.store(ReceiverOwnedMode::Keep as u8, Ordering::Relaxed);
    });
}

/// Current active attention scoring parameters, if any mod sets them. Lock-free, any thread.
#[must_use]
pub fn attention_scoring() -> Option<AttentionScoring> {
    with_attention_scoring(|s| {
        if !s.on.load(Ordering::Acquire) {
            return None;
        }
        let cfg = AttentionScoring {
            angle_weight: f32::from_bits(s.angle_bits.load(Ordering::Relaxed)),
            distance_weight: f32::from_bits(s.dist_bits.load(Ordering::Relaxed)),
            max_angle: f32::from_bits(s.max_angle_bits.load(Ordering::Relaxed)),
            line_weight: f32::from_bits(s.line_weight_bits.load(Ordering::Relaxed)),
            range_scale: f32::from_bits(s.range_scale_bits.load(Ordering::Relaxed)),
            max_distance: f32::from_bits(s.max_dist_bits.load(Ordering::Relaxed)),
            native_priority_weight: f32::from_bits(s.native_priority_bits.load(Ordering::Relaxed)),
            hysteresis_scale: f32::from_bits(s.hysteresis_bits.load(Ordering::Relaxed)),
            receiver_owned_mode: ReceiverOwnedMode::from_u8(s.receiver_owned_mode.load(Ordering::Relaxed)),
        };
        attention_scoring_valid(cfg).then_some(cfg)
    })
}

/// Computes the combined priority factor replacing `native_angle * native_dist` in `f_807a9200`.
#[must_use]
pub fn compute_attention_score_factor(native_angle: f32, native_dist: f32, dist_2d: f32, cfg: AttentionScoring) -> f32 {
    if !native_angle.is_finite() || !native_dist.is_finite() {
        return 0.0;
    }
    // f_807a9200 computes angle_factor = (0.45 * cos(theta) + 0.55) ^ 0.1.
    let cos_theta = ((f64::from(native_angle).clamp(0.0, 1.0).powi(10) - 0.55) / 0.45).clamp(-1.0, 1.0);
    let theta_deg = cos_theta.acos().to_degrees();
    if theta_deg > f64::from(cfg.max_angle) {
        return 0.0;
    }
    let d2 = if dist_2d.is_finite() && dist_2d >= 0.0 { f64::from(dist_2d) } else { 0.0 };
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    let d_ray = if cos_theta >= 0.0 { d2 * sin_theta } else { d2 };
    let line_term = 2.0f64.powf(-f64::from(cfg.line_weight) * d_ray);
    let angle_term = (0.5 * (1.0 + cos_theta)).clamp(0.0, 1.0).powf(f64::from(cfg.angle_weight));
    let dist_term = f64::from(native_dist).clamp(0.0, 1.0).powf(f64::from(cfg.distance_weight));
    (dist_term * line_term * angle_term).clamp(0.0, 1.0) as f32
}

/// Applies custom scoring weights to `s0` (combined factor) and `s8` (1.0), and optionally blends native `[s1, s2]`
/// priority bands + `s15` hysteresis for LockOn candidates (`is_lock_on == true`), leaving `(A)` Talk/Check/Ocarina intact.
pub fn apply_attention_score_weight(
    g: &mut guest::GuestCtx<'_>,
    cfg: Option<AttentionScoring>,
    receiver_is_link: bool,
    is_lock_on: bool,
) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    let native_angle = g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG);
    let native_dist = g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG);
    let dx = g.vreg_f32(layout::ATTENTION_SCORE_DX_VREG);
    let dz = g.vreg_f32(layout::ATTENTION_SCORE_DZ_VREG);
    let dist_2d = if dx.is_finite() && dz.is_finite() { dx.hypot(dz) } else { 0.0 };
    let combined = compute_attention_score_factor(native_angle, native_dist, dist_2d, c);
    g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, combined);
    g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, 1.0);

    if is_lock_on && (c.native_priority_weight < 1.0 - 1e-4 || c.hysteresis_scale < 1.0 - 1e-4) {
        let s1 = g.vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG);
        let s2 = g.vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG);
        let s15 = g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG);
        if s1.is_finite() && s2.is_finite() {
            if combined <= 0.0 {
                // Keep out-of-cone candidates at 0.0 so higher-tier targets outside maxAngle cannot steal lock-on.
                g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, 0.0);
                g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, 0.0);
                g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.0);
                g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 0.0);
                g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.0);
            } else {
                let alpha = c.native_priority_weight.clamp(0.0, 1.0);
                let beta = c.hysteresis_scale.clamp(0.0, 1.0);
                let native_span = (s2 - s1).max(0.0);
                let new_s1 = alpha * s1;
                let new_s2 = new_s1 + (1.0 - alpha) + alpha * native_span;
                let new_s15 = if s15.is_finite() { beta * s15 } else { 0.0 };
                g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, new_s1);
                g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, new_s2);
                g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, new_s15);
            }
        }
    }
}

/// Returns the preferred target's table index (`0..`) when `candidate_actor` matches an entry in `player.lockOnPick`.
fn preferred_target_rank(candidate_actor: u64) -> Option<usize> {
    if candidate_actor == 0 {
        return None;
    }
    let id = game_sites::TableId::by_name(PICK_TABLE)?;
    let serial = crate::layout::actors::SERIAL.read(candidate_actor)?;
    game_sites::rules::with_live::<PickTable, _>(id, |t| {
        t.and_then(|table| table.entries().iter().position(|e| e.actor == candidate_actor && e.serial == serial))
    })
}

/// Boosts `s15` (`fadd s3, s1, s15` in `f_807a9200`) and sets `s0 = 1.0, s8 = 1.0` when scoring Link's preferred actor,
/// overcoming native per-actor priority bands `[s1, s2]` so `ATTENTION_NODES[0]`, Navi, `(A) Talk`, and camera agree.
pub fn apply_preferred_score_boost(g: &mut guest::GuestCtx<'_>, rank: Option<usize>, receiver_is_link: bool) -> bool {
    if !receiver_is_link {
        return false;
    }
    let Some(r) = rank else { return false };
    let boost = 10_000.0 - (r as f32) * 100.0;
    g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, 1.0);
    g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, 1.0);
    g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, boost);
    true
}

/// Engine callback for `player.attentionScoreWeight` (worker thread).
pub fn on_attention_score_weight(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let receiver = cx.guest().x(layout::ATTENTION_SCORE_RECEIVER_REG);
    if actor() != Some(receiver) {
        return 0;
    }
    let record = cx.guest().x(layout::ATTENTION_SCORE_RECORD_REG);
    let candidate = if record != 0 { ptr_at(record, layout::CANDIDATE_ACTOR).unwrap_or(0) } else { 0 };
    if apply_preferred_score_boost(cx.guest(), preferred_target_rank(candidate), true) {
        return 0;
    }
    let Some(cfg) = attention_scoring() else { return 0 };
    let is_lock_on =
        record != 0 && layout::NODE_RECORD_ATTENTION_TYPE.read(record) == Some(layout::ATTENTION_TYPE_LOCK_ON);
    apply_attention_score_weight(cx.guest(), Some(cfg), true, is_lock_on);
    0
}

/// Scales/caps the candidate detection radius `s0` in `f_807a9600` with boss-safe ceiling and `ReceiverOwnedMode`.
/// While a mod widens the lock-on cone to `>= 179` degrees (active Dark Souls switching), `LockOn` candidates receive
/// a radius floor of `c.max_distance` so short-range clients (e.g. 4m Scarecrows) remain selectable alongside wider ones.
pub fn apply_attention_range(
    g: &mut guest::GuestCtx<'_>,
    cfg: Option<AttentionScoring>,
    receiver_is_link: bool,
    receiver_owned: bool,
    is_lock_on: bool,
) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    let r = g.vreg_f32(layout::ATTENTION_RANGE_VREG);
    if !r.is_finite() || r <= 0.0 {
        return;
    }
    let mut scaled = if receiver_owned {
        if (c.range_scale - 1.0).abs() < 1e-4 && c.max_distance <= 0.0 {
            return;
        }
        let s = r * c.range_scale;
        if c.max_distance > 0.0 {
            // Never shrink bosses with huge native radii (e.g., Bongo Bongo 40m, Twinrova 36m) below `r` when enlarging.
            let ceiling = if c.range_scale >= 1.0 { c.max_distance.max(r) } else { c.max_distance };
            s.min(ceiling)
        } else {
            s
        }
    } else {
        match c.receiver_owned_mode {
            ReceiverOwnedMode::Keep => return,
            ReceiverOwnedMode::ExpandRange => {
                let eff_scale = c.range_scale.clamp(1.0, 1.5);
                if (eff_scale - 1.0).abs() < 1e-4 && !(is_lock_on && c.max_angle >= 179.0 && c.max_distance > 0.0) {
                    return;
                }
                let s = r * eff_scale;
                if c.max_distance > 0.0 { s.min(c.max_distance.max(r)) } else { s }
            }
            ReceiverOwnedMode::Full => {
                if (c.range_scale - 1.0).abs() < 1e-4 && c.max_distance <= 0.0 {
                    return;
                }
                let s = r * c.range_scale;
                if c.max_distance > 0.0 {
                    let ceiling = if c.range_scale >= 1.0 { c.max_distance.max(r) } else { c.max_distance };
                    s.min(ceiling)
                } else {
                    s
                }
            }
        }
    };
    if is_lock_on
        && c.max_angle >= 179.0
        && c.max_distance > 0.0
        && (receiver_owned || !matches!(c.receiver_owned_mode, ReceiverOwnedMode::Keep))
    {
        scaled = scaled.max(c.max_distance);
    }
    if scaled.is_finite() && scaled > 0.1 {
        scaled = scaled.max(0.1);
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, scaled);
    }
}

fn on_attention_range_with_record(cx: &mut game_sites::SiteCx<'_, '_>, record_reg: usize) -> i32 {
    let Some(cfg) = attention_scoring() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_RANGE_RECEIVER_REG);
    if actor() != Some(receiver) {
        return 0;
    }
    let client = cx.guest().x(layout::ATTENTION_RANGE_CLIENT_REG);
    let owned = client != 0 && layout::ATTENTION_CLIENT_RECEIVER_OWNED.read(client) == Some(1);
    let record = cx.guest().x(record_reg);
    let is_lock_on =
        record != 0 && layout::NODE_RECORD_ATTENTION_TYPE.copy(record) == Some(layout::ATTENTION_TYPE_LOCK_ON);
    apply_attention_range(cx.guest(), Some(cfg), true, owned, is_lock_on);
    0
}

/// Engine callback for `player.attentionRange` (worker thread, record in `x21`).
pub fn on_attention_range(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    on_attention_range_with_record(cx, layout::ATTENTION_RANGE_RECORD_REG)
}

/// Engine callback for `player.attentionRangeOther` (worker thread, record in `x23`).
pub fn on_attention_range_other(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    on_attention_range_with_record(cx, layout::ATTENTION_RANGE_OTHER_RECORD_REG)
}

/// Returns the `(start, end)` index slice of `LockOn` (type 1) entries in the raw candidate array `[comp, +0x30]`.
#[must_use]
pub fn raw_lock_on_range(component: u64, read_i32: impl Fn(u64) -> Option<i32>) -> Option<(u32, u32)> {
    if component == 0 {
        return None;
    }
    let total = read_i32(component.checked_add(layout::ATTENTION_RAW_CANDIDATES.offset())?)?.clamp(0, 256) as u32;
    if total == 0 {
        return None;
    }
    let starts = component.checked_add(layout::ATTENTION_TYPE_STARTS_AT)?;
    let start_i = read_i32(starts.checked_add(4 * layout::ATTENTION_TYPE_LOCK_ON as u64)?)?;
    if start_i < 0 {
        return None;
    }
    let start = start_i as u32;
    if start >= total {
        return None;
    }
    let mut end = total;
    for slot in (layout::ATTENTION_TYPE_LOCK_ON as usize + 1)..layout::ATTENTION_TYPE_COUNT {
        let next = read_i32(starts.checked_add(4 * slot as u64)?)?;
        if next >= 0 {
            end = (next as u32).min(total);
            break;
        }
    }
    (end > start).then_some((start, end))
}

/// Applies Dark Souls-style atomic target switching at `player.attentionLockOnSwitch` (`f_80608d00 + 0x22c`,
/// under mutex `+0x98`): searches the FULL raw `LockOn` slice `[comp, +0x30]` for the highest-priority entry in
/// `table`, and if found forces `mode = 2` (`ForcePriorityActor`) so `f_80609ac0` puts it at `ATTENTION_NODES[0]`.
/// Leaves `w8` and `x22` untouched when the preferred target is already first in `mode` 1/3 or missing from the raw list.
pub fn apply_attention_lock_on_switch(
    g: &mut guest::GuestCtx<'_>,
    table: &PickTable,
    component: u64,
    receiver_is_link: bool,
) -> bool {
    if !receiver_is_link || component == 0 {
        return false;
    }
    let entries = table.entries();
    if entries.is_empty() {
        return false;
    }
    let Some((start, end)) = raw_lock_on_range(component, |addr| mem::copy::<i32>(addr, 0)) else {
        return false;
    };
    let Some(raw_nodes) = layout::ATTENTION_RAW_NODES.copy(component).filter(|&p| p != 0 && p & 7 == 0) else {
        return false;
    };
    let limit = end.min(start.saturating_add(128));
    let mut best: Option<(usize, u64)> = None;
    for i in start..limit {
        let Some(nd) = mem::copy::<u64>(raw_nodes, u64::from(i) * 8).filter(|&p| p != 0 && p & 7 == 0) else {
            continue;
        };
        let Some(rec) = layout::NODE_RECORD.copy(nd).filter(|&p| p != 0 && p & 7 == 0) else { continue };
        let Some(act) = layout::CANDIDATE_ACTOR.copy(rec).filter(|&p| p != 0 && p & 7 == 0) else { continue };
        let ahead = best.map_or(entries.len(), |(r, _)| r);
        let Some(rank) = entries[..ahead].iter().position(|e| e.actor == act) else { continue };
        if crate::layout::actors::SERIAL.copy(act) != Some(entries[rank].serial) {
            continue;
        }
        best = Some((rank, act));
        if rank == 0 {
            break;
        }
    }
    let Some((_, winner)) = best else {
        return false;
    };
    let Some(winner_id) = layout::ACTOR_ID.copy(winner) else {
        return false;
    };
    let current_first = {
        let count = layout::ATTENTION_CANDIDATES.copy(component).unwrap_or(0);
        if count > 0 {
            layout::ATTENTION_NODES
                .copy(component)
                .filter(|&p| p != 0 && p & 7 == 0)
                .and_then(|nodes| mem::copy::<u64>(nodes, 0))
                .filter(|&p| p != 0 && p & 7 == 0)
                .and_then(|nd| layout::NODE_RECORD.copy(nd))
                .filter(|&p| p != 0 && p & 7 == 0)
                .and_then(|rec| layout::CANDIDATE_ACTOR.copy(rec))
        } else {
            None
        }
    };
    let mode = g.w(layout::ATTENTION_SWITCH_MODE_REG);
    let force_addr = component.wrapping_add(layout::ATTENTION_FORCE_ACTOR_ID.offset());
    if current_first != Some(winner) {
        if !layout::ATTENTION_FORCE_ACTOR_ID.write(component, winner_id) {
            return false;
        }
        g.set_x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG, force_addr);
        g.set_x(layout::ATTENTION_SWITCH_MODE_REG, 2);
        return true;
    }
    if mode == 0 || mode == 2 {
        if !layout::ATTENTION_FORCE_ACTOR_ID.write(component, winner_id) {
            return false;
        }
        g.set_x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG, force_addr);
        return true;
    }
    false
}

/// Engine callback for `player.attentionLockOnSwitch` (worker thread, mutex `+0x98` held).
pub fn on_attention_lock_on_switch(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let component = cx.guest().x(layout::ATTENTION_SWITCH_COMPONENT_REG);
    if component == 0 || layout::ATTENTION_ACTOR.copy(component) != actor() {
        return 0;
    }
    let Some(id) = game_sites::TableId::by_name(PICK_TABLE) else { return 0 };
    game_sites::rules::with_live::<PickTable, _>(id, |t| {
        if let Some(table) = t {
            apply_attention_lock_on_switch(cx.guest(), table, component, true);
        }
    });
    0
}

/// Expands/scales the broad-phase squared distance gate `s1` in `f_807a9600` when raising detection range.
pub fn apply_attention_broad_range(g: &mut guest::GuestCtx<'_>, cfg: Option<AttentionScoring>, receiver_is_link: bool) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    if c.range_scale <= 1.0 + 1e-4 && c.max_distance <= 0.0 {
        return;
    }
    let range_sq = g.vreg_f32(layout::ATTENTION_BROAD_RANGE_SQ_VREG);
    if !range_sq.is_finite() || range_sq <= 0.0 {
        return;
    }
    let scale = c.range_scale.max(1.0);
    let next = (range_sq * scale * scale).max(c.max_distance * c.max_distance);
    if next.is_finite() && next > range_sq {
        g.set_vreg_f32(layout::ATTENTION_BROAD_RANGE_SQ_VREG, next);
    }
}

/// Engine callback for `player.attentionBroadRange` (worker thread).
pub fn on_attention_broad_range(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(cfg) = attention_scoring() else { return 0 };
    let component = cx.guest().x(layout::ATTENTION_BROAD_RANGE_COMPONENT_REG);
    let receiver = layout::ATTENTION_ACTOR.read(component);
    let is_link = receiver.is_some() && receiver == actor();
    apply_attention_broad_range(cx.guest(), Some(cfg), is_link);
    0
}

/// Overrides the half-angle cone limit `s10` (degrees) for Link's receiver-owned cones, and optionally widens
/// actor-owned cones when `receiver_owned_mode == ReceiverOwnedMode::Full` (never shrinking below native cone).
pub fn apply_attention_cone(
    g: &mut guest::GuestCtx<'_>,
    cfg: Option<AttentionScoring>,
    receiver_is_link: bool,
    receiver_owned: bool,
) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    let angle = c.max_angle.clamp(5.0, 180.0);
    if receiver_owned {
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, angle);
    } else if matches!(c.receiver_owned_mode, ReceiverOwnedMode::Full) {
        let cur = g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG);
        let next = if cur.is_finite() && cur > 0.0 { cur.max(angle) } else { angle };
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, next);
    }
}

/// Engine callback for `player.attentionCone` / `player.attentionConeOther` (worker thread).
pub fn on_attention_cone(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(cfg) = attention_scoring() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_CONE_RECEIVER_REG);
    if actor() != Some(receiver) {
        return 0;
    }
    let client = cx.guest().x(layout::ATTENTION_CONE_CLIENT_REG);
    let owned = client != 0 && layout::ATTENTION_CLIENT_RECEIVER_OWNED.read(client) == Some(1);
    apply_attention_cone(cx.guest(), Some(cfg), true, owned);
    0
}

/// Expands `InScreenCondition`'s frustum margin radius `s1` (metres) only while a mod widens the
/// lock-on cone to `>= 179` degrees (active Dark Souls target switching), leaving initial lock-on
/// and vanilla gameplay completely unchanged.
pub fn apply_attention_screen_margin(
    g: &mut guest::GuestCtx<'_>,
    cfg: Option<AttentionScoring>,
    receiver_is_link: bool,
) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    if c.max_angle < 179.0 {
        return;
    }
    let cur = g.vreg_f32(layout::ATTENTION_SCREEN_MARGIN_VREG);
    let next = if cur.is_finite() { cur.max(c.max_distance.max(25.0)) } else { c.max_distance.max(25.0) };
    if next.is_finite() && next > cur {
        g.set_vreg_f32(layout::ATTENTION_SCREEN_MARGIN_VREG, next);
    }
}

/// Engine callback for `player.attentionScreen` / `player.attentionScreenOther` (worker thread).
pub fn on_attention_screen(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(cfg) = attention_scoring() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_SCREEN_RECEIVER_REG);
    if actor() != Some(receiver) {
        return 0;
    }
    apply_attention_screen_margin(cx.guest(), Some(cfg), true);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_scoring_prioritizes_center_target_over_closer_side_target() {
        let main = game_sites::MainThread::for_tests();
        set_attention_scoring(&main, None);
        assert_eq!(attention_scoring(), None);

        let cfg = AttentionScoring {
            angle_weight: 0.25,
            distance_weight: 0.75,
            max_angle: 65.0,
            line_weight: 0.45,
            range_scale: 2.0,
            max_distance: 22.0,
            ..AttentionScoring::default()
        };
        set_attention_scoring(&main, Some(cfg));
        assert_eq!(attention_scoring(), Some(cfg));

        // Exact native factor formula from f_807a9200:
        let native_angle = |deg: f64| -> f32 { ((0.45 * deg.to_radians().cos() + 0.55).powf(0.1)) as f32 };
        let native_dist = |dist_m: f64| -> f32 { 2.0f64.powf(-0.1 * (dist_m - 2.0).max(0.0)) as f32 };

        // Middle target at 0 deg, 12m vs closer side target at 35 deg, 4m
        let a_mid = native_angle(0.0);
        let d_mid = native_dist(12.0);
        let a_side = native_angle(35.0);
        let d_side = native_dist(4.0);

        // Confirm native game loses to the side target:
        assert!(a_side * d_side > a_mid * d_mid, "native formula favors closer side target");

        // With tuned Multiply (Radial * CenterLine * Angle), middle target beats closer off-line side target:
        let mid_score = compute_attention_score_factor(a_mid, d_mid, 12.0, cfg);
        let side_score = compute_attention_score_factor(a_side, d_side, 4.0, cfg);
        assert!(mid_score > side_score, "mid {mid_score} must beat side {side_score}");

        // Pure radial x center-line mode (angle_weight=0, max_angle=180) keeps radial symmetry behind Link (cos < 0):
        let sym_cfg = AttentionScoring { angle_weight: 0.0, max_angle: 180.0, ..cfg };
        let back_left = compute_attention_score_factor(native_angle(120.0), native_dist(5.0), 5.0, sym_cfg);
        let straight_back = compute_attention_score_factor(native_angle(180.0), native_dist(5.0), 5.0, sym_cfg);
        assert!((back_left - straight_back).abs() < 1e-5, "behind Link depends purely on radial distance");

        // Outside maxAngle (70 > 65) scores 0:
        let out_score = compute_attention_score_factor(native_angle(70.0), d_side, 4.0, cfg);
        assert_eq!(out_score, 0.0);

        let eval_native = |g: &guest::GuestCtx<'_>| -> f32 {
            let s0 = g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG);
            let s8 = g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG);
            let s1 = g.vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG);
            let s2 = g.vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG);
            let s15 = g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG);
            (s0 * s8) * (s2 - s1) + (s1 + s15)
        };

        // Non-Link receiver and None cfg leave s0/s8/s1/s2/s15 untouched:
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, a_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, d_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DX_VREG, 0.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DZ_VREG, 12.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.1);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 0.6);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.2);
        apply_attention_score_weight(&mut g, Some(cfg), false, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG), a_mid);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG), d_mid);

        apply_attention_score_weight(&mut g, None, true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG), a_mid);

        // NativePriorityWeight = 1.0 leaves s1/s2/s15 untouched:
        apply_attention_score_weight(&mut g, Some(cfg), true, true);
        assert!((g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG) - mid_score).abs() < 1e-6);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG), 1.0);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG), 0.1);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG), 0.6);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 0.2);

        // Pure Multiply (alpha=0, beta=0) ignores [s1, s2] and s15 for LockOn, and zeros out-of-cone:
        let pure_cfg = AttentionScoring { native_priority_weight: 0.0, hysteresis_scale: 0.0, ..cfg };
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, a_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, d_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.6);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 1.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.25);
        apply_attention_score_weight(&mut g, Some(pure_cfg), true, true);
        assert!((eval_native(&g) - mid_score).abs() < 1e-5, "pure score matches Multiply factor");

        // Non-LockOn (e.g. (A) Talk / Ocarina trigger) preserves [s1, s2, s15] even in Pure mode:
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, a_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, d_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.6);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 1.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.25);
        apply_attention_score_weight(&mut g, Some(pure_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG), 0.6);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 0.25);

        // Out-of-cone LockOn (70 > 65) zeros s1/s2/s15 so high-tier actors behind/side cannot steal:
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, native_angle(70.0));
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, native_dist(4.0));
        g.set_vreg_f32(layout::ATTENTION_SCORE_DX_VREG, 4.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DZ_VREG, 0.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.7);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 1.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.2);
        apply_attention_score_weight(&mut g, Some(pure_cfg), true, true);
        assert_eq!(eval_native(&g), 0.0);

        // Balanced hybrid (alpha=0.25, beta=0.35): dead-center lower-tier beats off-center higher-tier,
        // while same-angle higher-tier wins tie:
        let bal_cfg = AttentionScoring { native_priority_weight: 0.25, hysteresis_scale: 0.35, ..cfg };
        let score_cand = |angle_deg: f64, dist_m: f64, s1: f32, s2: f32, s15: f32| -> f32 {
            let mut r = guest::Ctx::zeroed();
            let mut ctx = guest::GuestCtx::new(&mut r);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, native_angle(angle_deg));
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, native_dist(dist_m));
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_DX_VREG, 0.0);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_DZ_VREG, dist_m as f32);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, s1);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, s2);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, s15);
            apply_attention_score_weight(&mut ctx, Some(bal_cfg), true, true);
            eval_native(&ctx)
        };
        let center_scarecrow = score_cand(0.0, 7.0, 0.0, 0.5, 0.0);
        let side_npc = score_cand(30.0, 6.0, 0.5, 1.0, 0.0);
        assert!(center_scarecrow > side_npc, "center {center_scarecrow} > side {side_npc}");
        let center_enemy = score_cand(0.0, 7.0, 0.5, 1.0, 0.0);
        assert!(center_enemy > center_scarecrow, "same-aim enemy {center_enemy} > scarecrow {center_scarecrow}");

        // Boss-safe range ceiling: Bongo Bongo (40m) keeps 40m even with max_distance=22,
        // while 8m scales to 16m and 15m caps at 22m:
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 40.0);
        apply_attention_range(&mut g, Some(cfg), true, true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 40.0);

        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 8.0);
        apply_attention_range(&mut g, Some(cfg), true, true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 16.0);

        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 15.0);
        apply_attention_range(&mut g, Some(cfg), true, false, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 15.0, "Keep ignores receiver_owned=false");
        apply_attention_range(&mut g, Some(cfg), true, true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 22.0); // min(15*2, 22)

        // ReceiverOwnedMode::ExpandRange expands up to 1.5x without changing cone:
        let expand_cfg = AttentionScoring { receiver_owned_mode: ReceiverOwnedMode::ExpandRange, ..cfg };
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 4.0);
        apply_attention_range(&mut g, Some(expand_cfg), true, false, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 6.0);
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, 45.0);
        apply_attention_cone(&mut g, Some(expand_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 45.0);

        // ReceiverOwnedMode::Full widens actor-owned cone, NEVER shrinking Ganon's 145 deg cone:
        let full_cfg = AttentionScoring { receiver_owned_mode: ReceiverOwnedMode::Full, ..cfg };
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, 45.0);
        apply_attention_cone(&mut g, Some(full_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 65.0);
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, 145.0);
        apply_attention_cone(&mut g, Some(full_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 145.0);

        g.set_vreg_f32(layout::ATTENTION_BROAD_RANGE_SQ_VREG, 225.0);
        apply_attention_broad_range(&mut g, Some(cfg), true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_BROAD_RANGE_SQ_VREG), 900.0);

        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, 40.0);
        apply_attention_cone(&mut g, Some(cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 40.0);
        apply_attention_cone(&mut g, Some(cfg), true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 65.0);

        set_attention_scoring(&main, None);
        assert_eq!(attention_scoring(), None);

        // Preferred target score boost overcomes native [s1, s2] priority bands and hysteresis s15:
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, 0.2);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, 0.3);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.0);
        assert!(!apply_preferred_score_boost(&mut g, Some(0), false));
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 0.0);
        assert!(!apply_preferred_score_boost(&mut g, None, true));
        assert!(apply_preferred_score_boost(&mut g, Some(0), true));
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG), 1.0);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG), 1.0);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 10_000.0);
        assert!(apply_preferred_score_boost(&mut g, Some(2), true));
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 9_800.0);

        // InScreenCondition margin expands ONLY when max_angle >= 179 deg (active lock-on switching):
        g.set_vreg_f32(layout::ATTENTION_SCREEN_MARGIN_VREG, 1.0);
        apply_attention_screen_margin(&mut g, Some(cfg), true); // max_angle = 65.0
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCREEN_MARGIN_VREG), 1.0, "untouched during normal cone");
        let wide_cfg = AttentionScoring { max_angle: 180.0, max_distance: 22.0, ..cfg };
        apply_attention_screen_margin(&mut g, Some(wide_cfg), false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCREEN_MARGIN_VREG), 1.0, "untouched for non-Link receiver");
        apply_attention_screen_margin(&mut g, Some(wide_cfg), true);
        assert_eq!(
            g.vreg_f32(layout::ATTENTION_SCREEN_MARGIN_VREG),
            25.0,
            "expands to at least max(max_distance, 25.0)"
        );

        // Short-range LockOn floor during 180-deg switching: 4m scarecrow expands to max_distance (22m),
        // non-LockOn (Talk/Check) keeps scaled radius (8m), and Keep leaves receiver_owned=false untouched:
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 4.0);
        apply_attention_range(&mut g, Some(wide_cfg), true, true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 22.0, "LockOn floor during 180-deg switching");
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 4.0);
        apply_attention_range(&mut g, Some(wide_cfg), true, true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 8.0, "non-LockOn does not get floor");
        let wide_expand = AttentionScoring { receiver_owned_mode: ReceiverOwnedMode::ExpandRange, ..wide_cfg };
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 4.0);
        apply_attention_range(&mut g, Some(wide_expand), true, false, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 22.0, "ExpandRange gets floor for LockOn");
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 4.0);
        apply_attention_range(&mut g, Some(wide_cfg), true, false, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 4.0, "Keep leaves actor-owned untouched");
    }

    #[test]
    fn direct_lock_on_switch_uses_raw_lock_on_slice_and_avoids_churn() {
        use super::super::{PREFER_MAX, PickEntry, PickSiteCounts};
        use host_sys::fake;

        const COMP: u64 = 0x80c0_0000;
        const RAW_NODES: u64 = COMP + 0x1000;
        const ACTIVE_NODES: u64 = COMP + 0x1800;
        const ACT_A: u64 = COMP + 0x2000;
        const ACT_B: u64 = COMP + 0x2400;
        const ACT_MISSING: u64 = COMP + 0x2800;
        static COUNTS: PickSiteCounts = PickSiteCounts::new_for_test();

        fake::reset();
        fake::map(COMP, 0x4000);

        let _ = crate::layout::actors::SERIAL.write(ACT_A, 11);
        let _ = crate::layout::actors::SERIAL.write(ACT_B, 22);
        let _ = crate::layout::actors::SERIAL.write(ACT_MISSING, 33);
        let _ = layout::ACTOR_ID.write(ACT_A, 1001);
        let _ = layout::ACTOR_ID.write(ACT_B, 2002);
        let _ = layout::ACTOR_ID.write(ACT_MISSING, 3003);

        // Build raw nodes: slot 0 = Talk (ignored), slots 1..3 = LockOn (A, B), slot 3 = AutoAim (ignored).
        for (i, &act) in [ACT_MISSING, ACT_A, ACT_B, ACT_MISSING].iter().enumerate() {
            let nd = RAW_NODES + 0x100 + 8 * i as u64;
            let rec = RAW_NODES + 0x400 + 0x20 * i as u64;
            fake::write_u64(RAW_NODES + 8 * i as u64, nd);
            fake::write_u64(nd + layout::NODE_RECORD.offset(), rec);
            fake::write_u64(rec + layout::CANDIDATE_ACTOR.offset(), act);
        }
        fake::write_u32(COMP + layout::ATTENTION_RAW_CANDIDATES.offset(), 4);
        fake::write_u64(COMP + layout::ATTENTION_RAW_NODES.offset(), RAW_NODES);
        // 11 type start slots: type 0 starts at 0, type 1 (LockOn) starts at 1, type 2 = -1, type 3 starts at 3.
        for slot in 0..layout::ATTENTION_TYPE_COUNT {
            let val: i32 = match slot {
                0 => 0,
                1 => 1,
                3 => 3,
                _ => -1,
            };
            fake::write_u32(COMP + layout::ATTENTION_TYPE_STARTS_AT + 4 * slot as u64, val as u32);
        }
        assert_eq!(raw_lock_on_range(COMP, |a| mem::copy::<i32>(a, 0)), Some((1, 3)));

        // Active ATTENTION_NODES is TRUNCATED to contain only ACT_A at index 0.
        let active_nd = ACTIVE_NODES + 0x100;
        let active_rec = ACTIVE_NODES + 0x200;
        fake::write_u64(ACTIVE_NODES, active_nd);
        fake::write_u64(active_nd + layout::NODE_RECORD.offset(), active_rec);
        fake::write_u64(active_rec + layout::CANDIDATE_ACTOR.offset(), ACT_A);
        fake::write_u64(COMP + layout::ATTENTION_NODES.offset(), ACTIVE_NODES);
        fake::write_u32(COMP + layout::ATTENTION_CANDIDATES.offset(), 1);

        let make_table = |target: u64, serial: u32| {
            let mut e = [PickEntry::default(); PREFER_MAX];
            e[0] = PickEntry { actor: target, serial, pad: 0 };
            PickTable::new_for_test(1, e, &COUNTS)
        };

        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        let force_addr = COMP + layout::ATTENTION_FORCE_ACTOR_ID.offset();

        // 1) Switch A -> B: B is missing from truncated ACTIVE_NODES, present in raw LockOn slice -> mode = 2!
        g.set_x(layout::ATTENTION_SWITCH_MODE_REG, 3);
        g.set_x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG, 0);
        assert!(apply_attention_lock_on_switch(&mut g, &make_table(ACT_B, 22), COMP, true));
        assert_eq!(g.w(layout::ATTENTION_SWITCH_MODE_REG), 2);
        assert_eq!(g.x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG), force_addr);
        assert_eq!(layout::ATTENTION_FORCE_ACTOR_ID.read(COMP), Some(2002));

        // 2) Already first in mode 1 / mode 3 -> pure no-op (zero churn):
        for mode in [1u64, 3u64] {
            g.set_x(layout::ATTENTION_SWITCH_MODE_REG, mode);
            g.set_x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG, 0);
            assert!(!apply_attention_lock_on_switch(&mut g, &make_table(ACT_A, 11), COMP, true));
            assert_eq!(g.w(layout::ATTENTION_SWITCH_MODE_REG), mode as u32);
            assert_eq!(g.x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG), 0);
        }

        // 2b) Already first in mode 0 / mode 2 -> writes priority id so native rebuild keeps it first:
        for mode in [0u64, 2u64] {
            g.set_x(layout::ATTENTION_SWITCH_MODE_REG, mode);
            g.set_x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG, 0);
            assert!(apply_attention_lock_on_switch(&mut g, &make_table(ACT_A, 11), COMP, true));
            assert_eq!(g.w(layout::ATTENTION_SWITCH_MODE_REG), mode as u32);
            assert_eq!(g.x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG), force_addr);
            assert_eq!(layout::ATTENTION_FORCE_ACTOR_ID.read(COMP), Some(1001));
        }

        // 3) Missing from raw LockOn slice (or wrong serial) -> leaves w8 and x22 untouched (never drops lock-on):
        g.set_x(layout::ATTENTION_SWITCH_MODE_REG, 3);
        g.set_x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG, 0);
        assert!(!apply_attention_lock_on_switch(&mut g, &make_table(ACT_MISSING, 33), COMP, true));
        assert_eq!(g.w(layout::ATTENTION_SWITCH_MODE_REG), 3);
        assert_eq!(g.x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG), 0);
        assert!(!apply_attention_lock_on_switch(&mut g, &make_table(ACT_B, 999), COMP, true));
        assert_eq!(g.w(layout::ATTENTION_SWITCH_MODE_REG), 3);
        assert_eq!(g.x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG), 0);

        // 4) Non-Link receiver -> untouched:
        assert!(!apply_attention_lock_on_switch(&mut g, &make_table(ACT_B, 22), COMP, false));
        assert_eq!(g.w(layout::ATTENTION_SWITCH_MODE_REG), 3);
        assert_eq!(g.x(layout::ATTENTION_SWITCH_PRIORITY_PTR_REG), 0);
    }
}
