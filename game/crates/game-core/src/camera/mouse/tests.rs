//! The mouse look against a stand-in host that keeps host/mouse_native.c's half (its clock, the controller's
//! handshake, the mouse's motion and the menu's rows) and a fake guest camera: the cases host/tests/input/mouse_native.c
//! checked of the C's `hos_mouse_camera`, with the same numbers.

use super::*;
use host_sys::fake;

const LIVE_NS: i64 = 150_000_000;
const AIM_WAIT_NS: i64 = 250_000_000;
const FRAME_NS: i64 = 16_666_667;
const CAM: u64 = 0x9000_0040;
const CAM2: u64 = 0x9001_0040;
const OTHER: u64 = 0x9002_0000;

/// host/mouse_native.c's half, and the recording's, as the test sets them.
struct Fake {
    clock_ns: i64,
    last_hook_ns: i64,
    last_state: i64,
    game_free: bool,
    stick_held: bool,
    move_x: i32,
    move_y: i32,
    captured: bool,
    native: bool,
    invert_x: bool,
    invert_y: bool,
    sensitivity: f64,
    /// A map loads; an event plays.
    loading: bool,
    event: bool,
    /// The map's name's hash (`Sequence_CurrentBanc`), `None` not read.
    map: Option<u32>,
    /// A recording: -1 none, 0 recorded, 1 played (`play` its update).
    movie: i32,
    play: Cam,
    ended: Vec<Cam>,
    /// The item wheel is open (L): the other nodes leave the mouse to the stick.
    wheel_held: bool,
    /// ZR is held, and when it went down (the controller's read).
    zr_held: bool,
    zr_down_ns: i64,
    /// The aiming node, or another node, last took the mouse then (`hos_mouse_cam_aim_ran`, `turn_ran`).
    aim_hook_ns: i64,
    turn_hook_ns: i64,
    /// A camera took the mouse then; the motion waits for an aiming camera (`hos_mouse_native`'s own).
    live_ns: i64,
    waited: bool,
    /// The menu's Mouse aim sensitivity, in percent; Disable camera centering.
    aim_percent: i32,
    centering_disabled: bool,
}

impl Fake {
    fn new() -> Self {
        Self {
            clock_ns: 1_000_000_000,
            last_hook_ns: 0,
            last_state: -1,
            game_free: true,
            stick_held: false,
            move_x: 0,
            move_y: 0,
            captured: true,
            native: true,
            invert_x: false,
            invert_y: false,
            sensitivity: 1.0,
            loading: false,
            event: false,
            map: Some(1),
            movie: -1,
            play: Cam::default(),
            ended: Vec::new(),
            wheel_held: false,
            zr_held: false,
            zr_down_ns: 0,
            aim_hook_ns: 0,
            turn_hook_ns: 0,
            live_ns: 0,
            waited: false,
            aim_percent: 100,
            centering_disabled: false,
        }
    }

    fn free_look(&self) -> bool {
        self.clock_ns - self.last_hook_ns < LIVE_NS
            && (self.last_state == 3 || self.last_state == 4)
            && self.game_free
            && !(self.zr_held && self.movie >= 0)
    }

    fn aim_live(&self) -> bool {
        self.game_free && !self.wheel_held && self.clock_ns - self.aim_hook_ns < LIVE_NS
    }

    fn turn_live(&self) -> bool {
        self.game_free && !self.wheel_held && self.clock_ns - self.turn_hook_ns < LIVE_NS
    }

    /// `hos_mouse_native_held`: ZR (the aim) and L (the item wheel) as the controller's read finds them.
    fn held_buttons(&mut self, zr: bool, wheel: bool) {
        if zr && !self.zr_held {
            self.zr_down_ns = self.clock_ns;
        }
        self.zr_held = zr;
        self.wheel_held = wheel;
    }

