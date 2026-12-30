//! The native mouse in the player camera's other nodes: the aim (the slingshot, the bow, the hookshot, first person),
//! the cameras the right stick turns through the turn functions (riding, the tail and fixed cameras, the events' and
//! talks' manual cameras), the aim while locked on, and Z-targeting. Each turns by the mouse's motion directly, in
//! degrees, with no dead zone, curve, smoothing or top speed, within the game's own limits.
//!
//! **The aim** (ExecutePlayerCameraAiming, its vtable at 0x849ddd98): its update, f_827c0470, hands its node to
//! [`MouseLook::aim`] first (the site `camera.aim`). It keeps its pitch at +0x194 (what the stick turns: the goal at
//! +0x18c is +0x194 plus the stick's turn, cut to the limits at +0x224 and +0x228, and +0x194 then follows the goal) and
//! reads its yaw each frame from the camera state it shares with the other nodes (the node's +0x20, the yaw at +0x52c),
//! adds the stick's turn and keeps the result at +0x190. With the stick at rest and the game's motion aim on, it turns
//! the goals at +0x18c and +0x190 by the gyroscope instead and eases +0x194 and the shared yaw toward them. So the
//! mouse's degrees are added to all four before the update reads them: the view turns by exactly the mouse's motion in
//! either branch, and the game's own limits, recoil and collision follow. While the shared state's flags at +0x218
//! (bits 30 and 53) make the update skip its input, the motion is dropped as the stick's would be. The menu's Mouse aim
//! sensitivity scales the aims' turn against the camera's (100% the same). The aim begins at the view's pitch (the
//! blend at +0x198), and with Disable camera centering the follow camera keeps the aim's view when the aim ends
//! ([`MouseLook::update`]). That view is the one the update worked out, after the stick, the gyroscope and the limits: it
//! has the pitch and the yaw in its frame when it turns them into the view's direction, and hands them to
//! [`MouseLook::aimed`] there (the site `camera.aimed`).
//!
//! **The turn functions**: riding (ExecutePlayerCameraHorse), ExecutePlayerCameraTail, ExecutePlayerCameraFix and the
//! events' and talks' manual cameras (EventSingle, EventMultiTalk, TalkManualCtrl, TalkOverShoulder) each add what
//! f_80643e70 (the yaw) and f_80643ac0 (the pitch) return, the stick's turn of this frame in degrees (-0.5 * speed *
//! frame time * stick), to an angle of their own, and call them only while they take the stick. Both add
//! [`MouseLook::node_turn`]'s degrees to what they return (the sites `camera.turnYaw` and `camera.turnPitch`, at their
//! return): the mouse turns whichever of those cameras runs. A frame's motion is taken at the first of the two calls
//! and the other axis kept for the second; an axis nobody asks for within 100 ms is dropped. Three nodes are left to the
//! mouse as the right stick on purpose, since none turns by it: riding with the lock held and no target
//! (HorseLockOnEmpty, f_827d9c90) takes the stick's vertical axis as a position; HorseRevolve (f_827dbe50) does not read
//! the stick; ZoomTarget (f_827e4970) only asks whether it moved, to give the view back.
//!
//! **The aim while locked on** (ExecutePlayerCameraLockOnAimingAt): f_827de2a0 turns the node's own offsets by the
//! stick, the pitch's at +0x1d0 and the yaw's at +0x1d4, and cuts them to its limits on every path. It hands its node
//! to [`MouseLook::lock_aim`] first (the site `camera.lockOnAim`): the mouse's degrees go into the two offsets, cut as
//! the game cuts them, and into the view's own angles (+0x1c0, +0x1c4), which otherwise ease toward them at 3 degrees a
//! frame at most (f_806443c0 in f_827dd500) and trailed the mouse.
//!
//! **Z-targeting**: ExecutePlayerCameraLockOn (its vtable at 0x849e0b78) and ExecutePlayerCameraTarget (0x849e1448)
//! share one update, f_8072da10 (the site `camera.lockOn`, [`MouseLook::lock_on_seen`]: which node runs, in which mode,
//! for the log). The node's mode at +0x164 is 2 as it begins, 0 while the game turns it and 1 once the right stick has
//! (the player's: f_80a3e250 picks it each frame; Target's never leaves 2). The player's mode turns the yaw's offset
//! from behind Link at +0xec and the pitch at +0xd8 by the stick; each has a place where the stick's path and the path
//! at rest join, with this frame's turn in a register (8072ee0c: the offset in s0, the turn in s9; 8072f2a4: the turn in
//! s11). Both call [`MouseLook::lock_on`] (the sites `camera.lockOnYaw` and `camera.lockOnPitch`): in the player's mode
//! the mouse's degrees go into the angle and the site adds them to the turn's register, so the view follows the mouse
//! as it follows the stick. In the other modes the mouse stays the right stick: that is what makes the game enter the
//! player's mode.
//!
//! A mouse at rest (someone on a controller) writes nothing in any of these, and the turns are exactly 0; the aim's start
//! at the view's pitch is only made while the mouse turned a camera last. Where an aim looks is noted for its end with
//! Disable camera centering whatever turns it, Mouse camera Native or not. While an input recording is written or played none of these take the mouse: the
//! aim, the locked-on aim, lock-on and the turned cameras take it as the right stick, which the recording holds, and a
//! replay turns them as the recording did (host/mouse_native.c also leaves the follow camera to the game while ZR aims
//! then). This is host/mouse_native.c's and host/mouse_look.c's before the game side moved to Rust, with their maths.

