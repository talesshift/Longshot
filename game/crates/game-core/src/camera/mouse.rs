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
//! frame: the camera's easing, follow and collision still run inside a frame, but never add up over frames.
//!
//! That is only while the mouse was the last to turn the camera. Once the game's own right stick has (the camera's keys,
//! a pad), the camera is the game's again, its follow too, until the mouse moves: someone on a controller has the
//! camera Mouse camera Off has, whatever the row says. The mouse then starts from the camera's angles at that update.
//!
//! The camera is the mouse's only while the game gives it free control: its state is 3 or 4, it ran within the last
//! 150 ms, and the game holds none of the buttons that take the right stick (L, R). Otherwise the motion is the right
//! stick's, as before, or another node's: the aim, the cameras the stick turns, the aim while locked on and Z-targeting
//! take the mouse's motion themselves ([`nodes`]), and this camera yields to them while they run. With Disable camera
//! centering it starts from where the aim looked when an aim ends, with the mouse or a controller and whatever Mouse
//! camera says. The host keeps that handshake with the controller's reads, the switches and menu rows,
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
use std::sync::atomic::{AtomicBool, Ordering};

use host_sys::movie::Cam;

use super::arrival::{Arrival, Live, Signs};
use crate::layout::camera as layout;
use crate::locations::Location;
use crate::lock;

/// Degrees a mouse count turns the camera by at sensitivity 1.
const DEG_PER_COUNT: f64 = 0.1;
/// The camera states logged as leaving the mouse to the stick, at most.
const STATES_SAID: usize = 8;
/// The cameras logged as turning with the mouse, at most.
const CAMERAS_SAID: u32 = 8;

/// What the mouse look asks of the host (and of a recording); [`Live`] in the game, a stand-in in the tests.
pub(crate) trait Host: Signs {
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
    /// Whether the follow camera keeps an aim's view: the Controls row Disable camera centering is on (the
    /// camera-centering system mod's setting), or a mod asks that the camera does not turn by itself ([`super::turn`]).
    fn centering_disabled(&mut self) -> bool;
    /// `HOS_MOUSE_DEBUG`: the log says the lock-on nodes, the aims' starts and the follow camera after each aim.
    fn debug(&mut self) -> bool;
}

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
        CENTERING_DISABLED.load(Ordering::Relaxed) || super::turn::still()
    }
    fn debug(&mut self) -> bool {
        host_sys::mouse::camera::debug()
    }
}