    /// `hos_mouse_native`: what the controller's read does with the mouse (-1 the stick's, 1 a camera's, 0 none).
    fn controller(&mut self) -> i32 {
        if self.aim_live() || self.turn_live() || self.free_look() {
            self.waited = false;
            self.live_ns = self.clock_ns;
        } else if self.zr_held
            && self.game_free
            && !self.wheel_held
            && self.native
            && self.movie < 0
            && self.clock_ns - self.zr_down_ns.max(self.live_ns) < AIM_WAIT_NS
        {
            self.waited = true;
        } else {
            if self.waited {
                self.waited = false;
                if self.game_free && !self.wheel_held {
                    self.move_x = 0;
                    self.move_y = 0;
                }
            }
            return -1;
        }
        i32::from(self.captured)
    }
}

impl Host for Fake {
    fn movie_active(&mut self) -> bool {
        self.movie >= 0
    }
    fn cam_begin(&mut self, c: &mut Cam, _cam: u64) -> i32 {
        if self.movie == 1 {
            *c = self.play;
        }
        self.movie
    }
    fn cam_end(&mut self, c: &Cam) {
        self.ended.push(*c);
    }
    fn on(&mut self) -> bool {
        self.native
    }
    fn away(&mut self) {
        self.last_hook_ns = 0;
    }
    fn ran(&mut self, state: u32) -> bool {
        let stale = self.clock_ns - self.last_hook_ns >= LIVE_NS;
        self.last_hook_ns = self.clock_ns;
        self.last_state = i64::from(state);
        stale
    }
    fn free(&mut self) -> bool {
        self.free_look()
    }
    fn held(&mut self) -> bool {
        self.stick_held
    }
    fn take(&mut self) -> Option<(i32, i32)> {
        let m = (self.move_x, self.move_y);
        self.move_x = 0;
        self.move_y = 0;
        self.captured.then_some(m)
    }
    fn sensitivity(&mut self) -> f64 {
        self.sensitivity
    }
    fn inverted(&mut self, vertical: bool) -> bool {
        if vertical { self.invert_y } else { self.invert_x }
    }
    fn loading(&mut self) -> bool {
        self.loading
    }
    fn event(&mut self) -> bool {
        self.event
    }
    fn map(&mut self) -> Option<u32> {
        self.map
    }
    fn log(&mut self, _line: &str) {}
    fn now(&mut self) -> i64 {
        self.clock_ns
    }
    fn nodes_free(&mut self) -> bool {
        self.game_free && !self.wheel_held
    }
    fn aim_ran(&mut self) {
        self.aim_hook_ns = self.clock_ns;
    }
    fn turn_ran(&mut self) {
        self.turn_hook_ns = self.clock_ns;
    }
    fn aim_scale(&mut self) -> f64 {
        if (25..=400).contains(&self.aim_percent) { f64::from(self.aim_percent) / 100.0 } else { 1.0 }
    }
    fn centering_disabled(&mut self) -> bool {
        self.centering_disabled
    }
    fn debug(&mut self) -> bool {
        false
    }
}

fn getf(a: u64) -> f32 {
    let b = fake::read(a, 4);
    f32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
fn putf(a: u64, v: f32) {
    fake::write(a, &v.to_le_bytes());
}
fn pitch() -> f32 {
    getf(CAM + 0x18c)
}
fn yaw() -> f32 {
    getf(CAM + 0x1a4)
}
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}
fn state(cam: u64, v: u32) {
    fake::write_u32(cam + 0x204, v);
}
fn camera(cam: u64) {
    putf(cam + 0x178, -85.0);
    putf(cam + 0x17c, 89.0);
    state(cam, 3);
}

struct T {
    look: MouseLook,
    h: Fake,
}