use super::{Host, MouseLook, looks_like_camera};
use crate::layout::camera::PLAYER_CAMERA_PITCH;
use crate::layout::camera::nodes as layout;

/// The aim or another node ran this recently: the follow camera leaves the mouse to it.
pub(super) const YIELD_NS: i64 = 50_000_000;
/// The follow camera comes back within this of the aim's last update: it keeps the aim's view.
pub(super) const KEEP_NS: i64 = 2_000_000_000;
/// The follow camera's updates traced after each aim (`HOS_MOUSE_DEBUG`).
pub(super) const TRACE_UPDATES: u32 = 40;
/// A frame's motion not asked for within this is dropped (the turn functions' latch).
const TURN_KEEP_NS: i64 = 100_000_000;
/// The aiming nodes logged as turning with the mouse, at most.
const AIMS_SAID: u32 = 8;

/// Where the aim last looked, for the follow camera to start from when the aim ends.
#[derive(Debug, Clone, Copy)]
pub(super) struct AimEnd {
    pub(super) pitch: f32,
    pub(super) yaw: f32,
    pub(super) ns: i64,
}

/// A frame's motion shared by two calls, one an axis (the yaw's and the pitch's turn functions): the first call adds
/// what the mouse moved, each takes its own axis, and what nobody takes within the keep is dropped, so a motion of long
/// ago does not turn a camera that starts asking later.
#[derive(Debug, Clone, Copy)]
pub(super) struct Latch {
    x: i32,
    y: i32,
    ns: i64,
}

impl Latch {
    const fn new() -> Self {
        Self { x: 0, y: 0, ns: 0 }
    }

    fn add(&mut self, now: i64, keep: i64, dx: i32, dy: i32) {
        if now.saturating_sub(self.ns) > keep {
            self.x = 0;
            self.y = 0;
        }
        if dx != 0 || dy != 0 {
            self.x = self.x.wrapping_add(dx);
            self.y = self.y.wrapping_add(dy);
            self.ns = now;
        }
    }

    /// Axis 0's counts (x) or axis 1's (y), cleared.
    fn take(&mut self, axis: usize) -> i32 {
        let at = if axis == 0 { &mut self.x } else { &mut self.y };
        core::mem::take(at)
    }

    fn clear(&mut self) {
        self.x = 0;
        self.y = 0;
    }

    fn empty(&self) -> bool {
        self.x == 0 && self.y == 0
    }
}

