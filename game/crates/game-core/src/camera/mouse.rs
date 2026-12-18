//! The native mouse look (the Insert menu's "Mouse camera"): the captured mouse turns the player camera's own yaw and
//! pitch, in degrees, with no dead zone, no response curve, no smoothing and no top speed.
//!
//! The player camera's update (f_80644c80, the site `camera.update`) calls [`update`] first, on the game's thread,
//! once a frame while that camera runs, unless a mod's camera rig drives the player's facing ([`super::facing_hook`]).
//! The camera holds its pitch limits at +0x178, its pitch at +0x18c, its yaw at +0x1a4 and its state at +0x204
//! ([`crate::layout::camera`]). Yaw falls as the view turns right and pitch rises as it tilts down.
//!
//! In its state 3 the camera follows Link by itself: it eases the pitch back toward its rest and turns the yaw back
//! behind him as he walks. So the angles the mouse chose are kept here (the target) and put back into the camera every
//! frame: the camera's easing, follow and collision still run inside a frame, but never add up over frames. The game's
//! own right stick (the camera's keys, a pad) is let through: while it turns the camera, its angles become the
//! mouse's new start.
//!
//! The camera is the mouse's only while the game gives it free control: its state is 3 or 4, it ran within the last
//! 150 ms, and the game holds none of the buttons that take the right stick (L, R). Otherwise the motion is the right
//! stick's, as before, or another node's: the aim, the cameras the stick turns, the aim while locked on and Z-targeting
//! take the mouse's motion themselves ([`nodes`]), and this camera yields to them while they run. With Disable camera
//! centering it starts from where the aim looked when an aim ends. The host keeps that handshake with the controller's reads, the switches and menu rows,
//! and the mouse's motion (host/mouse_native.c, through [`host_sys::mouse::camera`]); this module does the turn.
//!
//! A map's load starts the mouse again from the game's angles: while it loads (or when its name is seen changed), while
//! its arrival's events play and for a few updates after, the camera's angles at each update are the mouse's start (the mouse still turns them), so the
//! new map's camera stands where the game put it, behind Link, and not where the mouse held it in the map left
//! (Longshot #1728).
//!
//! An input recording (issue 1113) takes each update's decisions down (whether the mouse camera was on, whether the
//! game left the camera free, whether a stick turned it, and the degrees the mouse turned it by), and a replay gives
//! them back at the same update in place of the mouse, the menu's row and the window's clock
//! ([`host_sys::movie::cam_begin`]).
//!
//! This is host/mouse_native.c's `hos_mouse_camera`, ported with its exact maths (f32 angles, an f64 scale, the IEEE
//! remainder for the wrap).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU64, Ordering};

use host_sys::movie::Cam;

use crate::layout::camera as layout;
use crate::locations::Location;
use crate::lock;

/// Degrees a mouse count turns the camera by at sensitivity 1.
const DEG_PER_COUNT: f64 = 0.1;
/// The camera states logged as leaving the mouse to the stick, at most.
const STATES_SAID: usize = 8;
/// The cameras logged as turning with the mouse, at most.
const CAMERAS_SAID: u32 = 8;
/// The camera's updates after a map's load and its arrival's events, in which the game's angles are still the mouse's
/// start: the new map's camera is put behind Link over its first frames.
const SETTLE_UPDATES: u32 = 30;