impl T {
    fn new() -> Self {
        fake::reset();
        for c in [CAM, CAM2, OTHER] {
            fake::map(c & !0xfff, 0x1000);
        }
        camera(CAM);
        Self { look: MouseLook::new(), h: Fake::new() }
    }
    fn frame(&mut self, dx: i32, dy: i32) {
        self.h.move_x += dx;
        self.h.move_y += dy;
        self.h.clock_ns += FRAME_NS;
        self.look.update(&mut self.h, CAM);
    }
    /// The camera's angles become the mouse's start (a stick turn of the game's own).
    fn seed(&mut self) {
        self.h.stick_held = true;
        self.frame(0, 0);
        self.h.stick_held = false;
    }
    fn seed_at(&mut self, p: f32, y: f32) {
        putf(CAM + 0x18c, p);
        putf(CAM + 0x1a4, y);
        self.seed();
    }
}

#[test]
fn turns_the_player_camera_and_holds_it() {
    let mut t = T::new();
    putf(CAM + 0x18c, 10.0);
    putf(CAM + 0x1a4, 30.0);
    state(CAM, 4);
    assert_eq!(t.h.controller(), -1, "no camera has run yet: the stick takes it");
    t.frame(10, 4);
    assert!(near(yaw(), 29.0) && near(pitch(), 10.4), "right: yaw falls; down: pitch rises");
    assert_eq!(t.h.controller(), 1, "the camera's now");
    // (the game's follow camera inside a frame: the mouse's angles are put back)
    putf(CAM + 0x1a4, 12.0);
    putf(CAM + 0x18c, 4.0);
    t.frame(0, 0);
    assert!(near(yaw(), 29.0) && near(pitch(), 10.4), "no drift back toward Link");
    putf(CAM + 0x1a4, -40.0);
    putf(CAM + 0x18c, 40.0);
    t.frame(4, 0);
    assert!(near(yaw(), 28.6) && near(pitch(), 10.4), "a move adds to the mouse's angles, not the game's");
    t.frame(0, 100_000);
    assert!(near(pitch(), 89.0), "kept within the limits");
    t.seed_at(0.0, 0.0);
    t.frame(0, -100_000);
    assert!(near(pitch(), -85.0));
    t.seed_at(0.0, -179.5);
    t.frame(10, 0);
    assert!(near(yaw(), 179.5), "wrapped");
}

#[test]
fn the_inversions_turn_each_direction_around() {
    let mut t = T::new();
    state(CAM, 4);
    t.seed_at(0.0, 0.0);
    t.h.invert_y = true;
    t.frame(0, 10);
    assert!(near(pitch(), -1.0), "Invert mouse vertical: down tilts up");
    t.h.invert_y = false;
    t.seed_at(0.0, 0.0);
    t.h.invert_x = true;
    t.frame(10, 4);
    assert!(near(yaw(), 1.0) && near(pitch(), 0.4), "Invert mouse horizontal: right turns left");
    t.h.invert_y = true;
    t.frame(10, 4);
    assert!(near(yaw(), 2.0) && near(pitch(), 0.0), "both rows");
    t.h.invert_x = false;
    t.h.invert_y = false;
    t.frame(10, 4);
    assert!(near(yaw(), 1.0) && near(pitch(), 0.4), "off again");
    t.h.sensitivity = 2.5;
    t.frame(4, 0);
    assert!(near(yaw(), 0.0), "the sensitivity scales the 0.1 degrees a count");
}

#[test]
fn the_games_stick_and_another_camera_are_new_starts() {
    let mut t = T::new();
    state(CAM, 4);
    putf(CAM + 0x1a4, 70.0);
    putf(CAM + 0x18c, 30.0);
    t.seed();
    assert!(near(yaw(), 70.0) && near(pitch(), 30.0));
    t.frame(-10, 0);
    assert!(near(yaw(), 71.0), "the stick's angles are the mouse's start, and it still turns");
    camera(CAM2);
    putf(CAM2 + 0x18c, -20.0);
    putf(CAM2 + 0x1a4, 100.0);
    for _ in 0..2 {
        t.h.clock_ns += FRAME_NS;
        t.look.update(&mut t.h, CAM2);
        assert!(near(getf(CAM2 + 0x18c), -20.0) && near(getf(CAM2 + 0x1a4), 100.0), "its own angles, not the last's");
    }
    putf(OTHER + 0x18c, f32::NAN);
    t.h.move_x = 50;
    t.look.update(&mut t.h, OTHER);
    assert!(t.h.move_x == 50 && getf(OTHER + 0x18c).is_nan(), "not a camera: nothing taken or written");
}