/// The other nodes' state, kept beside the follow camera's ([`MouseLook`]): the two hand the view to each other.
#[derive(Debug)]
pub(super) struct Nodes {
    /// The aiming node's update took the mouse then.
    pub(super) aim_ns: Option<i64>,
    /// A turn function, the locked-on aim or Z-targeting ran then: another node is the view.
    pub(super) turn_ns: Option<i64>,
    /// Where the aim last looked, until the follow camera has taken it.
    pub(super) aim_end: Option<AimEnd>,
    /// The aiming node whose update runs: its view is noted when it is worked out ([`MouseLook::aimed`]).
    aiming: Option<u64>,
    /// An aiming node ran since the follow camera's last update.
    aimed: bool,
    /// The aim's last update (for the trace).
    pub(super) aim_last_ns: i64,
    /// The follow camera's pitch less the view's as the aim began: the two are different angles of the same view.
    pub(super) aim_follow_dp: Option<f32>,
    /// The follow camera holds the aim's end; a new aim frame clears it.
    pub(super) aim_kept: bool,
    /// The aim's shared camera state, for the trace's view.
    pub(super) aim_shared: u64,
    /// `HOS_MOUSE_DEBUG`: the follow camera's updates still to trace after an aim.
    pub(super) trace_updates: u32,
    /// The node and its +0x198's bits the aim began with: another is a new aim.
    entry: Option<(u64, u32)>,
    last_aim: u64,
    aims_seen: u32,
    aim_applied: u64,
    latch: Latch,
    turn_applied: u64,
    /// The lock-on node and its mode last seen (for the log).
    lock_on: Option<(u64, i32)>,
    /// Any other player-camera node (`aim`, `turn`, `lock_aim`, `lock_on`) ran then (even with native mouse off).
    pub(super) other_node_ns: Option<i64>,
    /// Z-targeting node (`camera.lockOn`) ran then (even with native mouse off).
    pub(super) lock_on_ns: Option<i64>,
}

impl Nodes {
    pub(super) const fn new() -> Self {
        Self {
            aim_ns: None,
            turn_ns: None,
            aim_end: None,
            aiming: None,
            aimed: false,
            aim_last_ns: 0,
            aim_follow_dp: None,
            aim_kept: false,
            aim_shared: 0,
            trace_updates: 0,
            entry: None,
            last_aim: 0,
            aims_seen: 0,
            aim_applied: 0,
            latch: Latch::new(),
            turn_applied: 0,
            lock_on: None,
            other_node_ns: None,
            lock_on_ns: None,
        }
    }

    /// Whether Z-targeting or another non-follow player-camera node ran within [`YIELD_NS`].
    pub(super) fn other_recent(&self, now: i64) -> bool {
        self.other_node_ns.is_some_and(|t| now.saturating_sub(t) < YIELD_NS)
            || self.lock_on_ns.is_some_and(|t| now.saturating_sub(t) < YIELD_NS)
    }

    /// The follow camera updates, once a frame whatever its state. With no aiming node since its last update the aim is
    /// over, and the next is a new one even with the same node and the same bits at +0x198.
    pub(super) fn follow_ran(&mut self) {
        if !core::mem::take(&mut self.aimed) {
            self.entry = None;
        }
    }

    /// Where an aim that ended a moment ago looked, until the follow camera has taken it.
    pub(super) fn aim_view(&self, now: i64) -> Option<AimEnd> {
        self.aim_end.filter(|e| now.saturating_sub(e.ns) < KEEP_NS)
    }

    /// Whether the aim ran within its yield: the follow camera leaves it the mouse, and holds its view after it.
    pub(super) fn aim_recent(&self, now: i64) -> bool {
        self.aim_ns.is_some_and(|t| now.saturating_sub(t) < YIELD_NS)
    }
}

/// Whether the other nodes take the mouse natively: Mouse camera Native, and no input recording written or played (the
/// recording holds their stick instead).
fn natives(h: &mut impl Host) -> bool {
    h.on() && !h.movie_active()
}

/// The turn of a motion of `dx`, `dy` counts at the Mouse sensitivity times `scale`, with the menu's inversions: (the
/// degrees to add to the yaw, which falls as the mouse goes right; to the pitch, which rises as it comes toward the
/// player). The signs are the stick's (the turn functions' -0.5 * speed * stick), as in the follow camera.
fn degrees(h: &mut impl Host, dx: i32, dy: i32, scale: f64) -> (f32, f32) {
    let (sens, invert_x, invert_y) = (h.sensitivity(), h.inverted(false), h.inverted(true));
    // (the count turned around, not the degrees: no motion is exactly +0, never -0)
    super::turn(dx.wrapping_neg(), dy, sens * scale, invert_x, invert_y)
}