/// What the mouse look asks of the host (and of a recording); [`Live`] in the game, a stand-in in the tests.
pub(crate) trait Host {
    /// Whether a recording is recorded or played now.
    fn movie_active(&mut self) -> bool;
    /// The recording's begin for the camera at `cam` (-1 none, 0 recording, 1 playing).
    fn cam_begin(&mut self, c: &mut Cam, cam: u64) -> i32;
    /// The recording's end of the update.
    fn cam_end(&mut self, c: &Cam);
    /// Whether the native mouse camera is on.
    fn on(&mut self) -> bool;
    /// The camera is not the view now.
    fn away(&mut self);
    /// The camera ran now in `state`: whether it had not for 150 ms.
    fn ran(&mut self, state: u32) -> bool;
    /// Whether the game gives the camera free control now.
    fn free(&mut self) -> bool;
    /// Whether the player's own stick turns the camera.
    fn held(&mut self) -> bool;
    /// The mouse's motion, when captured (and not a mod's).
    fn take(&mut self) -> Option<(i32, i32)>;
    /// The menu's Mouse sensitivity.
    fn sensitivity(&mut self) -> f64;
    /// Whether the horizontal (`vertical` false) or vertical motion is inverted.
    fn inverted(&mut self, vertical: bool) -> bool;
    /// Whether a map loads now (`Sequence_IsLoadingBanc`).
    fn loading(&mut self) -> bool;
    /// Whether an event plays now (EventMgr's: a map change's arrival, a cutscene, Navi's words).
    fn event(&mut self) -> bool;
    /// The map's name's hash now (`Sequence_CurrentBanc`), `None` when not read or none.
    fn map(&mut self) -> Option<u32>;
    /// A line in the log.
    fn log(&mut self, line: &str);
    /// The host's clock, in ns (`hos_now_ns`).
    fn now(&mut self) -> i64;
    /// Whether the controller's read leaves the other nodes the mouse: none of the buttons the game takes the right
    /// stick for (L, R) is held, and the item wheel is not open.
    fn nodes_free(&mut self) -> bool;
    /// The aiming node took the mouse now (`nodes::aim`): the controller's read keeps the motion for it.
    fn aim_ran(&mut self);
    /// A turn function, the locked-on aim or Z-targeting ran now: likewise.
    fn turn_ran(&mut self);
    /// The menu's Mouse aim sensitivity, as a factor of the camera's (1 the same).
    fn aim_scale(&mut self) -> f64;
    /// Whether the Controls row Disable camera centering is on (the camera-centering system mod's setting).
    fn centering_disabled(&mut self) -> bool;
    /// `HOS_MOUSE_DEBUG`: the log says the lock-on nodes, the aims' starts and the follow camera after each aim.
    fn debug(&mut self) -> bool;
}

/// The host as the game has it.
struct Live;

impl Host for Live {
    fn movie_active(&mut self) -> bool {
        host_sys::movie::active()
    }
    fn cam_begin(&mut self, c: &mut Cam, cam: u64) -> i32 {
        // (the object the camera's update reads what it eases to from, when this build names its slot)
        let slot = Location::camera_viewInputs.addr();
        let inputs = (slot != 0)
            .then(|| crate::mem::read_ptr(slot, 0))
            .flatten()
            .filter(|&source| source >= 0x8000_0000)
            .and_then(|source| source.checked_add(layout::VIEW_INPUTS_AT));
        let Some(block) = cam.checked_add(layout::PLAYER_CAMERA_BLOCK) else { return -1 };
        host_sys::movie::cam_begin(c, block, inputs)
    }
    fn cam_end(&mut self, c: &Cam) {
        host_sys::movie::cam_end(c);
    }
    fn on(&mut self) -> bool {
        host_sys::mouse::camera::on()
    }
    fn away(&mut self) {
        host_sys::mouse::camera::away();
    }
    fn ran(&mut self, state: u32) -> bool {
        host_sys::mouse::camera::ran(state)
    }
    fn free(&mut self) -> bool {
        host_sys::mouse::camera::free()
    }
    fn held(&mut self) -> bool {
        host_sys::mouse::camera::stick_held()
    }
    fn take(&mut self) -> Option<(i32, i32)> {
        host_sys::mouse::camera::take()
    }
    fn sensitivity(&mut self) -> f64 {
        host_sys::mouse::camera::sensitivity()
    }
    fn inverted(&mut self, vertical: bool) -> bool {
        host_sys::mouse::camera::inverted(vertical)
    }
    fn loading(&mut self) -> bool {
        crate::flags::GameData::current().and_then(crate::state::loading) == Some(true)
    }
    fn event(&mut self) -> bool {
        crate::state::event_running()
    }
    fn map(&mut self) -> Option<u32> {
        let name = crate::state::map(crate::flags::GameData::current()?)?;
        (!name.is_empty()).then(|| crate::flags::hash(name.as_bytes()))
    }
    fn log(&mut self, line: &str) {
        host_sys::log::info(line);
    }
    fn now(&mut self) -> i64 {
        host_sys::time::now_ns()
    }
    fn nodes_free(&mut self) -> bool {
        host_sys::mouse::camera::nodes_free()
    }
    fn aim_ran(&mut self) {
        host_sys::mouse::camera::aim_ran();
    }
    fn turn_ran(&mut self) {
        host_sys::mouse::camera::turn_ran();
    }
    fn aim_scale(&mut self) -> f64 {
        host_sys::mouse::camera::aim_scale()
    }
    fn centering_disabled(&mut self) -> bool {
        CENTERING_DISABLED.load(Ordering::Relaxed)
    }
    fn debug(&mut self) -> bool {
        host_sys::mouse::camera::debug()
    }
}