/// The update takes the start before the game's stick turns the camera, so the update the stick is let go at starts from
/// the angles the stick's last turn left, not from the target a turn behind (the view snapped back for a frame).
#[test]
fn letting_go_of_the_stick_does_not_snap_the_view_back() {
    let mut t = T::new();
    state(CAM, 4);
    putf(CAM + 0x1a4, 70.0);
    putf(CAM + 0x18c, 30.0);
    for turn in 1..=3 {
        t.h.stick_held = true;
        t.frame(0, 0);
        putf(CAM + 0x1a4, 70.0 - 2.0 * turn as f32); // (the game's stick turns the camera after the look)
    }
    t.h.stick_held = false;
    t.frame(0, 0);
    assert!(near(yaw(), 64.0), "the stick's last turn stays: {}", yaw());
    t.frame(0, 0);
    assert!(near(yaw(), 64.0), "and holds after: {}", yaw());
}

#[test]
fn off_or_not_free_leaves_the_camera_to_the_game() {
    let mut t = T::new();
    t.h.move_x = 0;
    t.h.native = false;
    putf(CAM + 0x1a4, 0.0);
    t.frame(10, 0);
    assert!(near(yaw(), 0.0), "the menu's Mouse camera off: nothing");
    t.h.native = true;
    t.h.move_x = 0;
    t.seed_at(10.0, 30.0);
    state(CAM, 1);
    putf(CAM + 0x1a4, 0.0);
    t.h.move_x = 10;
    t.look.update(&mut t.h, CAM);
    assert!(t.h.move_x == 10 && near(yaw(), 0.0), "another state: the right stick's");
    assert_eq!(t.h.controller(), -1);
    t.h.move_x = 0;
    state(CAM, 3);
    t.h.game_free = false;
    putf(CAM + 0x1a4, 5.0);
    t.h.move_x = 10;
    t.look.update(&mut t.h, CAM);
    assert!(t.h.move_x == 10 && near(yaw(), 5.0), "a button the game takes the stick for");
    assert_eq!(t.h.controller(), -1);
    t.h.game_free = true;
    t.h.move_x = 0;
    t.h.captured = false;
    t.look.update(&mut t.h, CAM);
    assert_eq!(t.h.controller(), 0, "not captured: nothing");
    t.h.captured = true;
    t.h.clock_ns += 200_000_000;
    assert_eq!(t.h.controller(), -1, "no camera for 200 ms: the stick again");
}

#[test]
fn first_person_aim_gives_the_stick_back_at_once() {
    let mut t = T::new();
    for resumed in 3..=4 {
        state(CAM, 4);
        t.frame(0, 0);
        state(CAM, 0);
        putf(CAM + 0x1a4, 0.0);
        putf(CAM + 0x18c, 20.0);
        t.frame(10, 5);
        assert!(near(yaw(), 0.0) && near(pitch(), 20.0) && t.h.move_x == 10 && t.h.move_y == 5);
        assert_eq!(t.h.controller(), -1, "at once, not 150 ms later");
        t.h.move_x = 0;
        t.h.move_y = 0;
        state(CAM, resumed);
        t.frame(10, 5);
        assert!(near(yaw(), -1.0) && near(pitch(), 20.5), "the game's angles now are the start");
        assert_eq!(t.h.controller(), 1);
    }
}