/// Whether the game masks the stick for the node's camera now (f_82b8e1f0): its motion is dropped as the stick's is.
fn masked(node: u64) -> bool {
    let Some(shared) = layout::SHARED.read_ptr(node) else { return false };
    layout::SHARED_MASK_A.read(shared).is_some_and(|a| a & layout::SHARED_MASK_A_BIT != 0)
        && layout::SHARED_MASK_B.read(shared).is_some_and(|b| b & layout::SHARED_MASK_B_BITS != 0)
}

/// An f32 pair at `base + off` (two limits), NaN where it cannot be read.
fn pair(base: u64, off: u64) -> (f32, f32) {
    let read = |o| crate::mem::read::<f32>(base, o).unwrap_or(f32::NAN);
    (read(off), read(off + 4))
}

/// `v` cut to `lo..=hi` (a NaN limit keeps none).
pub(super) fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// An angle within -180 (in) and 180 (out), as the game's f_80746430; a non-finite angle as it is.
pub(super) fn wrap180(a: f32) -> f32 {
    if !a.is_finite() {
        return a;
    }
    let mut a = a % 360.0;
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

/// The pitch of a direction (`x`, `y`, `z`; y up) as the game's f_80738800 gives it: 90 - atan2(its length across, its
/// height), level 0, rising as it points up; `None` when it is too short to have one.
pub(super) fn pitch_of_vector(x: f32, y: f32, z: f32) -> Option<f32> {
    let across = (x * x + z * z).sqrt();
    if !across.is_finite() || !y.is_finite() || across * across + y * y < 1e-6 {
        return None;
    }
    #[allow(clippy::approx_constant, reason = "the C's own constant, for the same numbers")]
    let deg = 180.0f32 / 3.141_592_7;
    Some(90.0 - across.atan2(y) * deg)
}

/// A camera that draws its pitch as pitch + (1 - t) * offset, t easing from 0 to 1 after another camera (the follow
/// camera's blend), started from `pitch_in` with `offset_in`: the offset that keeps the drawn start where it was once the
/// pitch becomes `pitch`, so changing the pitch then adds no jump on top of the game's own blend.
pub(super) fn blend_offset_kept(pitch_in: f32, offset_in: f32, pitch: f32) -> f32 {
    wrap180(pitch_in + offset_in - pitch)
}

/// The view's pitch from the shared camera state at `shared` (its point less its eye, as f_80738800 reads them).
pub(super) fn view_pitch(shared: u64) -> Option<f32> {
    if shared == 0 {
        return None;
    }
    let v = |off: u64| -> Option<[f32; 3]> {
        Some([
            crate::mem::read::<f32>(shared, off)?,
            crate::mem::read::<f32>(shared, off + 4)?,
            crate::mem::read::<f32>(shared, off + 8)?,
        ])
    };
    let (to, from) = (v(layout::SHARED_VIEW_TO)?, v(layout::SHARED_VIEW_FROM)?);
    pitch_of_vector(to[0] - from[0], to[1] - from[1], to[2] - from[2])
}

impl MouseLook {
    /// `camera.aim`: the aiming node at `node`, on the game's thread, once a frame while the game aims.
    pub(super) fn aim(&mut self, h: &mut impl Host, node: u64) {
        if node != 0 {
            self.nodes.other_node_ns = Some(h.now());
        }
        // (the mouse's, and with Disable camera centering the aim's view noted for its end, whatever turns it)
        let mouse = natives(h) && h.nodes_free();
        if node == 0 || !(mouse || (h.centering_disabled() && !h.movie_active())) {
            return;
        }
        let Some(shared) = layout::SHARED.read_ptr(node) else { return };
        let (Some(mut pitch), Some(mut pitch_goal), Some(yaw_goal), Some(yaw)) = (
            layout::AIM_PITCH.read(node),
            layout::AIM_PITCH_GOAL.read(node),
            layout::AIM_YAW_GOAL.read(node),
            layout::SHARED_YAW.read(shared),
        ) else {
            return;
        };
        if !(pitch.is_finite() && pitch_goal.is_finite() && yaw_goal.is_finite() && yaw.is_finite())
            || pitch.abs() > 180.0
            || yaw.abs() > 360.0
        {
            return; // (not the node this build's offsets are for: the stick takes the mouse, as before)
        }
        let now = h.now();
        self.nodes.aim_ns = Some(now);
        self.nodes.aimed = true;
        // (while the game takes no turn the stick's and the mouse's are dropped, and neither turned the camera)
        let dropped = layout::SHARED_FLAGS.read(shared).is_some_and(|f| f & layout::SHARED_NO_INPUT != 0);
        let held = h.held() && !dropped;
        self.turned_by(held, false);
        if mouse {
            h.aim_ran();
        }
        if mouse && self.nodes.last_aim != node {
            self.nodes.last_aim = node;
            if self.nodes.aims_seen < AIMS_SAID {
                h.log(&format!("mouse native: the aiming camera at {node:#x} turns with the mouse"));
            }
            self.nodes.aims_seen = self.nodes.aims_seen.saturating_add(1);
        }
        let (mut lo, mut hi) = pair(node, layout::AIM_LIMITS);
        if !(lo.is_finite() && hi.is_finite() && lo < hi && lo >= -90.0 && hi <= 90.0) {
            (lo, hi) = (-90.0, 90.0);
        }
        // The aim begins (f_827bfed0, the only writer of +0x198): the game starts its pitch at the view's pitch plus a
        // tuned offset and keeps the difference at +0x198 to blend it in, so the view tilted a little as the bow came
        // up. With the mouse the pitch starts at the view's own instead; +0x198 keeps only what the limits cut. A new
        // +0x198 is a new aim
        let bits = crate::mem::read::<u32>(node, layout::AIM_BLEND.offset()).unwrap_or(0);
        if self.nodes.entry != Some((node, bits)) {
            (pitch, pitch_goal) = self.aim_begins(h, node, shared, pitch, pitch_goal, lo, hi, mouse);
            let bits = crate::mem::read::<u32>(node, layout::AIM_BLEND.offset()).unwrap_or(0);
            self.nodes.entry = Some((node, bits));
        }
        self.nodes.aiming = Some(node);
        self.nodes.aim_last_ns = now;
        self.nodes.aim_kept = false;
        self.nodes.aim_shared = shared;
        if h.debug() {
            self.nodes.trace_updates = TRACE_UPDATES;
        }
        if !mouse {
            return;
        }
        let Some((dx, dy)) = h.take() else { return };
        if dx == 0 && dy == 0 {
            return;
        }
        super::super::nudge::record_mouse_motion(dx, dy, now);
        if dropped {
            return; // (the motion is dropped, as the stick's is)
        }
        self.turned_by(held, true);
        let scale = h.aim_scale();
        let (by_yaw, by_pitch) = degrees(h, dx, dy, scale);
        let p = clamp(pitch + by_pitch, lo, hi);
        let pg = clamp(pitch_goal + by_pitch, lo, hi);
        let y = wrap180(yaw + by_yaw);
        let _ = layout::AIM_PITCH.write(node, p);
        let _ = layout::AIM_PITCH_GOAL.write(node, pg);
        let _ = layout::SHARED_YAW.write(shared, y);
        let _ = layout::AIM_YAW_GOAL.write(node, wrap180(yaw_goal + by_yaw));
        self.nodes.aim_applied = self.nodes.aim_applied.wrapping_add(1);
        if self.nodes.aim_applied & 4095 == 1 {
            h.log(&format!(
                "mouse native: {} aim moves applied; pitch {:.2} yaw {:.2}",
                self.nodes.aim_applied,
                f64::from(p),
                f64::from(y)
            ));
        }
    }

    /// `camera.aimed`: the aiming node at `node` worked out the view of this update, `pitch` and `yaw`: after the stick's
    /// turn, which [`MouseLook::aim`] cannot see yet. The follow camera starts from it when the aim ends.
    pub(super) fn aimed(&mut self, h: &mut impl Host, node: u64, pitch: f32, yaw: f32) {
        if self.nodes.aiming.take() != Some(node) || !pitch.is_finite() || !yaw.is_finite() {
            return;
        }
        self.nodes.aim_end = Some(AimEnd { pitch, yaw, ns: h.now() });
    }

    /// The aim's first update: what the follow camera's pitch differs from the view's by (for the aim's end), and the
    /// aim's pitch put at the view's while the mouse (`mouse`: it may turn this aim) turned a camera last; the pitch and
    /// its goal after.
    #[allow(clippy::too_many_arguments, reason = "the aim's update's values, read once")]
    fn aim_begins(
        &mut self,
        h: &mut impl Host,
        node: u64,
        shared: u64,
        pitch: f32,
        pitch_goal: f32,
        lo: f32,
        hi: f32,
        mouse: bool,
    ) -> (f32, f32) {
        // The view's pitch the aim starts from is read another way than the follow camera's: f_827bfed0 takes it from
        // the view's own direction (f_80738800 of shared +0x450 less +0x45c), the follow camera's +0x18c is the angle
        // it circles Link at. In play the two were the same (the difference logged 0.00 at every aim), but it is kept
        // for the aim's end in case a view is found where they part. With a blend the view's pitch is the game's own
        // number, the aim's pitch plus +0x198; without one (the aim took back its last pitch, f_827bfed0's other path)
        // it is worked out as f_80738800 does
        let blend = layout::AIM_BLEND.read(node).unwrap_or(f32::NAN);
        let blended = blend.is_finite() && blend != 0.0 && blend.abs() <= 180.0;
        let view = if blended { Some(wrap180(pitch + blend)) } else { view_pitch(shared) };
        self.nodes.aim_follow_dp = None;
        if self.own_camera != 0
            && looks_like_camera(self.own_camera)
            && let (Some(view), Some(follow)) = (view, PLAYER_CAMERA_PITCH.read(self.own_camera))
        {
            let dp = follow - view;
            if dp.is_finite() && dp.abs() <= 90.0 {
                self.nodes.aim_follow_dp = Some(dp);
            }
        }
        if h.debug() {
            let line = format!(
                "mouse native: the aim begins: the view's pitch {:.2} ({}), the follow camera's {} {:.2}",
                f64::from(view.unwrap_or(0.0)),
                if blended { "blend" } else { "direction" },
                if self.nodes.aim_follow_dp.is_some() { "differs by" } else { "unknown" },
                f64::from(self.nodes.aim_follow_dp.unwrap_or(0.0))
            );
            h.log(&line);
        }
        if !blended || !mouse || !self.mouse_last {
            return (pitch, pitch_goal);
        }
        let start = wrap180(pitch + blend);
        let p = clamp(start, lo, hi);
        let _ = layout::AIM_PITCH.write(node, p);
        let _ = layout::AIM_PITCH_GOAL.write(node, p);
        let _ = layout::AIM_BLEND.write(node, wrap180(start - p));
        (p, p)
    }

    /// Another node ran now and the controller's read leaves it the mouse: the frame's motion into the latch. `false`
    /// when it does not (L, R, the item wheel): the latch is emptied and nothing is taken.
    fn turn_node_ran(&mut self, h: &mut impl Host) -> bool {
        let now = h.now();
        self.nodes.other_node_ns = Some(now);
        self.nodes.turn_ns = Some(now);
        h.turn_ran();
        if !h.nodes_free() {
            self.nodes.latch.clear();
            return false;
        }
        let (dx, dy) = h.take().unwrap_or((0, 0));
        if dx != 0 || dy != 0 {
            super::super::nudge::record_mouse_motion(dx, dy, now);
        }
        self.nodes.latch.add(now, TURN_KEEP_NS, dx, dy);
        true
    }

    /// The degrees of the latch's `axis` (0 the yaw, 1 the pitch), taken, at the Mouse sensitivity times `scale`.
    fn latch_degrees(&mut self, h: &mut impl Host, axis: usize, scale: f64) -> f32 {
        let counts = self.nodes.latch.take(axis);
        if axis == 0 { degrees(h, counts, 0, scale).0 } else { degrees(h, 0, counts, scale).1 }
    }

    /// `camera.turnYaw` (`axis` 0) and `camera.turnPitch` (1), at the turn functions' return: the degrees to add to the
    /// stick's turn of this frame.
    pub(super) fn node_turn(&mut self, h: &mut impl Host, axis: usize) -> f32 {
        if !natives(h) || !self.turn_node_ran(h) {
            return 0.0;
        }
        let by = self.latch_degrees(h, axis, 1.0);
        // (each node counts as turned where it takes the turn: what the game drops turned nothing)
        self.turned_by(h.held(), by != 0.0);
        if by != 0.0 {
            self.nodes.turn_applied = self.nodes.turn_applied.wrapping_add(1);
            if self.nodes.turn_applied & 4095 == 1 {
                h.log(&format!(
                    "mouse native: {} turns of the game's other cameras (riding, events) applied",
                    self.nodes.turn_applied
                ));
            }
        }
        by
    }

    /// `camera.lockOnAim`: the locked-on aim's node at `node`, before it turns its offsets by the stick.
    pub(super) fn lock_aim(&mut self, h: &mut impl Host, node: u64) {
        if node != 0 {
            self.nodes.other_node_ns = Some(h.now());
        }
        if node == 0 || !natives(h) {
            return;
        }
        let (Some(pitch), Some(yaw)) = (layout::LOCK_AIM_PITCH.read(node), layout::LOCK_AIM_YAW.read(node)) else {
            return;
        };
        if !pitch.is_finite() || !yaw.is_finite() || pitch.abs() > 360.0 || yaw.abs() > 360.0 {
            return;
        }
        if !self.turn_node_ran(h) {
            return;
        }
        let (held, moved, dropped) = (h.held(), !self.nodes.latch.empty(), masked(node));
        if !dropped {
            self.turned_by(held, moved);
        }
        if !moved {
            return;
        }
        let scale = h.aim_scale();
        let by_pitch = self.latch_degrees(h, 1, scale);
        let by_yaw = self.latch_degrees(h, 0, scale);
        if dropped {
            return;
        }
        // The offsets, cut as f_827de2a0 cuts them (the pitch's to +0x1d8..+0x1dc and, with the pitch toward the target
        // at +0x1ac, to +0x1a4..+0x1a8; the yaw's to +0x1e0..+0x1e4). The view's own angles only ease toward the
        // target's direction plus the offsets, at 3 degrees a frame at most: the view trailed the mouse. So what the
        // offsets really turned by is added to the view's angles too
        let mut p = wrap180(pitch + by_pitch);
        let mut y = wrap180(yaw + by_yaw);
        let (plo, phi) = pair(node, layout::LOCK_AIM_PITCH_LIMITS);
        if plo.is_finite() && phi.is_finite() && plo < phi {
            p = clamp(p, plo, phi);
        }
        let (tlo, thi) = pair(node, layout::LOCK_AIM_TOWARD_LIMITS);
        let base = layout::LOCK_AIM_TOWARD.read(node).unwrap_or(f32::NAN);
        if tlo.is_finite() && thi.is_finite() && base.is_finite() && tlo < thi {
            let t = wrap180(base + p);
            p = wrap180(p - t + clamp(t, tlo, thi));
        }
        let (ylo, yhi) = pair(node, layout::LOCK_AIM_YAW_LIMITS);
        if ylo.is_finite() && yhi.is_finite() && ylo < yhi {
            y = clamp(y, ylo, yhi);
        }
        let view_pitch = layout::LOCK_AIM_VIEW_PITCH.read(node).unwrap_or(f32::NAN);
        let view_yaw = layout::LOCK_AIM_VIEW_YAW.read(node).unwrap_or(f32::NAN);
        let _ = layout::LOCK_AIM_PITCH.write(node, p);
        let _ = layout::LOCK_AIM_YAW.write(node, y);
        if view_pitch.is_finite() {
            let _ = layout::LOCK_AIM_VIEW_PITCH.write(node, wrap180(view_pitch + wrap180(p - pitch)));
        }
        if view_yaw.is_finite() {
            let _ = layout::LOCK_AIM_VIEW_YAW.write(node, wrap180(view_yaw + wrap180(y - yaw)));
        }
    }

    /// `camera.lockOn`: Z-targeting's node at `node` runs; which node and in which mode is said in the log with
    /// `HOS_MOUSE_DEBUG`, at each change (what an in-game check of these cameras needs to know).
    pub(super) fn lock_on_seen(&mut self, h: &mut impl Host, node: u64) {
        if node != 0 {
            let now = h.now();
            self.nodes.lock_on_ns = Some(now);
            self.nodes.other_node_ns = Some(now);
        }
        if node == 0 || !natives(h) {
            return;
        }
        let mode = layout::LOCK_ON_MODE.read(node).unwrap_or(-1);
        let seen = Some((node, mode));
        if self.nodes.lock_on == seen {
            return;
        }
        self.nodes.lock_on = seen;
        if !h.debug() {
            return;
        }
        let vtable = crate::mem::read::<u64>(node, 0).unwrap_or(0);
        let which = match vtable {
            layout::LOCK_ON_VTABLE => "LockOn",
            layout::TARGET_VTABLE => "Target",
            _ => "unknown",
        };
        h.log(&format!("mouse native: the lock-on node at {node:#x} ({which}, vtable {vtable:#x}) is in mode {mode}"));
    }

    /// `camera.lockOnYaw` (`axis` 0, the yaw's offset) and `camera.lockOnPitch` (1, the pitch) of f_8072da10: the
    /// degrees the mouse turned the node's angle by, for the site to add to the turn of this frame; 0 with nothing done.
    pub(super) fn lock_on(&mut self, h: &mut impl Host, node: u64, mode: u32, axis: usize) -> f32 {
        if node != 0 {
            let now = h.now();
            self.nodes.lock_on_ns = Some(now);
            self.nodes.other_node_ns = Some(now);
        }
        if node == 0 || !natives(h) || mode != layout::LOCK_ON_PLAYERS {
            return 0.0;
        }
        let field = if axis == 0 { layout::LOCK_ON_YAW } else { layout::LOCK_ON_PITCH };
        let Some(angle) = field.read(node) else { return 0.0 };
        if !angle.is_finite() || angle.abs() > 360.0 {
            return 0.0; // (not the node this build's offsets are for)
        }
        if !self.turn_node_ran(h) {
            return 0.0;
        }
        let by = self.latch_degrees(h, axis, 1.0);
        if masked(node) {
            return 0.0;
        }
        self.turned_by(h.held(), by != 0.0);
        if by == 0.0 {
            return 0.0;
        }
        let _ = field.write(node, wrap180(angle + by));
        by
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_and_cuts_as_the_game() {
        assert_eq!(wrap180(-179.5 - 1.0).to_bits(), 179.5f32.to_bits());
        assert_eq!(wrap180(180.0).to_bits(), (-180.0f32).to_bits());
        assert_eq!(wrap180(540.0).to_bits(), (-180.0f32).to_bits());
        assert!(wrap180(f32::NAN).is_nan());
        assert_eq!(clamp(5.0, -1.0, 2.0).to_bits(), 2.0f32.to_bits());
        assert_eq!(clamp(5.0, f32::NAN, f32::NAN).to_bits(), 5.0f32.to_bits(), "a NaN limit keeps none");
    }

    #[test]
    fn a_directions_pitch_is_the_games() {
        assert!((pitch_of_vector(0.0, 1.0, 1.0).unwrap() - 45.0).abs() < 1e-4);
        assert!((pitch_of_vector(0.0, 1.0, 2.0).unwrap() - 26.565).abs() < 1e-3);
        assert!(pitch_of_vector(0.0, 0.0, 0.0).is_none(), "too short");
    }

    #[test]
    fn the_latch_shares_a_frames_motion_and_drops_what_waits() {
        let mut l = Latch::new();
        l.add(1_000, TURN_KEEP_NS, 10, 4);
        assert_eq!(l.take(0), 10);
        l.add(1_001, TURN_KEEP_NS, 0, 0);
        assert_eq!(l.take(1), 4, "the other axis kept for the second call");
        l.add(2_000, TURN_KEEP_NS, 0, 5);
        l.add(2_000 + TURN_KEEP_NS + 1, TURN_KEEP_NS, 0, 0);
        assert_eq!(l.take(1), 0, "kept too long: dropped");
    }
}