/// Whether the Controls row Disable camera centering is on: the camera-centering system mod sets it from its setting
/// while it runs (off otherwise, the game as shipped). With it, the follow camera keeps the aim's view when an aim ends.
pub static CENTERING_DISABLED: AtomicBool = AtomicBool::new(false);

/// The mouse look's own state across updates.
#[derive(Debug)]
pub(crate) struct MouseLook {
    /// The last camera seen turning with the mouse (for the log).
    last_camera: u64,
    /// The camera the target belongs to.
    own_camera: u64,
    /// The mouse's yaw and pitch: the game's own follow is undone every frame.
    target_yaw: f32,
    target_pitch: f32,
    /// Whether the target holds (else it starts again from the camera's angles).
    target_ok: bool,
    /// Whether the game's own stick turned the camera at the last update: the game turned the angles after that
    /// update's start was taken, so the target is one turn behind the camera's angles.
    was_held: bool,
    /// Updates left in which the game's angles are the mouse's start after a map's load ([`SETTLE_UPDATES`]); while a
    /// map loads or its arrival's events play it stays at the full count.
    settle: u32,
    /// Whether a load was seen and its settle has not run out.
    after_load: bool,
    /// The map's name's hash at the last update that read one.
    map: Option<u32>,
    /// Moves applied (for the log).
    applied: u64,
    /// Cameras seen (for the log).
    cameras_seen: u32,
    /// The states logged as leaving the mouse to the stick.
    said: [u32; STATES_SAID],
    nsaid: usize,
    /// The other nodes' state ([`nodes`]).
    nodes: nodes::Nodes,
}

impl MouseLook {
    pub(crate) const fn new() -> Self {
        Self {
            last_camera: 0,
            own_camera: 0,
            target_yaw: 0.0,
            target_pitch: 0.0,
            target_ok: false,
            was_held: false,
            settle: 0,
            after_load: false,
            map: None,
            applied: 0,
            cameras_seen: 0,
            said: [0; STATES_SAID],
            nsaid: 0,
            nodes: nodes::Nodes::new(),
        }
    }