/// Longshot #1728: the view turned away from Link's facing as he walks through a loading zone (the mouse's angles,
/// held), and the new map's camera put behind him, as its update does while the map loads, while the arrival's event
/// plays and over its first frames. The camera keeps running in state 3 through it, so nothing else starts the mouse
/// again from the game's angles: the held ones were put back over the new map's, a swing by how far the view stood
/// from Link as he left.
#[test]
fn a_new_maps_camera_is_the_games_not_the_last_maps_mouse() {
    let mut t = T::new();
    state(CAM, 3);
    t.seed_at(0.0, 0.0);
    t.frame(-900, 0);
    assert!(near(yaw(), 90.0), "the mouse turned the view 90 degrees from behind Link");
    // (the load, then the arrival's event: the game puts the new map's camera behind Link at -30 every update)
    for (loading, event, frames) in [(true, false, 20), (false, true, 15), (false, false, 10)] {
        t.h.loading = loading;
        t.h.event = event;
        for _ in 0..frames {
            putf(CAM + 0x1a4, -30.0);
            t.frame(0, 0);
            assert!(near(yaw(), -30.0), "the new map's camera where the game put it, not the mouse's 90: {}", yaw());
        }
    }
    // (the mouse still turns it meanwhile, from the game's angles)
    putf(CAM + 0x1a4, -30.0);
    t.frame(100, 0);
    assert!(near(yaw(), -40.0), "a move from the game's angles: {}", yaw());
    // (once settled, the mouse holds its angles again: the game's follow does not drift the view)
    for _ in 0..40 {
        t.frame(0, 0);
    }
    putf(CAM + 0x1a4, -40.0);
    t.frame(0, 0);
    let held = yaw();
    putf(CAM + 0x1a4, 12.0);
    t.frame(0, 0);
    assert!(near(yaw(), held), "held again after the arrival: {} {}", yaw(), held);
    // (an event without a load, as Navi's words while Link walks, leaves the mouse's angles held)
    t.h.event = true;
    putf(CAM + 0x1a4, 12.0);
    t.frame(0, 0);
    assert!(near(yaw(), held), "an event alone: still held: {}", yaw());
}

/// Longshot #1728 on a fast PC: the load is over between two of the camera's updates, the camera ran within 150 ms
/// and in state 3 throughout, and no arrival event plays. Only the map's name changed; the new map keeps the camera's
/// yaw in its own frame, so the old map's yaw held is another direction there.
#[test]
fn a_load_seen_only_by_the_map_changing_is_a_new_start() {
    let mut t = T::new();
    state(CAM, 3);
    t.seed_at(0.0, 0.0);
    t.frame(-900, 0);
    assert!(near(yaw(), 90.0));
    t.h.map = Some(2);
    for _ in 0..10 {
        putf(CAM + 0x1a4, -180.0);
        t.frame(0, 0);
        assert!(near(yaw(), -180.0), "the new map's yaw, not the old map's 90: {}", yaw());
    }
}

#[test]
fn a_recording_takes_the_decisions_down_and_a_replay_gives_them_back() {
    let mut t = T::new();
    state(CAM, 4);
    t.h.movie = 0;
    t.seed_at(0.0, 0.0);
    t.frame(10, 4);
    let last = *t.h.ended.last().expect("recorded");
    assert_eq!((last.native, last.free, last.held, last.moved), (1, 1, 0, 1));
    assert_eq!((last.dyaw, last.dpitch), turn(10, 4, 1.0, false, false));
    // (a replay: the recording's turn, whatever the mouse, the row and the window do now)
    t.h.movie = 1;
    t.h.native = false;
    t.h.game_free = false;
    t.h.play = Cam { native: 1, free: 1, held: 0, moved: 1, dyaw: 2.0, dpitch: -1.0, ..Cam::default() };
    t.frame(500, 500);
    assert!(near(yaw(), -3.0) && near(pitch(), -0.6), "the recording's turn: {} {}", yaw(), pitch());
    t.h.play.native = 0;
    putf(CAM + 0x1a4, 7.0);
    t.frame(0, 0);
    assert!(near(yaw(), 7.0), "recorded off: the camera left alone");
    assert_eq!(t.h.ended.len(), 4, "every update recorded");
}