/// Whether the Controls row Disable camera centering is on: the camera-centering system mod sets it from its setting
/// while it runs (off otherwise, the game as shipped). With it, the follow camera keeps the aim's view when an aim ends,
/// whatever Mouse camera says.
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
    /// Whether the mouse turned the camera last, not the game's own stick: only then is the target put back.
    mouse_last: bool,
    /// Whether the game's own stick turned the camera at the last update: what a recording from before the last mover
    /// counted (`MovieCam.last` 0) starts the mouse again by.
    was_held: bool,
    /// Whether the last update was recorded or played: a recording starts as a replay of it does, with no last mover.
    was_recorded: bool,
    /// A map's load and arrival: the game's angles are the mouse's start until it has settled.
    arrival: Arrival,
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
            mouse_last: false,
            was_held: false,
            was_recorded: false,
            arrival: Arrival::new(),
            applied: 0,
            cameras_seen: 0,
            said: [0; STATES_SAID],
            nsaid: 0,
            nodes: nodes::Nodes::new(),
        }
    }

    /// One update of the player camera at `cam`, before it reads its input.
    pub(crate) fn update(&mut self, h: &mut impl Host, cam: u64) {
        if cam == 0 {
            return;
        }
        // (no recording written or played: the mouse camera's row first, and nothing of the guest's read while it is
        // off. With one, every update goes through it, the native camera on or not)
        let (nudge_yaw, nudge_pitch) = super::nudge::take_nudge();
        let recorded = h.movie_active();
        let native = if recorded { None } else { Some(h.on()) };
        if native == Some(false) {
            self.leaves_native();
        }
        self.nodes.follow_ran();
        if !recorded {
            self.was_recorded = false;
        }
        if (native == Some(false) && !h.centering_disabled()) || !looks_like_camera(cam) {
            if !recorded
                && looks_like_camera(cam)
                && let Some(state) = layout::PLAYER_CAMERA_STATE.read(cam)
            {
                let now = h.now();
                let free = h.free();
                let held = h.held();
                let is_free = layout::PLAYER_CAMERA_FREE.contains(&state)
                    && free
                    && !h.event()
                    && !self.nodes.aim_recent(now)
                    && !self.nodes.other_recent(now);
                super::nudge::set_telemetry_camera_state(is_free, held);
                if held {
                    super::nudge::record_manual_activity(now);
                }
                if is_free
                    && (nudge_yaw != 0.0 || nudge_pitch != 0.0)
                    && let (Some(yaw), Some(pitch)) =
                        (layout::PLAYER_CAMERA_YAW.read(cam), layout::PLAYER_CAMERA_PITCH.read(cam))
                {
                    let lo = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS).unwrap_or(f32::NAN);
                    let hi = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS + 4).unwrap_or(f32::NAN);
                    let (ny, np) = super::nudge::apply_nudge_angles(yaw, pitch, nudge_yaw, nudge_pitch, lo, hi);
                    if ny.is_finite() && np.is_finite() {
                        let _ = layout::PLAYER_CAMERA_YAW.write(cam, ny);
                        let _ = layout::PLAYER_CAMERA_PITCH.write(cam, np);
                    }
                }
            } else {
                super::nudge::set_telemetry_camera_state(false, false);
            }
            return;
        }
        // (the angles the game left in the camera: the aim's end below, and the trace)
        let pitch_in = layout::PLAYER_CAMERA_PITCH.read(cam).unwrap_or(f32::NAN);
        let yaw_in = layout::PLAYER_CAMERA_YAW.read(cam).unwrap_or(f32::NAN);
        let mut mc = Cam::default();
        let movie = if recorded { h.cam_begin(&mut mc, cam) } else { -1 };
        let native = native.unwrap_or_else(|| if movie == 1 { mc.native != 0 } else { h.on() });
        // (the first update the recording has, not the one it was armed at: the mouse may turn the camera between the two,
        // and a replay knows nothing of that)
        if movie >= 0 && !self.was_recorded {
            self.mouse_last = false;
        }
        self.was_recorded = movie >= 0;
        if movie == 0 {
            mc.native = u8::from(native);
            mc.last = 1;
        }
        // (a recording from before the last mover counted is played as it was made: held but for the stick's turns)
        let by_last = movie != 1 || mc.last != 0;
        if !native {
            if recorded && by_last {
                self.leaves_native();
            }
            if !recorded {
                self.keep_aim_alone(h, cam, pitch_in);
            }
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
        let aim_recent = !recorded && self.nodes.aim_recent(now);
        // (the aim's end does not wait out the aim's yield: the camera is put where the aim looked from the first frame
        // it is the view again. Waiting the 50 ms let the game recentre it for about three frames first, a flick up and
        // back seen in play. The motion still waits: the aim may run again in this frame)
        let keep_aim = if recorded { None } else { self.nodes.aim_view(now).filter(|_| h.centering_disabled()) };
        let turn_recent = !recorded && self.nodes.turn_ns.is_some_and(|t| now.saturating_sub(t) < nodes::YIELD_NS);
        if !free || (aim_recent && keep_aim.is_none() && !self.nodes.aim_kept) || turn_recent {
            // (a menu, an item wheel, a lock-on: the game's camera, and the motion is the right stick's; or another
            // node's)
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
        // (the stick: the camera is the game's from here, and an aim's view just kept is the stick's to turn)
        self.turned_by(held, false);
        if held {
            self.nodes.aim_kept = false;
        }
        let stick = held || self.was_held;
        self.was_held = held;
        let holds = if by_last { self.mouse_last || (self.nodes.aim_kept && aim_recent) } else { !stick };
        // (a new camera, one the mouse did not turn last, or a new map's: its angles now are where the mouse starts from.
        // So the stick's last turn, which the game makes after this update, is never written over by an older target)
        // (a replay wrote the recording's view into the camera at this update (HOS_INPUT_SYNC, or its start): the
        // angles held here are the replay's own, which drifted; the recording's are the camera's now. Without this the
        // correction was written over by the held angles below and never reached the game)
        let put = movie == 1 && mc.put != 0;
        if !self.target_ok || self.own_camera != cam || !holds || settling || put {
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
        if let Some(e) = keep_aim {
            self.start_from_aim(h, cam, e, pitch_in, held);
        }
        self.nodes.aim_end = None;
        let (mut dyaw, mut dpitch, mut moved) = (0.0f32, 0.0f32, false);
        if movie == 1 {
            (moved, dyaw, dpitch) = (mc.moved != 0, mc.dyaw, mc.dpitch);
        } else if !aim_recent
            && let Some((dx, dy)) = h.take()
            && (dx != 0 || dy != 0)
        {
            super::nudge::record_mouse_motion(dx, dy, now);
            let (sens, invert_x, invert_y) = (h.sensitivity(), h.inverted(false), h.inverted(true));
            (dyaw, dpitch) = turn(dx, dy, sens, invert_x, invert_y);
            moved = true;
        }
        self.turned_by(held, moved);
        let is_free_now = !recorded
            && free
            && !settling
            && !h.event()
            && !aim_recent
            && !turn_recent
            && !self.nodes.other_recent(now);
        super::nudge::set_telemetry_camera_state(is_free_now, held);
        if held {
            super::nudge::record_manual_activity(now);
        }
        let mut nudged = false;
        if is_free_now && (nudge_yaw != 0.0 || nudge_pitch != 0.0) {
            let lo = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS).unwrap_or(f32::NAN);
            let hi = crate::mem::read::<f32>(cam, layout::PLAYER_CAMERA_LIMITS + 4).unwrap_or(f32::NAN);
            (self.target_yaw, self.target_pitch) =
                super::nudge::apply_nudge_angles(self.target_yaw, self.target_pitch, nudge_yaw, nudge_pitch, lo, hi);
            nudged = true;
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
        if !(holds || moved || nudged || keep_aim.is_some()) {
            self.trace(h, cam, state, pitch_in, yaw_in, "left to the game (the stick turned it last)");
            return;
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

    /// Mouse camera is not Native: the camera is the game's, and the mouse has to move again once it is.
    fn leaves_native(&mut self) {
        self.mouse_last = false;
        self.target_ok = false;
    }

    /// The stick or the mouse turned a camera at this update; the stick's is the game's own turn, and wins.
    fn turned_by(&mut self, stick: bool, mouse: bool) {
        if stick || mouse {
            self.mouse_last = !stick;
        }
    }

    /// The aim just ended and Disable camera centering is on: the game put this camera back behind Link, at its rest
    /// pitch. The target starts from where the aim looked instead (the two cameras' angles are the same ones: the aim
    /// takes its first from this camera's view, f_827bfed0), and is held through the rest of the yield, frame by frame,
    /// unless the stick turns the camera already.
    fn start_from_aim(&mut self, h: &mut impl Host, cam: u64, e: nodes::AimEnd, pitch_in: f32, held: bool) {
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
        self.nodes.aim_end = None;
        self.nodes.aim_kept = !held;
    }

    /// Disable camera centering with Mouse camera not Native: nothing here but the aim's view kept as the aim ends.
    fn keep_aim_alone(&mut self, h: &mut impl Host, cam: u64, pitch_in: f32) {
        if !layout::PLAYER_CAMERA_STATE.read(cam).is_some_and(|s| layout::PLAYER_CAMERA_FREE.contains(&s)) {
            return;
        }
        self.own_camera = cam; // (the next aim measures its pitch against this camera's)
        let (now, held) = (h.now(), h.held());
        if let Some(e) = self.nodes.aim_view(now) {
            self.start_from_aim(h, cam, e, pitch_in, held);
        } else if held || !self.nodes.aim_kept || !self.nodes.aim_recent(now) {
            self.nodes.aim_kept = false;
            return;
        }
        if self.target_yaw.is_finite() && self.target_pitch.is_finite() {
            let _ = layout::PLAYER_CAMERA_YAW.write(cam, self.target_yaw);
            let _ = layout::PLAYER_CAMERA_PITCH.write(cam, self.target_pitch);
        }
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
    /// loads and its arrival plays ([`Arrival::step`]). The camera is the same object across the load, and its yaw is kept
    /// in the map's own frame: the new map puts it behind Link, and the angles the mouse held in the map left, put back
    /// over that, point another way there. Events alone (Navi's words as Link walks) never start it, so the game's follow
    /// does not creep back in while one plays.
    fn settling(&mut self, h: &mut impl Host) -> bool {
        self.arrival.step(h)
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

/// `camera.aimed`'s call: the aiming node at `node` in its update, the view's angles worked out: `pitch` and `yaw`.
pub fn aimed(node: u64, pitch: f32, yaw: f32) {
    look().aimed(&mut Live, node, pitch, yaw);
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