    /// One update of the player camera at `cam`, before it reads its input.
    pub(crate) fn update(&mut self, h: &mut impl Host, cam: u64) {
        let (nudge_yaw, nudge_pitch) = take_nudge();
        if cam == 0 {
            set_telemetry_camera_state(false, false);
            return;
        }
        // (no recording written or played: the mouse camera's row first, and nothing of the guest's read while it is
        // off. With one, every update goes through it, the native camera on or not)
        let recorded = h.movie_active();
        let native = if recorded { None } else { Some(h.on()) };
        if !looks_like_camera(cam) {
            set_telemetry_camera_state(false, false);
            return;
        }
        let now = h.now();
        if native == Some(false) {
            let state = layout::PLAYER_CAMERA_STATE.read(cam);
            let held = h.held();
            let free_ctrl = h.nodes_free();
            let is_free = state.is_some_and(|s| layout::PLAYER_CAMERA_FREE.contains(&s))
                && free_ctrl
                && !h.loading()
                && !h.event()
                && !self.nodes.other_recent(now);
            set_telemetry_camera_state(is_free, held);
            if held {
                record_manual_activity(now);
            }
            if is_free
                && (nudge_yaw != 0.0 || nudge_pitch != 0.0)
                && let (Some(yaw), Some(pitch)) =
                    (layout::PLAYER_CAMERA_YAW.read(cam), layout::PLAYER_CAMERA_PITCH.read(cam))
            {
                let lo = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS).unwrap_or(f32::NAN);
                let hi = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS + 4).unwrap_or(f32::NAN);
                let (ny, np) = apply_nudge_angles(yaw, pitch, nudge_yaw, nudge_pitch, lo, hi);
                if ny.is_finite() && np.is_finite() {
                    let _ = layout::PLAYER_CAMERA_YAW.write(cam, ny);
                    let _ = layout::PLAYER_CAMERA_PITCH.write(cam, np);
                }
            }
            return;
        }
        // (the angles the game left in the camera: the aim's end below, and the trace)
        let pitch_in = layout::PLAYER_CAMERA_PITCH.read(cam).unwrap_or(f32::NAN);
        let yaw_in = layout::PLAYER_CAMERA_YAW.read(cam).unwrap_or(f32::NAN);
        let mut mc = Cam::default();
        let movie = if recorded { h.cam_begin(&mut mc, cam) } else { -1 };
        let native = native.unwrap_or_else(|| if movie == 1 { mc.native != 0 } else { h.on() });
        if movie == 0 {
            mc.native = u8::from(native);
        }
        if !native {
            end(h, movie, &mc);
            return;
        }
        // (read at every update, whatever the camera's state: a load may pass while another camera has the view)
        let settling = self.settling(h);
        // Only while it is the view: following Link (3) or turned by the player (4). Aiming the slingshot in first
        // person leaves this camera updating in state 0 while another one draws; in any other state the mouse is the
        // right stick, which those views turn by.
        let Some(state) = layout::PLAYER_CAMERA_STATE.read(cam) else {
            end(h, movie, &mc);
            return;
        };
        if !layout::PLAYER_CAMERA_FREE.contains(&state) {
            set_telemetry_camera_state(false, false);
            h.away();
            self.target_ok = false; // (the game's angles may change while another camera owns the view)
            if !self.said[..self.nsaid].contains(&state) && self.nsaid < STATES_SAID {
                self.said[self.nsaid] = state;
                self.nsaid += 1;
                h.log(&format!("mouse native: camera state {state}: the mouse is the right stick"));
            }
            self.trace(h, cam, state, pitch_in, yaw_in, "left to the game (its state)");
            end(h, movie, &mc);
            return;
        }
        // (an update missed for a while: a mod's rig drove the yaw meanwhile; start again from the camera's angles)
        if h.ran(state) {
            self.target_ok = false;
        }
        let free = if movie == 1 { mc.free != 0 } else { h.free() };
        let held = if movie == 1 { mc.held != 0 } else { h.held() };
        if movie == 0 {
            mc.free = u8::from(free);
            mc.held = u8::from(held);
        }
        // (or the game aims, and the motion is the aiming node's alone, nodes::aim; or another node the stick turns is
        // the view (riding, an event's camera, the locked-on aim, Z-targeting: nodes::turn, lock_aim, lock_on) while
        // this camera still updates behind it in state 3 or 4, and the motion is that node's. This camera's own stick
        // turns do not go through the turn functions, so it never yields to itself. With an input recording none of
        // those take the mouse (nodes::natives), and nothing here yields to them or keeps the aim's view)
        let now = h.now();
        let aim_recent = !recorded && self.nodes.aim_ns.is_some_and(|t| now.saturating_sub(t) < nodes::YIELD_NS);
        // (the aim's end does not wait out the aim's yield: the camera is put where the aim looked from the first frame
        // it is the view again. Waiting the 50 ms let the game recentre it for about three frames first, a flick up and
        // back seen in play. The motion still waits: the aim may run again in this frame)
        let keep_aim = !recorded
            && self.nodes.aim_end.is_some_and(|e| now.saturating_sub(e.ns) < nodes::KEEP_NS)
            && h.centering_disabled();
        let turn_recent = !recorded && self.nodes.turn_ns.is_some_and(|t| now.saturating_sub(t) < nodes::YIELD_NS);
        if !free || (aim_recent && !keep_aim && !self.nodes.aim_kept) || turn_recent {
            // (a menu, an item wheel, a lock-on: the game's camera, and the motion is the right stick's; or another
            // node's)
            set_telemetry_camera_state(false, held);
            if held {
                record_manual_activity(now);
            }
            self.target_ok = false;
            self.nodes.aim_kept = false;
            let did = if free { "left to the game (yield)" } else { "left to the game (not free)" };
            self.trace(h, cam, state, pitch_in, yaw_in, did);
            end(h, movie, &mc);
            return;
        }
        if self.last_camera != cam {
            self.last_camera = cam;
            if self.cameras_seen < CAMERAS_SAID {
                h.log(&format!("mouse native: the player camera at {cam:#x} turns with the mouse"));
            }
            self.cameras_seen = self.cameras_seen.saturating_add(1);
        }
        // (a new camera, one the game's own stick turned, or a new map's: its angles now are where the mouse starts from)
        // (the update after the stick's last one too: the game turned the camera after this look took its start, so the
        // target is a turn behind, and putting it back would snap the view back for a frame as the stick is let go)
        let stick = held || self.was_held;
        self.was_held = held;
        // (a replay wrote the recording's view into the camera at this update (HOS_INPUT_SYNC, or its start): the
        // angles held here are the replay's own, which drifted; the recording's are the camera's now. Without this the
        // correction was written over by the held angles below and never reached the game)
        let put = movie == 1 && mc.put != 0;
        if !self.target_ok || self.own_camera != cam || stick || settling || put {
            let (Some(yaw), Some(pitch)) = (layout::PLAYER_CAMERA_YAW.read(cam), layout::PLAYER_CAMERA_PITCH.read(cam))
            else {
                end(h, movie, &mc);
                return;
            };
            self.own_camera = cam;
            self.target_yaw = yaw;
            self.target_pitch = pitch;
            self.target_ok = true;
        }
        // The aim just ended and Disable camera centering is on: the game put this camera back behind Link, at its rest
        // pitch. It starts from where the aim looked instead (the two cameras' angles are the same ones: the aim takes
        // its first from this camera's view, f_827bfed0)
        if keep_aim && let Some(e) = self.nodes.aim_end {
            let lo = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS).unwrap_or(f32::NAN);
            let hi = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS + 4).unwrap_or(f32::NAN);
            // (the aim's pitch is the view's; this camera's is that plus what it differed by as the aim began)
            self.target_yaw = e.yaw;
            self.target_pitch = nodes::clamp(e.pitch + self.nodes.aim_follow_dp.unwrap_or(0.0), lo, hi);
            // The pitch this camera draws is not +0x18c alone: f_80644c80 (80646ba0) draws +0x18c plus (1 - its blend)
            // times +0x190, and as the aim ends the game puts +0x18c back at rest and +0x190 at the last view less that
            // rest, so the drawn view starts where the aim looked and eases to the rest. With +0x18c now the aim's,
            // that offset was added on top: the view jumped by it and eased back (a flick up of about 11 degrees, traced
            // in play). The offset is moved so the drawn view still starts at the same place, now also where it stays
            if let Some(blend) = layout::PLAYER_CAMERA_PITCH_BLEND.read(cam)
                && blend.is_finite()
                && blend.abs() <= 360.0
                && pitch_in.is_finite()
            {
                let _ = layout::PLAYER_CAMERA_PITCH_BLEND
                    .write(cam, nodes::blend_offset_kept(pitch_in, blend, self.target_pitch));
            }
            h.log(&format!(
                "mouse native: the camera keeps the aim's view (pitch {:.2}, the aim's {:.2}; yaw {:.2})",
                f64::from(self.target_pitch),
                f64::from(e.pitch),
                f64::from(self.target_yaw)
            ));
            self.nodes.aim_kept = true; // (and holds it through the rest of the yield, frame by frame)
        }
        self.nodes.aim_end = None;
        let (mut dyaw, mut dpitch, mut moved) = (0.0f32, 0.0f32, false);
        if movie == 1 {
            (moved, dyaw, dpitch) = (mc.moved != 0, mc.dyaw, mc.dpitch);
        } else if !aim_recent
            && let Some((dx, dy)) = h.take()
            && (dx != 0 || dy != 0)
        {
            record_mouse_motion(dx, dy, now);
            let (sens, invert_x, invert_y) = (h.sensitivity(), h.inverted(false), h.inverted(true));
            (dyaw, dpitch) = turn(dx, dy, sens, invert_x, invert_y);
            moved = true;
        }
        if moved {
            let lo = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS).unwrap_or(f32::NAN);
            let hi = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS + 4).unwrap_or(f32::NAN);
            (self.target_yaw, self.target_pitch) = apply(self.target_yaw, self.target_pitch, dyaw, dpitch, lo, hi);
            self.applied = self.applied.wrapping_add(1);
            if self.applied & 4095 == 1 {
                h.log(&format!(
                    "mouse native: {} moves applied; pitch {:.2} yaw {:.2}",
                    self.applied,
                    f64::from(self.target_pitch),
                    f64::from(self.target_yaw)
                ));
            }
        }
        if movie == 0 {
            mc.moved = u8::from(moved);
            mc.dyaw = dyaw;
            mc.dpitch = dpitch;
        }
        end(h, movie, &mc);
        let is_free_now = !recorded && free && !settling && !h.event() && !aim_recent && !turn_recent && !self.nodes.other_recent(now);
        set_telemetry_camera_state(is_free_now, held);
        if held {
            record_manual_activity(now);
        }
        if is_free_now && (nudge_yaw != 0.0 || nudge_pitch != 0.0) {
            let lo = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS).unwrap_or(f32::NAN);
            let hi = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS + 4).unwrap_or(f32::NAN);
            (self.target_yaw, self.target_pitch) =
                apply_nudge_angles(self.target_yaw, self.target_pitch, nudge_yaw, nudge_pitch, lo, hi);
        }
        // (put back every frame. Never a NaN or an infinity: the angles start again from the game's next update)
        if !self.target_yaw.is_finite() || !self.target_pitch.is_finite() {
            self.target_ok = false;
            return;
        }
        let _ = layout::PLAYER_CAMERA_YAW.write(cam, self.target_yaw);
        let _ = layout::PLAYER_CAMERA_PITCH.write(cam, self.target_pitch);
        self.trace(h, cam, state, pitch_in, yaw_in, "put");
    }

    /// `HOS_MOUSE_DEBUG`: the follow camera update by update for [`nodes::TRACE_UPDATES`] of them after each aim: its
    /// state, the angles the game left in it, what the update did, and the view's own pitch on screen (the aim's shared
    /// state's, last frame's), to see what moves the view as the aim ends.
    fn trace(&mut self, h: &mut impl Host, cam: u64, state: u32, pitch_in: f32, yaw_in: f32, did: &str) {
        if self.nodes.trace_updates == 0 {
            return;
        }
        self.nodes.trace_updates -= 1;
        let view = nodes::view_pitch(self.nodes.aim_shared).unwrap_or(f32::NAN);
        #[allow(clippy::cast_precision_loss, reason = "milliseconds for the log")]
        let ms = h.now().saturating_sub(self.nodes.aim_last_ns) as f64 / 1e6;
        let now_pitch = layout::PLAYER_CAMERA_PITCH.read(cam).unwrap_or(f32::NAN);
        let now_yaw = layout::PLAYER_CAMERA_YAW.read(cam).unwrap_or(f32::NAN);
        h.log(&format!(
            "mouse native trace: {ms:+.1} ms after the aim, state {state}, the game left pitch {:.2} yaw {:.2}, view \
             {:.2}; {did} pitch {:.2} yaw {:.2}",
            f64::from(pitch_in),
            f64::from(yaw_in),
            f64::from(view),
            f64::from(now_pitch),
            f64::from(now_yaw)
        ));
    }

    /// Whether the game's angles are the mouse's start at this update because a map loaded (Longshot #1728): while it
    /// loads (or at the update its name is seen changed), while its arrival's events play, and for [`SETTLE_UPDATES`]
    /// after them. The camera is the same object
    /// across the load, and its yaw is kept in the map's own frame: the new map puts it behind Link, and the angles
    /// the mouse held in the map left, put back over that, point another way there. Events alone (Navi's words as Link walks) never start it, so the
    /// game's follow does not creep back in while one plays.
    fn settling(&mut self, h: &mut impl Host) -> bool {
        // (a load between two updates, on a fast PC, shows only as the map's name changing: the camera ran within
        // 150 ms and in state 3 throughout)
        let map = h.map();
        let changed = matches!((self.map, map), (Some(a), Some(b)) if a != b);
        if map.is_some() {
            self.map = map;
        }
        if changed || h.loading() {
            self.after_load = true;
            self.settle = SETTLE_UPDATES;
            return true;
        }
        if !self.after_load {
            return false;
        }
        if h.event() {
            self.settle = SETTLE_UPDATES;
            return true;
        }
        self.settle = self.settle.saturating_sub(1);
        if self.settle == 0 {
            self.after_load = false;
        }
        true
    }
}