#[test]
fn a_replays_put_back_view_is_the_mouses_new_start() {
    let mut t = T::new();
    state(CAM, 4);
    t.h.movie = 1;
    t.h.play = Cam { native: 1, free: 1, ..Cam::default() };
    t.seed_at(0.0, 10.0);
    // (the replay's own angles drifted from the recording's: HOS_INPUT_SYNC writes the recording's into the block)
    putf(CAM + 0x1a4, 16.0);
    putf(CAM + 0x18c, 2.0);
    t.frame(0, 0);
    assert!(near(yaw(), 10.0) && near(pitch(), 0.0), "not put: the angles held are put back over the block's");
    putf(CAM + 0x1a4, 16.0);
    putf(CAM + 0x18c, 2.0);
    t.h.play.put = 1;
    t.frame(0, 0);
    assert!(near(yaw(), 16.0) && near(pitch(), 2.0), "put: the recording's view is kept: {} {}", yaw(), pitch());
    // (and the recording's turns go on from it)
    t.h.play = Cam { native: 1, free: 1, moved: 1, dyaw: 1.0, dpitch: 0.5, ..Cam::default() };
    putf(CAM + 0x1a4, -50.0);
    t.frame(0, 0);
    assert!(near(yaw(), 15.0) && near(pitch(), 2.5), "the turn from the put view: {} {}", yaw(), pitch());
}

#[test]
fn the_maths_match_the_c() {
    // (float)((-dx) * (0.1 * sens)), f64 product then one rounding to f32)
    assert_eq!(turn(10, 4, 1.0, false, false), ((10.0 * 0.1f64) as f32, (4.0 * 0.1f64) as f32));
    assert_eq!(turn(3, -7, 1.7, true, true), ((-3.0 * (0.1 * 1.7f64)) as f32, (7.0 * (0.1 * 1.7f64)) as f32));
    assert_eq!(turn(i32::MIN, 0, 1.0, true, false).0, (f64::from(i32::MIN) * 0.1) as f32);
    // remainderf(x, 360): the nearest multiple, ties to even
    for (x, r) in [
        (0.0f32, 0.0f32),
        (179.5, 179.5),
        (-189.5, 170.5),
        (189.5, -170.5),
        (180.0, 180.0),
        (-180.0, -180.0),
        (540.0, -180.0),
        (-540.0, 180.0),
        (900.0, 180.0),
        (720.0, 0.0),
        (1.0e9, -80.0),
    ] {
        assert_eq!(remainder360(x), r, "remainderf({x}, 360)");
    }
    assert_eq!(remainder360(-0.0).to_bits(), (-0.0f32).to_bits());
    assert!(remainder360(f32::INFINITY).is_nan() && remainder360(f32::NAN).is_nan());
    assert!(remainder360(f32::MAX).abs() <= 180.0);
    // the pitch within the limits; a NaN limit keeps none; a NaN pitch stays NaN
    assert_eq!(apply(0.0, 80.0, 0.0, 20.0, -85.0, 89.0), (0.0, 89.0));
    assert_eq!(apply(0.0, -80.0, 0.0, -20.0, -85.0, 89.0), (0.0, -85.0));
    assert_eq!(apply(10.0, 0.0, 30.0, 0.0, -85.0, 89.0), (-20.0, 0.0));
    assert_eq!(apply(0.0, 100.0, 0.0, 0.0, f32::NAN, f32::NAN).1, 100.0);
    assert!(apply(0.0, f32::NAN, 0.0, 0.0, -85.0, 89.0).1.is_nan());
}