/// The update's decisions to the recording, when one is recorded or played (`movie` 0 or 1).
fn end(h: &mut impl Host, movie: i32, mc: &Cam) {
    if movie >= 0 {
        h.cam_end(mc);
    }
}

/// A camera's angles as the game keeps them: its limits in order within ±90, its angles finite, its yaw within ±360.
fn looks_like_camera(cam: u64) -> bool {
    let read = |off| crate::mem::read::<f32>(cam, off);
    let (Some(lo), Some(hi), Some(p), Some(y)) = (
        read(layout::PLAYER_CAMERA_LIMITS),
        read(layout::PLAYER_CAMERA_LIMITS + 4),
        read(layout::PLAYER_CAMERA_PITCH.offset()),
        read(layout::PLAYER_CAMERA_YAW.offset()),
    ) else {
        return false;
    };
    lo.is_finite()
        && hi.is_finite()
        && lo < hi
        && lo >= -90.0
        && hi <= 90.0
        && p.is_finite()
        && y.is_finite()
        && y.abs() <= 360.0
}

/// The degrees a motion of `dx`, `dy` counts turns the camera by: (taken off the yaw, added to the pitch), each
/// direction turned around when inverted. The C's `(float)((invert ? -d : d) * k)`, `k` an f64.
#[allow(clippy::cast_possible_truncation, reason = "the camera's angles are f32: the C's cast")]
pub(crate) fn turn(dx: i32, dy: i32, sensitivity: f64, invert_x: bool, invert_y: bool) -> (f32, f32) {
    let k = DEG_PER_COUNT * sensitivity;
    let x = if invert_x { dx.wrapping_neg() } else { dx };
    let y = if invert_y { dy.wrapping_neg() } else { dy };
    ((f64::from(x) * k) as f32, (f64::from(y) * k) as f32)
}

/// The target turned by (`dyaw`, `dpitch`): the yaw wrapped to -180..180 in one step, the pitch kept within `lo` and
/// `hi` (a NaN limit keeps none).
pub(crate) fn apply(yaw: f32, pitch: f32, dyaw: f32, dpitch: f32, lo: f32, hi: f32) -> (f32, f32) {
    let yaw = remainder360(yaw - dyaw);
    let mut pitch = pitch + dpitch;
    if pitch < lo {
        pitch = lo;
    }
    if pitch > hi {
        pitch = hi;
    }
    (yaw, pitch)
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
    apply(yaw, pitch, -nudge_yaw, nudge_pitch, lo, hi)
}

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
    /// Raw horizontal mouse motion counts since last sample.
    pub mouse_dx: i32,
    /// Raw vertical mouse motion counts since last sample.
    pub mouse_dy: i32,
    /// Whether the player's right stick is actively steering the camera.
    pub stick_active: bool,
    /// Whether the player camera is in free control (not in lock-on, aiming, riding, or cutscene).
    pub free_camera: bool,
    /// Milliseconds elapsed since last manual mouse or right-stick look activity.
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

/// Queues a smooth yaw/pitch nudge (clamped to `[-NUDGE_MAX_DEG, NUDGE_MAX_DEG]`) for the next camera update.
pub(crate) fn queue_nudge(dyaw: f32, dpitch: f32) {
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

pub(crate) fn take_nudge() -> (f32, f32) {
    let bits = with_nudge(|n| n.packed.swap(0, Ordering::Relaxed));
    (f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32))
}