#[test]
fn mod_nudge_and_look_telemetry_work_with_native_mouse_on_and_off() {
    let mut t = T::new();
    fake_reset_extensions();
    t.h.clock_ns = 2_000_000_000;
    host_sys::fake::set_now(t.h.clock_ns);

    // 1. Native mouse ON: nudge adds counter-clockwise yaw (+12) and pitch (-3 clamped), preserving MouseLook target.
    t.seed_at(5.0, 10.0);
    queue_nudge(12.0, -3.0);
    t.frame(0, 0);
    assert!(near(yaw(), 22.0), "10 + 12 = 22, got {}", yaw());
    assert!(near(pitch(), 2.0), "5 - 3 = 2, got {}", pitch());
    assert!(sample_look_delta().free_camera);

    // 2. Native mouse ON with mouse motion updates telemetry and clears dx/dy after sample.
    t.frame(40, -10);
    let d = sample_look_delta();
    assert_eq!((d.mouse_dx, d.mouse_dy), (40, -10));
    assert_eq!(sample_look_delta().mouse_dx, 0);

    // 3. Native mouse OFF (controller mode): nudge still applies in state 3 when free.
    t.h.native = false;
    putf(CAM + 0x1a4, 15.0);
    putf(CAM + 0x18c, 0.0);
    queue_nudge(-5.0, 2.0);
    t.frame(0, 0);
    assert!(near(yaw(), 10.0), "15 - 5 = 10, got {}", yaw());
    assert!(near(pitch(), 2.0), "0 + 2 = 2, got {}", pitch());
    assert!(sample_look_delta().free_camera);

    // 4. Nudge is ignored while not in free state (e.g. Z-targeting / aim state 0).
    state(CAM, 0);
    queue_nudge(10.0, 10.0);
    t.frame(0, 0);
    assert!(near(yaw(), 10.0), "non-free state ignored nudge");
    assert!(!sample_look_delta().free_camera);
}

#[test]
fn mod_suppress_lock_on_look_blocks_rotation_and_keeps_mouse_telemetry() {
    let mut t = T::new();
    fake_reset_extensions();
    t.h.clock_ns = 3_000_000_000;
    host_sys::fake::set_now(t.h.clock_ns);

    let node: u64 = 0x9004_0000;
    fake::map(node, 0x300);
    fake::write_u64(node, layout::nodes::LOCK_ON_VTABLE);
    fake::write(node + layout::nodes::LOCK_ON_MODE.offset(), &layout::nodes::LOCK_ON_PLAYERS.to_le_bytes());
    putf(node + layout::nodes::LOCK_ON_YAW.offset(), 0.0);
    putf(node + layout::nodes::LOCK_ON_PITCH.offset(), 5.0);

    // Without suppression: mouse rotates the lock-on node.
    t.look.lock_on_seen(&mut t.h, node);
    t.h.move_x = 30;
    t.h.move_y = 0;
    let turned = t.look.lock_on(&mut t.h, node, layout::nodes::LOCK_ON_PLAYERS, 0);
    assert!(turned.abs() > 0.1, "expected lock_on turn when unsuppressed");
    let after_free = f32::from_le_bytes(fake::read(node + layout::nodes::LOCK_ON_YAW.offset(), 4).try_into().unwrap());
    assert!(after_free.abs() > 0.1);

    // With suppression: lock-on node stays frozen while mouse_dx is captured for target switching!
    crate::camera::set_mod_suppress_lock_on_look(&game_sites::MainThread::for_tests(), true);
    let _ = sample_look_delta();
    t.h.clock_ns += FRAME_NS;
    t.h.move_x = -65;
    t.h.move_y = 0;
    t.look.lock_on_seen(&mut t.h, node);
    let blocked = t.look.lock_on(&mut t.h, node, layout::nodes::LOCK_ON_PLAYERS, 0);
    assert_eq!(blocked, 0.0);
    let after_suppressed =
        f32::from_le_bytes(fake::read(node + layout::nodes::LOCK_ON_YAW.offset(), 4).try_into().unwrap());
    assert_eq!(after_suppressed, after_free, "lock-on yaw must stay frozen while suppressed");
    let delta = sample_look_delta();
    assert_eq!(delta.mouse_dx, -65, "mouse flick telemetry must still be recorded");
    crate::camera::set_mod_suppress_lock_on_look(&game_sites::MainThread::for_tests(), false);
    fake_reset_extensions();
}

mod nodes;