pub(crate) fn record_mouse_motion(dx: i32, dy: i32, now_ns: i64) {
    with_telemetry(|t| {
        t.mouse_dx.fetch_add(dx, Ordering::Relaxed);
        t.mouse_dy.fetch_add(dy, Ordering::Relaxed);
        t.last_manual_ns.store(now_ns, Ordering::Relaxed);
    });
}

pub(crate) fn record_manual_activity(now_ns: i64) {
    with_telemetry(|t| {
        t.last_manual_ns.store(now_ns, Ordering::Relaxed);
    });
}

pub(crate) fn set_telemetry_camera_state(free_camera: bool, stick_active: bool) {
    with_telemetry(|t| {
        t.free_camera.store(free_camera, Ordering::Relaxed);
        t.stick_active.store(stick_active, Ordering::Relaxed);
    });
}

/// Samples accumulated mouse motion and free/manual telemetry, resetting the per-frame mouse delta to 0.
pub(crate) fn sample_look_delta() -> LookDelta {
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

/// Resets fake-game nudge and look telemetry state.
#[cfg(any(test, feature = "fake"))]
pub(crate) fn fake_reset_extensions() {
    with_nudge(|n| n.packed.store(0, Ordering::Relaxed));
    with_telemetry(|t| {
        t.mouse_dx.store(0, Ordering::Relaxed);
        t.mouse_dy.store(0, Ordering::Relaxed);
        t.stick_active.store(false, Ordering::Relaxed);
        t.free_camera.store(true, Ordering::Relaxed);
        t.last_manual_ns.store(0, Ordering::Relaxed);
    });
}

/// Sets fake-game look telemetry fields (only used in `modtool`'s FakeGame harness).
#[cfg(feature = "fake")]
pub(crate) fn fake_set_look_delta(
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
            let ns = now.saturating_sub(ms.max(0).saturating_mul(1_000_000));
            t.last_manual_ns.store(ns.max(1), Ordering::Relaxed);
        }
    });
}

/// C's `remainderf(x, 360.0f)`: `x` less the nearest multiple of 360 (ties to the even multiple), exact.
#[allow(clippy::cast_possible_truncation, reason = "the remainder of an f32 by 360 is an f32, exactly")]
pub(crate) fn remainder360(x: f32) -> f32 {
    let x = f64::from(x);
    // (fmod is exact: r has x's sign and |r| < 360; x % 720 tells whether the truncated quotient is odd)
    let r = x % 360.0;
    let odd = (x % 720.0).abs() >= 360.0;
    let r = if r.abs() > 180.0 || (r.abs() == 180.0 && odd) { r - 360.0f64.copysign(r) } else { r };
    r as f32
}

/// The mouse look's state, on the game's thread (the camera's update).
static LOOK: Mutex<MouseLook> = Mutex::new(MouseLook::new());

/// `camera.update`'s call: the player camera at `cam`, before its update reads anything, turned by the mouse.
pub fn update(cam: u64) {
    look().update(&mut Live, cam);
}

/// `camera.aim`'s call: the aiming node at `node`, before its update reads its angles.
pub fn aim(node: u64) {
    look().aim(&mut Live, node);
}

/// `camera.turnYaw`'s (`axis` 0) and `camera.turnPitch`'s (1) call: the degrees to add to the stick's turn of this
/// frame (exactly 0 with nothing to add).
#[must_use]
pub fn node_turn(axis: usize) -> f32 {
    look().node_turn(&mut Live, axis)
}

/// `camera.lockOnAim`'s call: the locked-on aim's node at `node`, before it turns its offsets by the stick.
pub fn lock_aim(node: u64) {
    look().lock_aim(&mut Live, node);
}

/// `camera.lockOn`'s call: Z-targeting's node at `node`, before its update.
pub fn lock_on_seen(node: u64) {
    look().lock_on_seen(&mut Live, node);
}

/// `camera.lockOnYaw`'s (`axis` 0) and `camera.lockOnPitch`'s (1) call: Z-targeting's node at `node` in `mode` (the one
/// the frame began in); the degrees the mouse turned the node's angle by, for the site to add to the frame's turn
/// (exactly 0 with nothing done).
#[must_use]
pub fn lock_on(node: u64, mode: u32, axis: usize) -> f32 {
    look().lock_on(&mut Live, node, mode, axis)
}

fn look() -> std::sync::MutexGuard<'static, MouseLook> {
    lock(&LOOK)
}

mod nodes;

#[cfg(test)]
mod tests;
