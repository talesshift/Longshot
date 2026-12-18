//! `longshot/camera` and `game.pause` (camera.c, services_input.c): the gameplay view as the game last built it, a
//! mod's override of it under the claim `camera`, the game held still by any number of mods' pauses, and the game's
//! HUD hidden while any hide is held (`longshot/ui`'s `hideGameHud`). Also the projection of a world point through
//! this frame's view, which the UI's world roots and placed sounds use.
//!
//! Everything here runs on the main thread at the acquire phase. Each override, pause and hide is a live effect in the
//! journal: a stopped mod's are taken back.

use game_sites::MainThread;

use crate::bindings::{
    CameraAngles, CameraApi, CameraAttach, CameraAutoCenterSuppressApi, CameraLens, CameraLockOnLookSuppressApi,
    CameraLook, CameraLookDelta, CameraNudge, CameraOverrideApi, CameraRig, CameraState, Feature, GameMode,
    GamePauseApi, HandleType, Vec3,
};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult, ErrorClass};
use crate::journal::LiveKey;
use crate::value::Handle;

use super::Services;
use super::slots::Slots;

/// Metres from the world's origin a view may be set: past it is no place in a map.
pub const CAMERA_FAR: f64 = 100_000.0;
/// Pauses, and hides, held at once by all mods together.
pub const HOLDS_MAX: usize = 32;
/// The nearest depth a projected point is taken at, in metres.
pub const PROJECT_NEAR: f64 = 0.05;

#[derive(Debug, Clone, Copy)]
struct View {
    eye: [f64; 3],
    target: [f64; 3],
    /// Radians; `None` while none was seen.
    fov: Option<f64>,
}

struct Override {
    eye: [f64; 3],
    target: [f64; 3],
    /// Degrees; 0: the game's.
    fov: f64,
    rig: Rig,
    key: LiveKey,
}

/// What an override's rig adds to a plain view (`CameraRig`): where its eye is, which way it looks, its limits.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rig {
    attach: CameraAttach,
    /// Metres from Link's feet: x to his right, y up, z ahead.
    offset: [f64; 3],
    look: CameraLook,
    /// Degrees.
    yaw: f64,
    pitch: f64,
    pitch_limits: [f64; 2],
    blend_start_ns: i64,
    blend_ns: i64,
    /// Metres; 0: the game's.
    near: f64,
    /// The player camera's yaw follows the view's.
    drive_facing: bool,
    /// The eye is kept out of the walls between it and its pivot ...
    collide: bool,
    /// ... within this many metres of the pivot (infinite: as far as the rig puts it), as the last ray found ...
    reach: f64,
    /// ... and the ray asked for the next (its slot and the frame it was asked in).
    ray: Option<(usize, i64)>,
    /// The actor the eye follows in Link's place (`camera.follow`): its address and serial, and whether it is gone.
    follow: Option<Followed>,
    /// Degrees about the way it looks (`roll`).
    roll: f64,
    /// The lens (`lens`): magnification, and the game picture's point drawn in the middle in clip units (x right, y
    /// up, each -1 to 1 across the picture); [`NO_LENS`] for none.
    lens: [f64; 3],
}

/// A rig's lens when it has none.
pub const NO_LENS: [f64; 3] = [1.0, 0.0, 0.0];
/// A lens's magnification at most (and a tiled picture's tiles across).
pub const LENS_ZOOM_MAX: f64 = 16.0;

/// A lens's options checked: (magnification, point x, point y) in clip units, or why not.
fn lens_of(l: &CameraLens) -> ApiResult<[f64; 3]> {
    if let Some(t) = &l.tile {
        if l.zoom.is_some() || l.x.is_some() || l.y.is_some() {
            return Err(ApiError::argument("a lens is a tile, or a zoom with x and y: not both"));
        }
        let (Some(n), Some(c), Some(r)) = (t.grid, t.col, t.row) else {
            return Err(ApiError::argument("a tile gives its grid, col and row"));
        };
        if !(1..=LENS_ZOOM_MAX as i64).contains(&n) || !(0..n).contains(&c) || !(0..n).contains(&r) {
            return Err(ApiError::argument(format!(
                "a tile's grid is 1 to {LENS_ZOOM_MAX}, its col and row 0 to grid - 1; given grid {n}, col {c}, row {r}"
            )));
        }
        #[allow(clippy::cast_precision_loss, reason = "16 at most: exact")]
        let (n, c, r) = (n as f64, c as f64, r as f64);
        // (each tile's middle, in the game picture's clip units: x from the left, y from the top)
        return Ok([n, (2.0 * c + 1.0) / n - 1.0, 1.0 - (2.0 * r + 1.0) / n]);
    }
    let zoom = l.zoom.unwrap_or(1.0);
    if !(1.0..=LENS_ZOOM_MAX).contains(&zoom) {
        return Err(ApiError::argument(format!("a lens's zoom is 1 to {LENS_ZOOM_MAX}, given {zoom}")));
    }
    let (x, y) = (l.x.unwrap_or(0.0), l.y.unwrap_or(0.0));
    // (the lens shows only what the game culled with its whole view: its window stays inside the picture)
    let reach = 0.5 * (1.0 - 1.0 / zoom) + 1e-9;
    if !(x.abs() <= reach && y.abs() <= reach) {
        return Err(ApiError::argument(format!(
            "a lens's x and y keep it inside the game's picture: at zoom {zoom}, each within {:.4} of the middle",
            reach - 1e-9
        )));
    }
    Ok([zoom, 2.0 * x, 2.0 * y])
}

fn roll_of(roll: f64) -> ApiResult<f64> {
    if (-180.0..=180.0).contains(&roll) {
        Ok(roll)
    } else {
        Err(ApiError::argument(format!("roll is -180 to 180 degrees, given {roll}")))
    }
}

/// The actor a rig follows (`camera.follow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Followed {
    address: u64,
    serial: u32,
    gone: bool,
}

/// A field-of-view factor, the least and the most (`setFovScale`).
pub const FOV_SCALE_RANGE: core::ops::RangeInclusive<f64> = 0.1..=10.0;

/// A colliding rig's eye is kept this far (metres) in front of what its ray hit ...
pub const COLLIDE_CLEARANCE: f64 = 0.2;
/// ... and at least this far from its pivot.
pub const COLLIDE_MIN: f64 = 0.1;
/// A colliding rig's ray not cast in this many frames is given up and asked again.
pub const COLLIDE_FRAMES: i64 = 4;

/// A rig's pitch at most, either way: straight up or down has no yaw.
pub const PITCH_MAX: f64 = 89.0;
/// A rig's pitch limits when it gives none.
pub const PITCH_LIMITS: [f64; 2] = [-80.0, 80.0];
/// A rig's blend in, at most (seconds).
pub const BLEND_MAX: f64 = 5.0;
/// An offset from Link, at most, each way (metres).
pub const OFFSET_MAX: f64 = 100.0;
/// An offset from Link's feet when a rig gives none: about an adult's eyes.
pub const OFFSET: [f64; 3] = [0.0, 1.5, 0.0];
/// How fast the right stick turns a rig looking by `input`, at full tilt (degrees a second): across, up and down.
pub const STICK_TURN: [f64; 2] = [120.0, 90.0];

/// An angle in degrees kept from -180 up to (not including) 180.
fn wrap180(d: f64) -> f64 {
    let d = (d + 180.0) % 360.0;
    (if d < 0.0 { d + 360.0 } else { d }) - 180.0
}

/// The yaw and pitch (degrees) of the direction from `eye` to `target`, the actors' way: yaw about +y from +z toward
/// +x, pitch up from level.
fn angles_of(eye: [f64; 3], target: [f64; 3]) -> (f64, f64) {
    let (x, y, z) = (target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]);
    (x.atan2(z).to_degrees(), y.atan2(x.hypot(z)).to_degrees())
}

/// A rig's options checked, the view it starts from being `start` (eye, target): the rig, or why not.
fn rig_of(r: &CameraRig, start: ([f64; 3], [f64; 3]), now_ns: i64) -> ApiResult<Rig> {
    let attach = r.attach.unwrap_or(CameraAttach::World);
    let look = r.look.unwrap_or(if attach == CameraAttach::Player { CameraLook::Input } else { CameraLook::Target });
    let offset = match &r.offset {
        Some(o) => offset_of(&Vec3 { x: o.x.unwrap_or(0.0), y: o.y.unwrap_or(0.0), z: o.z.unwrap_or(0.0) })?,
        None => OFFSET,
    };
    let in_range = |v: f64| (-PITCH_MAX..=PITCH_MAX).contains(&v);
    let pitch_limits = [r.pitch_min.unwrap_or(PITCH_LIMITS[0]), r.pitch_max.unwrap_or(PITCH_LIMITS[1])];
    if !(in_range(pitch_limits[0]) && in_range(pitch_limits[1]) && pitch_limits[0] <= pitch_limits[1]) {
        return Err(ApiError::argument(format!(
            "pitchMin and pitchMax are from -{PITCH_MAX} to {PITCH_MAX}, the first not above the second; given {} and {}",
            pitch_limits[0], pitch_limits[1]
        )));
    }
    let collide = r.collide.unwrap_or(false);
    if collide && attach == CameraAttach::World && look != CameraLook::Target {
        return Err(ApiError::argument(
            "collide keeps the eye out of the walls between it and Link (attach \"player\") or its target (look \"target\"): this rig has neither",
        ));
    }
    let near = r.near.unwrap_or(0.0);
    if r.near.is_some() && !game_core::camera::NEAR_RANGE.contains(&near) {
        let (lo, hi) = (game_core::camera::NEAR_RANGE.start(), game_core::camera::NEAR_RANGE.end());
        return Err(ApiError::argument(format!("near is from {lo} to {hi} metres, given {near}")));
    }
    let blend = r.blend_seconds.unwrap_or(0.0);
    if !(0.0..=BLEND_MAX).contains(&blend) {
        return Err(ApiError::argument(format!("blendSeconds is from 0 to {BLEND_MAX}, given {blend}")));
    }
    let roll = roll_of(r.roll.unwrap_or(0.0))?;
    let lens = r.lens.as_ref().map(lens_of).transpose()?.unwrap_or(NO_LENS);
    let (yaw, pitch) = angles_of(start.0, start.1);
    // (at most 5 s in ns: exact)
    let blend_ns = (blend * 1e9) as i64;
    Ok(Rig {
        attach,
        offset,
        look,
        yaw: wrap180(yaw),
        pitch: pitch.clamp(pitch_limits[0], pitch_limits[1]),
        pitch_limits,
        blend_start_ns: now_ns,
        blend_ns,
        near,
        drive_facing: r.drive_player_facing.unwrap_or(false),
        collide,
        reach: f64::INFINITY,
        ray: None,
        follow: None,
        roll,
        lens,
    })
}

fn offset_of(o: &Vec3) -> ApiResult<[f64; 3]> {
    if [o.x, o.y, o.z].iter().all(|v| v.abs() <= OFFSET_MAX) {
        Ok([o.x, o.y, o.z])
    } else {
        Err(ApiError::argument(format!("an offset from Link is at most {OFFSET_MAX} m each way")))
    }
}

impl Override {
    /// What the view hook works out from it.
    fn view(&self) -> game_core::camera::View {
        let r = &self.rig;
        game_core::camera::View {
            eye: self.eye,
            target: self.target,
            fov: if self.fov > 0.0 { self.fov.to_radians() } else { 0.0 },
            attach_player: r.attach == CameraAttach::Player,
            offset: r.offset,
            look: if r.look == CameraLook::Target {
                game_core::camera::Look::Point
            } else {
                game_core::camera::Look::Angles
            },
            yaw: r.yaw,
            pitch: r.pitch,
            blend_start_ns: r.blend_start_ns,
            blend_ns: r.blend_ns,
            near: r.near,
            drive_facing: r.drive_facing,
            collide: r.collide,
            reach: r.reach,
            follow: match r.follow {
                None => 0,
                Some(f) if f.gone => game_core::camera::FOLLOW_GONE,
                Some(f) => f.address,
            },
            roll: r.roll,
            lens: r.lens,
        }
    }

    /// The rig turned by the right stick for `dt` seconds (`look: "input"`), `stick` its x and y from -1 to 1: whether
    /// it moved.
    fn turn(&mut self, stick: [f32; 2], dt: f64) -> bool {
        if self.rig.look != CameraLook::Input || stick == [0.0, 0.0] || dt.is_nan() || dt <= 0.0 {
            return false;
        }
        let r = &mut self.rig;
        // (right turns right: the yaw falls, as the view's right is minus the actors' x)
        r.yaw = wrap180(r.yaw - f64::from(stick[0]) * STICK_TURN[0] * dt);
        r.pitch = (r.pitch + f64::from(stick[1]) * STICK_TURN[1] * dt).clamp(r.pitch_limits[0], r.pitch_limits[1]);
        true
    }
}

/// A prompt a mod holds on the action ring.
struct HeldPrompt {
    key: LiveKey,
    button: String,
    command: String,
    seq: u64,
}

/// HUD elements supported by the scripting API.
pub use game_core::hud::{Element as HudElement, dpad::Direction as DpadHudDirection};

/// The centre of a suppressed native shortcut in the mod UI's virtual screen coordinates.
pub fn dpad_icon_anchor(direction: DpadHudDirection) -> Option<[f32; 2]> {
    let ([w, h], scale) = super::ui::screen_now()?;
    let point = game_core::hud::dpad::anchor(direction)?;
    let aspect = (!super::menu_input::offscreen()).then(game_core::camera::lens::picture);
    Some(dpad_screen_point(point, w as f32, h as f32, aspect, scale))
}

// Match the renderer's picture_rect in vk_ui.cpp, including which side gets the odd pixel.
// The native HUD occupies the picture, but mod HUD coordinates span the entire target.
fn dpad_screen_point([x, y]: [f32; 2], w: f32, h: f32, aspect: Option<f32>, scale: f32) -> [f32; 2] {
    // vk_replay.cpp blits the source across the full offscreen shot before recording overlays.
    let Some(aspect) = aspect else { return [x * w / scale, y * h / scale] };
    let (pw, ph) = if w / h > aspect { ((h * aspect).round(), h) } else { (w, (w / aspect).round()) };
    let left = ((w - pw) * 0.5).floor();
    let top = ((h - ph) * 0.5).floor();
    [(left + x * pw) / scale, (top + y * ph) / scale]
}

struct HeldElement {
    key: LiveKey,
    element: HudElement,
    visible: bool,
    seq: u64,
}

/// The camera's state: the last whole view, the override, the pauses and hides, the frame's projection.
pub(crate) struct CameraService {
    seen: Option<View>,
    over: Slots<Override>,
    pauses: Slots<LiveKey>,
    hides: Slots<LiveKey>,
    elements: Slots<HeldElement>,
    element_seq: u64,
    hud: game_core::hud::Hud,
    /// The action ring's prompts the mods hold (`showActionPrompt`): each its live key, its button, its command and
    /// when it was asked (the newest shows).
    prompts: Slots<HeldPrompt>,
    prompt_seq: u64,
    proj: Projection,
    proj_frame: i64,
    /// When the right stick last turned a rig (the host's clock; 0 never).
    turned_ns: i64,
    /// The mods' field-of-view factors (`setFovScale`), in the order they were first set, each a live effect.
    fov_scales: Vec<(ModId, f64, LiveKey)>,
    /// Handles suppressing the native follow camera's auto-centering (`camera.suppressAutoCenter`).
    auto_center_suppress: Slots<LiveKey>,
    /// Handles suppressing mouse-look orbit during Z-targeting (`camera.suppressLockOnLook`).
    lock_on_look_suppress: Slots<LiveKey>,
    /// Cached look delta snapshot for the current frame (`camera.lookDelta`).
    look_delta: Option<(i64, CameraLookDelta)>,
}

impl Default for CameraService {
    fn default() -> Self {
        Self {
            seen: None,
            over: Slots::new(HandleType::CameraOverride, 1),
            pauses: Slots::new(HandleType::GamePause, HOLDS_MAX),
            // (a hide's handle is the UI's function, not a script's handle: the type only keeps the slots apart)
            elements: Slots::new(HandleType::GamePause, HOLDS_MAX),
            element_seq: 0,
            hud: game_core::hud::Hud::default(),
            hides: Slots::new(HandleType::GamePause, HOLDS_MAX),
            prompts: Slots::new(HandleType::GamePause, HOLDS_MAX),
            prompt_seq: 0,
            proj: Projection::default(),
            proj_frame: -1,
            turned_ns: 0,
            fov_scales: Vec::new(),
            auto_center_suppress: Slots::new(HandleType::CameraAutoCenterSuppress, HOLDS_MAX),
            lock_on_look_suppress: Slots::new(HandleType::CameraLockOnLookSuppress, HOLDS_MAX),
            look_delta: None,
        }
    }
}

/// This frame's view as a projection: rows right, up and back, and the lens.
#[derive(Debug, Clone, Copy, Default)]
struct Projection {
    have: bool,
    rows: [[f64; 4]; 3],
    tan_half: f64,
    aspect: f64,
    /// An override's lens ([`NO_LENS`]: none).
    lens: [f64; 3],
}

/// Half the height, one metre away, that a picture of ratio `picture` shows when the 16:9 frame's vertical angle is
/// `fov` (radians): what the game's lens draws (`game_core::camera::lens::framed`).
fn half_height(fov: f64, picture: f32) -> f64 {
    (fov * 0.5).tan() * f64::from(game_core::camera::lens::taller(picture))
}

/// A world point through this frame's view.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Projected {
    /// Where on the picture, 0 to 1 left to right.
    pub fx: f64,
    /// 0 to 1 top to bottom.
    pub fy: f64,
    /// In the 1920x1080 virtual space of a picture of this ratio.
    pub x: f64,
    /// Likewise.
    pub y: f64,
    /// Along the view, in metres.
    pub depth: f64,
    /// From the eye, in metres.
    pub distance: f64,
    /// Pixels of the virtual space a metre spans at that depth.
    pub px_per_metre: f64,
    /// In front of the eye.
    pub in_front: bool,
    /// On the picture.
    pub on_screen: bool,
}

/// How far from its pivot a colliding rig's eye may be, by its ray's answer: in front of what it hit, else anywhere.
fn reach_of(a: &game_core::rays::Answer) -> f64 {
    if a.hit == Some(true) && a.distance.is_finite() {
        (f64::from(a.distance) - COLLIDE_CLEARANCE).max(COLLIDE_MIN)
    } else {
        f64::INFINITY
    }
}

/// The point `by` metres past `to` on the line from `from`.
fn beyond(from: [f64; 3], to: [f64; 3], by: f64) -> [f64; 3] {
    let d = (0..3).map(|i| (to[i] - from[i]).powi(2)).sum::<f64>().sqrt();
    if d <= 1e-9 {
        return to;
    }
    core::array::from_fn(|i| to[i] + (to[i] - from[i]) * by / d)
}

fn far_off(v: &Vec3) -> bool {
    !(v.x.abs() <= CAMERA_FAR && v.y.abs() <= CAMERA_FAR && v.z.abs() <= CAMERA_FAR)
}

fn distance(a: [f64; 3], b: &Vec3) -> f64 {
    ((b.x - a[0]).powi(2) + (b.y - a[1]).powi(2) + (b.z - a[2]).powi(2)).sqrt()
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3 { x: a[0], y: a[1], z: a[2] }
}

/// The rows of a view from `eye` to `target` with the world's up; `None` looking straight up or down.
fn rows_of(eye: [f64; 3], target: [f64; 3]) -> Option<[[f64; 4]; 3]> {
    let (x, y, z) = (eye[0] - target[0], eye[1] - target[1], eye[2] - target[2]);
    if x.hypot(z) <= 1e-6 {
        return None;
    }
    let (yaw, pitch) = (x.atan2(z), y.atan2(x.hypot(z)));
    let (sy, cy, sp, cp) = (yaw.sin(), yaw.cos(), pitch.sin(), pitch.cos());
    let axes = [[cy, 0.0, -sy], [-sp * sy, cp, -sp * cy], [cp * sy, sp, cp * cy]];
    let mut rows = [[0.0; 4]; 3];
    for r in 0..3 {
        rows[r][..3].copy_from_slice(&axes[r]);
        rows[r][3] = -(axes[r][0] * eye[0] + axes[r][1] * eye[1] + axes[r][2] * eye[2]);
    }
    Some(rows)
}

/// A view's rows turned by an override's roll (degrees), as the view site turns the matrix it writes.
fn rolled_rows(rows: [[f64; 4]; 3], roll: f64, eye: [f64; 3]) -> [[f64; 4]; 3] {
    let axes = rows.map(|r| [r[0], r[1], r[2]]);
    let turned = game_core::camera::rolled(axes, roll);
    core::array::from_fn(|i| {
        let a = turned[i];
        [a[0], a[1], a[2], -(a[0] * eye[0] + a[1] * eye[1] + a[2] * eye[2])]
    })
}

/// Rows of unit length at right angles: what a view's matrix is.
fn orthonormal(rows: &[[f64; 4]; 3]) -> bool {
    (0..3).all(|a| {
        (a..3).all(|b| {
            let d = rows[a][0] * rows[b][0] + rows[a][1] * rows[b][1] + rows[a][2] * rows[b][2];
            (d - if a == b { 1.0 } else { 0.0 }).abs() < 0.02
        })
    })
}

impl CameraService {
    /// An element's newest request given to the game: the D-pad pictures' and the lock-on cursor's (the minimap's
    /// is applied each frame, [`Services::hud_step`]).
    fn publish_element(&self, element: HudElement) {
        match element {
            HudElement::Dpad(direction) => {
                game_core::hud::dpad::visible(direction, self.requested(element) != Some(false));
            }
            HudElement::LockOn => game_core::hud::lock_on::hide(self.requested(element) == Some(false)),
            HudElement::Minimap => {}
        }
    }

    fn requested(&self, element: HudElement) -> Option<bool> {
        self.elements
            .iter()
            .map(|(_, _, entry)| entry)
            .filter(|entry| entry.element == element)
            .max_by_key(|entry| entry.seq)
            .map(|entry| entry.visible)
    }

    /// The game's view now (a torn read keeps the last one).
    fn read_view(&mut self) -> Option<View> {
        match game_core::camera::last() {
            game_core::camera::Last::Live(c) => {
                let v = View { eye: c.eye, target: c.target, fov: c.fov().filter(|f| f.is_finite()) };
                self.seen = Some(v);
                Some(v)
            }
            game_core::camera::Last::NotLive => {
                self.seen = None;
                None
            }
            game_core::camera::Last::Torn => self.seen,
        }
    }

    /// The mods' field-of-view factors handed to the game's lens, composed.
    fn publish_fov_scale(&self) {
        game_core::camera::lens::set_scale(game_core::camera::lens::compose(
            self.fov_scales.iter().map(|(_, k, _)| *k),
        ));
    }

    fn publish(&self) {
        game_core::camera::set(self.over.iter().next().map(|(_, _, o)| o.view()).as_ref());
    }

    /// Whether an override looks by the right stick (`look: "input"`): the controller is then read each frame.
    pub(crate) fn wants_stick(&self) -> bool {
        self.over.iter().any(|(_, _, o)| o.rig.look == CameraLook::Input)
    }

    /// The frame's turn of a rig looking by the right stick, `stick` its x and y as the player holds it (`None`: not
    /// read), `now_ns` the host's clock: the time since the last turn, at most a tenth of a second.
    pub(crate) fn turn_step(&mut self, stick: Option<[f32; 2]>, now_ns: i64) {
        let last = std::mem::replace(&mut self.turned_ns, now_ns);
        #[allow(clippy::cast_precision_loss, reason = "a frame's ns: exact enough")]
        let dt = if last > 0 { (now_ns.saturating_sub(last) as f64 / 1e9).clamp(0.0, 0.1) } else { 0.0 };
        let Some(stick) = stick else { return };
        let mut moved = false;
        for (_, _, o) in self.over.iter_mut() {
            moved |= o.turn(stick, dt);
        }
        if moved {
            self.publish();
        }
    }

    /// The frame's rays of a colliding rig (the main thread, each frame): the answer of the last taken as its reach,
    /// and the next asked from its pivot to its eye, a clearance beyond. The view site keeps the eye within the reach,
    /// so a wall is felt a frame or two after the eye reaches it.
    pub(crate) fn collide_step(&mut self, main: &MainThread, frame: i64) {
        let mut moved = false;
        for (_, _, o) in self.over.iter_mut() {
            if !o.rig.collide {
                continue;
            }
            if let Some((slot, asked)) = o.rig.ray {
                if let Some(a) = game_core::rays::take(main, slot) {
                    o.rig.ray = None;
                    let reach = reach_of(&a);
                    moved |= reach.to_bits() != o.rig.reach.to_bits();
                    o.rig.reach = reach;
                } else if frame.saturating_sub(asked) >= COLLIDE_FRAMES {
                    game_core::rays::cancel(main, slot);
                    o.rig.ray = None;
                }
            }
            if o.rig.ray.is_none()
                && let Some((pivot, eye)) = game_core::camera::reach_ray(&o.view())
            {
                let to = beyond(pivot, eye, COLLIDE_CLEARANCE);
                #[allow(clippy::cast_possible_truncation, reason = "a place in a map, within 100 km: a float's")]
                // (the scenery alone: never Link, whom the rig looks at, nor an actor walking by)
                let ask = game_core::rays::Ask::scenery(pivot.map(|v| v as f32), to.map(|v| v as f32));
                o.rig.ray = game_core::rays::ask(main, &ask).map(|slot| (slot, frame));
            }
        }
        if moved {
            self.publish();
        }
    }

    /// The frame's look at the actors rigs follow (the main thread): one the actors' list no longer has is gone, and
    /// the game's view is drawn from then on.
    pub(crate) fn follow_step(&mut self, main: &MainThread) {
        let mut moved = false;
        for (_, _, o) in self.over.iter_mut() {
            if let Some(f) = o.rig.follow.as_mut()
                && !f.gone
                && game_core::actors::by_address(main, f.address, f.serial).is_none()
            {
                f.gone = true;
                moved = true;
            }
        }
        if moved {
            self.publish();
        }
    }

    fn projection(&mut self, frame: i64) -> Projection {
        if self.proj_frame == frame {
            return self.proj;
        }
        let c = match game_core::camera::last() {
            game_core::camera::Last::Torn => return self.proj,
            game_core::camera::Last::NotLive => {
                self.proj_frame = frame;
                self.proj = Projection::default();
                return self.proj;
            }
            game_core::camera::Last::Live(c) => c,
        };
        self.proj_frame = frame;
        self.proj = Projection::default();
        // (the angle the 16:9 frame has, recorded, and the picture the game's lens opens it for)
        let picture = game_core::camera::lens::picture();
        let aspect = f64::from(picture);
        if !(c.fov > 0.01 && c.fov < 3.1) || !(aspect > 0.1 && aspect < 10.0) {
            return self.proj;
        }
        let tan_half = half_height(c.fov, picture);
        // (the matrix recorded with the eye, in the same view build; one older than a frame or two is from before a load)
        let matrix = c.matrix().filter(|_| (c.at_ns - c.matrix_ns).abs() < 100_000_000).map(|m| {
            let mut rows = [[0.0; 4]; 3];
            for (i, v) in m.iter().enumerate() {
                rows[i / 4][i % 4] = f64::from(*v);
            }
            rows
        });
        let rows = match matrix.filter(orthonormal) {
            Some(r) => r,
            None => match rows_of(c.eye, c.target) {
                Some(r) => rolled_rows(r, self.over.iter().next().map_or(0.0, |(_, _, o)| o.rig.roll), c.eye),
                None => return self.proj,
            },
        };
        let lens = self.over.iter().next().map_or(NO_LENS, |(_, _, o)| o.rig.lens);
        self.proj = Projection { have: true, rows, tan_half, aspect, lens };
        self.proj
    }
}

impl Services {
    /// Whether any mod holds the game still.
    #[must_use]
    pub fn pause_held(&self) -> bool {
        self.camera.borrow().pauses.len() > 0
    }

    /// A world point through this frame's view (read once a frame); `None` while there is no gameplay view.
    #[must_use]
    pub fn project(&self, world: [f64; 3]) -> Option<Projected> {
        let pv = self.camera.borrow_mut().projection(self.frame_no());
        if !pv.have {
            return None;
        }
        let mut v = [0.0; 3];
        for (r, out) in v.iter_mut().enumerate() {
            let row = pv.rows[r];
            *out = row[0] * world[0] + row[1] * world[1] + row[2] * world[2] + row[3];
        }
        let depth = -v[2];
        let in_front = depth > PROJECT_NEAR;
        let d = if in_front { depth } else { PROJECT_NEAR };
        // (clip units across the game's picture, then through an override's lens)
        let [zoom, lx, ly] = if pv.lens[0] > 0.0 { pv.lens } else { NO_LENS };
        let (u, w) = (v[0] / (d * pv.tan_half * pv.aspect), v[1] / (d * pv.tan_half));
        let (u, w) = (zoom * (u - lx), zoom * (w - ly));
        let (fx, fy) = (0.5 + u * 0.5, 0.5 - w * 0.5);
        let vh = if pv.aspect >= 16.0 / 9.0 { 1080.0 } else { 1920.0 / pv.aspect };
        let vw = vh * pv.aspect;
        Some(Projected {
            fx,
            fy,
            x: fx * vw,
            y: fy * vh,
            depth,
            distance: (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(),
            px_per_metre: zoom * vh / (2.0 * d * pv.tan_half),
            in_front,
            on_screen: in_front && (0.0..=1.0).contains(&fx) && (0.0..=1.0).contains(&fy),
        })
    }

    /// `game.pause`.
    pub(crate) fn game_pause(&self, cx: &CallCx<'_>) -> ApiResult<Handle> {
        let main = cx.main()?;
        let mode = self.game_mode();
        if mode != GameMode::Play && mode != GameMode::Paused {
            let when = match mode {
                GameMode::Loading => "while a map loads",
                GameMode::Movie => "in a movie",
                _ => "on the title screen",
            };
            return Err(ApiError::context(format!("the game is held still in play (or while paused), not {when}")));
        }
        let id = cx.mod_id.clone();
        let key = self.live_key();
        let h = {
            let mut c = self.camera.borrow_mut();
            let first = c.pauses.len() == 0;
            let Some(h) = c.pauses.insert(&id, key) else {
                return Err(ApiError::limit(format!(
                    "{HOLDS_MAX} pauses are held at once, all mods together: release one first"
                )));
            };
            // (the first: the game asked; the others count on it)
            if first && !game_core::pause::hold(main, true) {
                c.pauses.remove(&id, h);
                return Err(ApiError::context(
                    "the game cannot be held still now (its pause manager is not there yet)",
                ));
            }
            h
        };
        let owner = id.clone();
        self.live_hold(main, &id, key, "a pause (game.pause)".into(), move |s, main| {
            s.pause_give(main, &owner, h);
        });
        Ok(h)
    }

    fn pause_give(&self, main: &MainThread, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut c = self.camera.borrow_mut();
        let key = c.pauses.remove(id, h)?;
        if c.pauses.len() == 0 && !game_core::pause::hold(main, false) {
            host_sys::log::warn("mods: the game's pause could not be released (not the game's thread)");
        }
        Some(key)
    }

    /// Override one gameplay HUD element until release or mod unload.
    pub fn hud_element(
        &self,
        main: &MainThread,
        id: &ModId,
        element: game_core::hud::Element,
        visible: bool,
    ) -> ApiResult<Handle> {
        if (matches!(element, HudElement::Dpad(_)) && !game_core::hud::dpad::available())
            || (element == HudElement::LockOn && !game_core::hud::lock_on::available())
        {
            return Err(ApiError::not_available("ui.setHudVisibility"));
        }
        let key = self.live_key();
        let mut c = self.camera.borrow_mut();
        c.element_seq += 1;
        let seq = c.element_seq;
        let h = c
            .elements
            .insert(id, HeldElement { key, element, visible, seq })
            .ok_or_else(|| ApiError::limit("too many HUD element overrides"))?;
        c.publish_element(element);
        drop(c);
        let owner = id.clone();
        self.live_hold(main, id, key, format!("HUD element {element:?}"), move |s, _| {
            let mut c = s.camera.borrow_mut();
            if c.elements.remove(&owner, h).is_some() {
                c.publish_element(element);
            }
        });
        Ok(h)
    }

    /// Release this mod's override. The newest remaining request wins.
    pub fn hud_element_release(&self, id: &ModId, h: Handle) {
        let mut c = self.camera.borrow_mut();
        if let Some(entry) = c.elements.remove(id, h) {
            c.publish_element(entry.element);
            drop(c);
            self.live_end(entry.key);
        }
    }

    /// The game's HUD hidden for a mod (`hideGameHud`): the hide's handle, to give back with [`Services::hud_show`].
    pub fn hud_hide(&self, main: &MainThread, id: &ModId) -> ApiResult<Handle> {
        let key = self.live_key();
        let mut c = self.camera.borrow_mut();
        let first = c.hides.len() == 0;
        let Some(h) = c.hides.insert(id, key) else {
            return Err(ApiError::limit(format!(
                "{HOLDS_MAX} hides are held at once, all mods together: release one first"
            )));
        };
        if first && !game_core::pause::hud_hide(main, true) {
            c.hides.remove(id, h);
            return Err(ApiError::context("the game's HUD cannot be hidden now (its 2D layer is not there yet)"));
        }
        drop(c);
        let owner = id.clone();
        self.live_hold(main, id, key, "the game's HUD hidden".into(), move |s, main| {
            s.hud_give(main, &owner, h);
        });
        Ok(h)
    }

    /// A hide given back.
    pub fn hud_show(&self, main: &MainThread, id: &ModId, h: Handle) {
        self.live_end(self.hud_give(main, id, h));
    }

    fn hud_give(&self, main: &MainThread, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut c = self.camera.borrow_mut();
        let key = c.hides.remove(id, h)?;
        if c.hides.len() == 0 && !game_core::pause::hud_hide(main, false) {
            host_sys::log::warn("mods: the game's HUD could not be shown again (not the game's thread)");
        }
        Some(key)
    }

    /// The action ring shows `command` on the Switch button `button` for a mod (`showActionPrompt`), in place of
    /// what the game asks, while the handle is held; the newest held prompt shows. The handle goes back with
    /// [`Services::action_prompt_clear`].
    pub fn action_prompt_show(&self, main: &MainThread, id: &ModId, button: &str, command: &str) -> ApiResult<Handle> {
        // (a build without the ring's sites never shows it: refused, so a mod does not take a press for a prompt the
        // player cannot see)
        if !game_core::action_prompt::available() {
            return Err(ApiError::not_available("ui.showActionPrompt"));
        }
        if !command.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(ApiError::argument(format!(
                "longshot/ui showActionPrompt(): a command is a label of {} (letters, digits and _), not {command:?}",
                game_core::layout::action_prompt::COMMANDS_FILE
            )));
        }
        game_core::action_prompt::show(button, command).map_err(|e| match e {
            game_core::action_prompt::PromptError::NotAvailable => ApiError::not_available("ui.showActionPrompt"),
            game_core::action_prompt::PromptError::NoMemory => ApiError::context(e.to_string()),
            game_core::action_prompt::PromptError::TooManyNames => {
                ApiError::limit(format!("longshot/ui showActionPrompt(): {e}"))
            }
            _ => ApiError::argument(format!("longshot/ui showActionPrompt(): {e}")),
        })?;
        let key = self.live_key();
        let mut c = self.camera.borrow_mut();
        c.prompt_seq += 1;
        let seq = c.prompt_seq;
        let held = HeldPrompt { key, button: button.to_owned(), command: command.to_owned(), seq };
        let Some(h) = c.prompts.insert(id, held) else {
            drop(c);
            self.action_prompt_shown();
            return Err(ApiError::limit(format!(
                "{HOLDS_MAX} action prompts are held at once, all mods together: release one first"
            )));
        };
        drop(c);
        let owner = id.clone();
        self.live_hold(main, id, key, format!("the action prompt {command} on {button}"), move |s, _main| {
            s.action_prompt_give(&owner, h);
        });
        Ok(h)
    }

    /// A prompt given back: the ring shows the newest one still held, else the game's.
    pub fn action_prompt_clear(&self, id: &ModId, h: Handle) {
        self.live_end(self.action_prompt_give(id, h));
    }

    fn action_prompt_give(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        let key = self.camera.borrow_mut().prompts.remove(id, h)?.key;
        self.action_prompt_shown();
        Some(key)
    }

    /// The ring set to the newest prompt held, or given back to the game.
    fn action_prompt_shown(&self) {
        let c = self.camera.borrow();
        match c.prompts.iter().map(|(_, _, p)| p).max_by_key(|p| p.seq) {
            Some(p) => {
                if game_core::action_prompt::show(&p.button, &p.command).is_err() {
                    game_core::action_prompt::clear();
                }
            }
            None => game_core::action_prompt::clear(),
        }
    }

    /// Whether the game's HUD can be hidden in this build.
    #[must_use]
    pub fn hud_hidable(&self) -> bool {
        game_core::state::features() & game_core::state::field::MODE != 0
            && game_core::pause::features() & game_core::pause::feature::HUD != 0
    }

    /// Whether the game shows its HUD now (not in a cutscene; shown when it cannot be read).
    #[must_use]
    pub fn hud_shown(&self) -> bool {
        if game_core::state::read().is_some_and(|s| s.mode == game_core::state::Mode::Movie) {
            return false;
        }
        game_core::pause::hud_shown().unwrap_or(true)
    }

    /// The game's HUD kept hidden while a mod hides it (each frame, in the input step).
    pub(crate) fn hud_step(&self, main: &MainThread) {
        if self.camera.borrow().hides.len() > 0 {
            game_core::pause::hud_frame(main);
        }
        // Guest calls can re-enter services, so leave no RefCell borrow across them.
        let (mut hud, request) = {
            let mut c = self.camera.borrow_mut();
            let request = c.requested(HudElement::Minimap);
            (std::mem::take(&mut c.hud), request)
        };
        hud.frame(main, request);
        self.camera.borrow_mut().hud = hud;
    }

    /// A rig's options this game build does not have refused (`NotAvailableError`), each by its feature.
    fn rig_features(&self, rig: &CameraRig) -> ApiResult<()> {
        for (given, f) in [
            (rig.near.is_some(), Feature::CameraOverrideNear),
            (rig.drive_player_facing.is_some(), Feature::CameraOverrideDrivePlayerFacing),
            (rig.collide.is_some(), Feature::CameraOverrideCollide),
            (rig.roll.is_some(), Feature::CameraOverrideRoll),
            (rig.lens.is_some(), Feature::CameraOverrideLens),
        ] {
            if given && !self.feature(f) {
                return Err(ApiError::not_available(f.name()));
            }
        }
        Ok(())
    }

    /// A mod's field-of-view factor taken away: its live effect's key, if it had one.
    fn fov_scale_give(&self, id: &ModId) -> Option<LiveKey> {
        let mut c = self.camera.borrow_mut();
        let at = c.fov_scales.iter().position(|(m, _, _)| m == id)?;
        let (_, _, key) = c.fov_scales.remove(at);
        c.publish_fov_scale();
        Some(key)
    }

    fn override_release(&self, main: &MainThread, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut c = self.camera.borrow_mut();
        let o = c.over.remove(id, h)?;
        if let Some((slot, _)) = o.rig.ray {
            game_core::rays::cancel(main, slot);
            game_core::rays::idle(main);
        }
        c.publish();
        drop(c);
        self.claims.borrow_mut().release(main, id.as_str(), "camera");
        Some(o.key)
    }

    fn auto_center_suppress_drop(&self, main: &MainThread, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut c = self.camera.borrow_mut();
        let key = c.auto_center_suppress.remove(id, h)?;
        let active = c.auto_center_suppress.len() > 0;
        drop(c);
        game_core::camera::set_mod_suppress_auto_center(main, active);
        Some(key)
    }

    fn lock_on_look_suppress_drop(&self, main: &MainThread, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut c = self.camera.borrow_mut();
        let key = c.lock_on_look_suppress.remove(id, h)?;
        let active = c.lock_on_look_suppress.len() > 0;
        drop(c);
        game_core::camera::set_mod_suppress_lock_on_look(main, active);
        Some(key)
    }
}

impl CameraApi for Services {
    fn follow(&self, cx: &mut CallCx<'_>, view: Handle, actor: Handle) -> ApiResult<bool> {
        let main = cx.main()?;
        let a = game_core::actors::find(main, game_core::actors::Handle { id: actor.id, generation: actor.generation });
        self.follow_actor(cx.mod_id, view, a.as_ref())
    }

    fn set_fov_scale(&self, cx: &mut CallCx<'_>, scale: f64) -> ApiResult<()> {
        let main = cx.main()?;
        if !FOV_SCALE_RANGE.contains(&scale) {
            let (lo, hi) = (FOV_SCALE_RANGE.start(), FOV_SCALE_RANGE.end());
            return Err(ApiError::argument(format!("the field of view's scale is from {lo} to {hi}, given {scale}")));
        }
        let id = cx.mod_id.clone();
        #[allow(clippy::float_cmp, reason = "1 exactly is the game's angle: no factor")]
        if scale == 1.0 {
            self.live_end(self.fov_scale_give(&id));
            return Ok(());
        }
        {
            let mut c = self.camera.borrow_mut();
            if let Some(e) = c.fov_scales.iter_mut().find(|(m, _, _)| *m == id) {
                e.1 = scale;
                c.publish_fov_scale();
                return Ok(());
            }
        }
        let owner = id.clone();
        let key = self.live_add(main, &id, "a field-of-view scale (camera.setFovScale)".into(), move |s, _| {
            s.fov_scale_give(&owner);
        });
        let mut c = self.camera.borrow_mut();
        c.fov_scales.push((id, scale, key));
        c.publish_fov_scale();
        Ok(())
    }

    fn state(&self, _cx: &mut CallCx<'_>) -> ApiResult<Option<CameraState>> {
        let mut c = self.camera.borrow_mut();
        let Some(v) = c.read_view() else { return Ok(None) };
        let over = c.over.iter().next().map(|(_, _, o)| o.fov);
        // (with an override that sets a field of view, it is that; null while none was seen)
        let fov = match over {
            Some(f) if f > 0.0 => Some(f),
            _ => v.fov.map(f64::to_degrees),
        };
        Ok(Some(CameraState {
            frame: self.frame_no(),
            position: v3(v.eye),
            target: v3(v.target),
            fov,
            overridden: over.is_some(),
        }))
    }

    fn r#override(&self, cx: &mut CallCx<'_>, rig: &CameraRig) -> ApiResult<Handle> {
        let main = cx.main()?;
        self.rig_features(rig)?;
        if let Some(f) = rig.fov
            && !(5.0..=140.0).contains(&f)
        {
            return Err(ApiError::argument(format!("the rig's fov is from 5 to 140 degrees, given {f}")));
        }
        let id = cx.mod_id.clone();
        let v = {
            let mut c = self.camera.borrow_mut();
            if c.over.count_of(&id) > 0 {
                return Err(ApiError::context("the mod overrides the camera already: release that override first"));
            }
            c.read_view().ok_or_else(|| {
                ApiError::context(
                    "there is no gameplay camera now (the title screen, a map loading): override it in play",
                )
            })?
        };
        let r = rig_of(rig, (v.eye, v.target), host_sys::time::now_ns())?;
        self.claims.borrow_mut().take(main, id.as_str(), "camera")?;
        let key = self.live_key();
        let h = {
            let mut c = self.camera.borrow_mut();
            let h =
                c.over.insert(&id, Override { eye: v.eye, target: v.target, fov: rig.fov.unwrap_or(0.0), rig: r, key });
            c.publish();
            h
        };
        let Some(h) = h else {
            // (another mod's override holds the one slot: the claim said so already; this is a bug)
            self.claims.borrow_mut().release(main, id.as_str(), "camera");
            return Err(ApiError::new(ErrorClass::Claim, "the claim \"camera\" is another mod's"));
        };
        let owner = id.clone();
        self.live_hold(main, &id, key, "a camera override".into(), move |s, main| {
            s.override_release(main, &owner, h);
        });
        Ok(h)
    }

    fn nudge(&self, cx: &mut CallCx<'_>, delta: &CameraNudge) -> ApiResult<()> {
        let main = cx.main()?;
        let yaw = delta.yaw.unwrap_or(0.0);
        let pitch = delta.pitch.unwrap_or(0.0);
        if !yaw.is_finite() || !(-30.0..=30.0).contains(&yaw) {
            return Err(ApiError::argument(format!("camera.nudge yaw must be finite in -30..=30, given {yaw}")));
        }
        if !pitch.is_finite() || !(-30.0..=30.0).contains(&pitch) {
            return Err(ApiError::argument(format!("camera.nudge pitch must be finite in -30..=30, given {pitch}")));
        }
        #[allow(clippy::cast_possible_truncation, reason = "bounded to [-30, 30] degrees for f32 camera fields")]
        game_core::camera::queue_nudge(main, yaw as f32, pitch as f32);
        Ok(())
    }

    fn suppress_auto_center(&self, cx: &mut CallCx<'_>) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let h = self
            .camera
            .borrow_mut()
            .auto_center_suppress
            .insert(&id, LiveKey::default())
            .ok_or_else(|| ApiError::limit(format!("{HOLDS_MAX} auto-center suppressions held already")))?;
        game_core::camera::set_mod_suppress_auto_center(main, true);
        let owner = id.clone();
        let live = self.live_add(main, &id, "camera auto-centering suppressed (camera.suppressAutoCenter)".into(), move |s, m| {
            s.auto_center_suppress_drop(m, &owner, h);
        });
        if let Some(k) = self.camera.borrow_mut().auto_center_suppress.get_mut(&id, h) {
            *k = live;
        }
        Ok(h)
    }

    fn suppress_lock_on_look(&self, cx: &mut CallCx<'_>) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let h = self
            .camera
            .borrow_mut()
            .lock_on_look_suppress
            .insert(&id, LiveKey::default())
            .ok_or_else(|| ApiError::limit(format!("{HOLDS_MAX} lock-on look suppressions held already")))?;
        game_core::camera::set_mod_suppress_lock_on_look(main, true);
        let owner = id.clone();
        let live = self.live_add(
            main,
            &id,
            "lock-on mouse look suppressed (camera.suppressLockOnLook)".into(),
            move |s, m| {
                s.lock_on_look_suppress_drop(m, &owner, h);
            },
        );
        if let Some(k) = self.camera.borrow_mut().lock_on_look_suppress.get_mut(&id, h) {
            *k = live;
        }
        Ok(h)
    }

    fn look_delta(&self, _cx: &mut CallCx<'_>) -> ApiResult<CameraLookDelta> {
        let frame = self.frame_no();
        let mut c = self.camera.borrow_mut();
        if let Some((cached_frame, cached)) = &c.look_delta
            && *cached_frame == frame
        {
            return Ok(cached.clone());
        }
        let d = game_core::camera::sample_look_delta();
        let val = CameraLookDelta {
            frame,
            mouse_dx: i64::from(d.mouse_dx),
            mouse_dy: i64::from(d.mouse_dy),
            stick_active: d.stick_active,
            free_camera: d.free_camera,
            last_manual_ms: d.last_manual_ms,
        };
        c.look_delta = Some((frame, val.clone()));
        Ok(val)
    }
}

impl CameraAutoCenterSuppressApi for Services {
    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        let main = cx.main()?;
        if let Some(k) = self.auto_center_suppress_drop(main, cx.mod_id, this) {
            self.live_end(k);
        }
        Ok(())
    }
}

impl CameraLockOnLookSuppressApi for Services {
    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        let main = cx.main()?;
        if let Some(k) = self.lock_on_look_suppress_drop(main, cx.mod_id, this) {
            self.live_end(k);
        }
        Ok(())
    }
}

impl Services {
    /// `camera.follow`'s work, `actor` the game-core list's entry (`None`: not listed now).
    fn follow_actor(&self, id: &ModId, view: Handle, actor: Option<&game_core::actors::Actor>) -> ApiResult<bool> {
        let mut c = self.camera.borrow_mut();
        let o = c.over.get_mut(id, view).ok_or_else(|| ApiError::stale("override"))?;
        let Some(a) = actor else { return Ok(false) };
        o.rig.attach = CameraAttach::Player;
        o.rig.follow = Some(Followed { address: a.address, serial: a.serial, gone: false });
        c.publish();
        Ok(true)
    }
}

impl CameraOverrideApi for Services {
    fn set_position(&self, cx: &mut CallCx<'_>, this: Handle, position: &Vec3) -> ApiResult<()> {
        let mut c = self.camera.borrow_mut();
        let o = c.over.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("override"))?;
        if o.rig.attach == CameraAttach::Player {
            return Err(ApiError::context("the view's eye is on Link (attach \"player\"): setOffset moves it"));
        }
        if far_off(position) {
            return Err(ApiError::argument(format!(
                "the position is more than {CAMERA_FAR:.0} m from the world's origin"
            )));
        }
        if distance(o.target, position) < 0.01 {
            return Err(ApiError::argument(
                "the position is on the target (less than 0.01 m from it): move the target first",
            ));
        }
        o.eye = [position.x, position.y, position.z];
        c.publish();
        Ok(())
    }

    fn set_target(&self, cx: &mut CallCx<'_>, this: Handle, target: &Vec3) -> ApiResult<()> {
        let mut c = self.camera.borrow_mut();
        let o = c.over.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("override"))?;
        if o.rig.look != CameraLook::Target {
            return Err(ApiError::context(
                "the view looks by its angles (look \"input\" or \"fixed\"): setAngles turns it",
            ));
        }
        if far_off(target) {
            return Err(ApiError::argument(format!(
                "the target is more than {CAMERA_FAR:.0} m from the world's origin"
            )));
        }
        let d = distance(o.eye, target);
        if d < 0.01 {
            return Err(ApiError::argument(format!("the target is {d} m from the eye: at least 0.01 m")));
        }
        o.target = [target.x, target.y, target.z];
        c.publish();
        Ok(())
    }

    fn set_fov(&self, cx: &mut CallCx<'_>, this: Handle, fov: f64) -> ApiResult<()> {
        let mut c = self.camera.borrow_mut();
        let o = c.over.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("override"))?;
        if !(5.0..=140.0).contains(&fov) {
            return Err(ApiError::argument(format!("fov is from 5 to 140 degrees, given {fov}")));
        }
        o.fov = fov;
        c.publish();
        Ok(())
    }

    fn set_roll(&self, cx: &mut CallCx<'_>, this: Handle, roll: f64) -> ApiResult<()> {
        self.rig_features(&CameraRig { roll: Some(roll), ..CameraRig::default() })?;
        let roll = roll_of(roll)?;
        let mut c = self.camera.borrow_mut();
        let o = c.over.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("override"))?;
        o.rig.roll = roll;
        c.publish();
        Ok(())
    }

    fn set_lens(&self, cx: &mut CallCx<'_>, this: Handle, lens: &CameraLens) -> ApiResult<()> {
        self.rig_features(&CameraRig { lens: Some(lens.clone()), ..CameraRig::default() })?;
        let lens = lens_of(lens)?;
        let mut c = self.camera.borrow_mut();
        let o = c.over.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("override"))?;
        o.rig.lens = lens;
        c.publish();
        Ok(())
    }

    fn set_offset(&self, cx: &mut CallCx<'_>, this: Handle, offset: &Vec3) -> ApiResult<()> {
        let mut c = self.camera.borrow_mut();
        let o = c.over.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("override"))?;
        if o.rig.attach != CameraAttach::Player {
            return Err(ApiError::context("the view's eye is not on Link (attach \"world\"): setPosition moves it"));
        }
        o.rig.offset = offset_of(offset)?;
        c.publish();
        Ok(())
    }

    fn set_angles(&self, cx: &mut CallCx<'_>, this: Handle, yaw: f64, pitch: f64) -> ApiResult<()> {
        let mut c = self.camera.borrow_mut();
        let o = c.over.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("override"))?;
        if o.rig.look == CameraLook::Target {
            return Err(ApiError::context("the view looks at a point (look \"target\"): setTarget turns it"));
        }
        if !yaw.is_finite() || !pitch.is_finite() {
            return Err(ApiError::argument("the yaw and the pitch are numbers of degrees"));
        }
        o.rig.yaw = wrap180(yaw);
        o.rig.pitch = pitch.clamp(o.rig.pitch_limits[0], o.rig.pitch_limits[1]);
        c.publish();
        Ok(())
    }

    fn angles(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<CameraAngles> {
        let mut c = self.camera.borrow_mut();
        let seen = c.read_view();
        let o = c.over.get(cx.mod_id, this).ok_or_else(|| ApiError::stale("override"))?;
        if o.rig.look != CameraLook::Target {
            return Ok(CameraAngles { yaw: o.rig.yaw, pitch: o.rig.pitch, roll: o.rig.roll });
        }
        // (an eye on Link: where the last view the game built put it)
        let eye = match (o.rig.attach, seen) {
            (CameraAttach::Player, Some(v)) => v.eye,
            _ => o.eye,
        };
        let (yaw, pitch) = angles_of(eye, o.target);
        Ok(CameraAngles { yaw: wrap180(yaw), pitch, roll: o.rig.roll })
    }

    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        let main = cx.main()?;
        self.live_end(self.override_release(main, cx.mod_id, this));
        Ok(())
    }
}

impl GamePauseApi for Services {
    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        let main = cx.main()?;
        self.live_end(self.pause_give(main, cx.mod_id, this));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::bindings::CameraOffset;
    use crate::call::TestHost;
    use crate::disk::MemDisk;
    use crate::manifest::{Reader, parse};
    use crate::perms::Grants;
    use std::sync::Arc;

    #[test]
    fn a_hud_element_override_ends_given_back_or_with_its_mod() {
        Services::for_tests(Arc::new(MemDisk::new())).live_handle_ends(
            |s, cx| s.hud_element(cx.main().unwrap(), cx.mod_id, HudElement::Minimap, false).unwrap(),
            |s, cx, h| s.hud_element_release(cx.mod_id, h),
            |s, id| s.camera.borrow().elements.count_of(id),
        );
    }

    #[test]
    fn dpad_centres_follow_the_picture_inside_the_target() {
        let aspect = Some(16.0 / 9.0);
        assert_eq!(dpad_screen_point([0.25, 0.5], 3440.0, 1440.0, aspect, 2.0), [540.0, 360.0]);
        assert_eq!(dpad_screen_point([0.25, 0.5], 3440.0, 1440.0, Some(3440.0 / 1440.0), 2.0), [430.0, 360.0]);
        assert_eq!(dpad_screen_point([0.0, 0.25], 1920.0, 1201.0, aspect, 1.0), [0.0, 330.0]);
        assert_eq!(dpad_screen_point([1.0, 1.0], 3441.0, 1440.0, aspect, 1.0), [3000.0, 1440.0]);
    }

    #[test]
    fn dpad_centres_follow_the_full_offscreen_blit() {
        assert_eq!(dpad_screen_point([0.25, 0.5], 3440.0, 1440.0, None, 2.0), [430.0, 360.0]);
    }

    #[test]
    fn hud_element_handles_are_owned_and_released_once() {
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let a = ModId::new("test/first");
        let b = ModId::new("test/second");
        for id in [&a, &b] {
            let json = format!(r#"{{"id":"{id}","name":"X","version":"1.0.0","permissions":["ui.hud"]}}"#);
            let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            s.mod_starting(&main, id, &m, &Grants::from_names(["ui.hud"]), true);
        }
        let first = s.hud_element(&main, &a, HudElement::Minimap, false).unwrap();
        let second = s.hud_element(&main, &b, HudElement::Minimap, true).unwrap();
        s.hud_element_release(&a, second);
        assert_eq!(s.camera.borrow().requested(HudElement::Minimap), Some(true));
        s.hud_element_release(&b, second);
        s.hud_element_release(&b, second);
        assert_eq!(s.camera.borrow().requested(HudElement::Minimap), Some(false));
        s.mod_stopped(&main, &a);
        assert_eq!(s.camera.borrow().requested(HudElement::Minimap), None);
        s.hud_element_release(&a, first);
        s.mod_stopped(&main, &b);
        assert_eq!(s.camera.borrow().elements.len(), 0);
    }

    /// The lock-on cursor: the newest request of every mod's hides it or gives it to the game (the rule's value and
    /// the 2D screen's flag, `game_core::hud::lock_on`), a mod's stop gives its request back, and a build without the
    /// cursor's sites refuses the element.
    #[test]
    fn the_lock_on_cursor_follows_the_newest_request() {
        use game_core::hud::lock_on;
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let a = ModId::new("test/first");
        let b = ModId::new("test/second");
        for id in [&a, &b] {
            let json = format!(r#"{{"id":"{id}","name":"X","version":"1.0.0","permissions":["ui.hud"]}}"#);
            let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            s.mod_starting(&main, id, &m, &Grants::from_names(["ui.hud"]), true);
        }
        host_sys::fake::set_build("t", "0000000000000000000000000000000000000000");
        let refused = s.hud_element(&main, &a, HudElement::LockOn, false).map_err(|e| e.class);
        assert_eq!(refused, Err(ErrorClass::NotAvailable), "no site placed: refused");
        assert!(!lock_on::hidden());
        host_sys::fake::set_build("t", game_core::layout::queries::BUILD);
        assert!(lock_on::available(), "the build places hud.lockOnHidden");
        let hide = s.hud_element(&main, &a, HudElement::LockOn, false).unwrap();
        assert!(lock_on::hidden(), "hidden");
        let show = s.hud_element(&main, &b, HudElement::LockOn, true).unwrap();
        assert!(!lock_on::hidden(), "a newer request to show it wins");
        s.hud_element_release(&b, show);
        assert!(lock_on::hidden(), "the older hide again");
        let minimap = s.hud_element(&main, &b, HudElement::Minimap, true).unwrap();
        assert!(lock_on::hidden(), "another element's request leaves it");
        s.hud_element_release(&b, minimap);
        s.mod_stopped(&main, &a);
        assert!(!lock_on::hidden(), "the mod stopped: given back");
        s.hud_element_release(&a, hide);
        assert!(!lock_on::hidden());
        host_sys::fake::set_build("", "");
    }

    #[test]
    fn the_mods_fov_scales_multiply_and_each_stop_takes_its_own_away() {
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let (a, b) = (ModId::new("a/x"), ModId::new("b/y"));
        for id in [&a, &b] {
            let json =
                format!("{{\"id\":\"{id}\",\"name\":\"X\",\"version\":\"1.0.0\",\"permissions\":[\"camera.write\"]}}");
            let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            s.mod_starting(&main, id, &m, &Grants::from_names(["camera.write"]), true);
        }
        let mut h = TestHost::default();
        let scale = |s: &Services, id: &ModId, h: &mut TestHost, k: f64| {
            let mut cx = CallCx::on_main(&main, id, h);
            CameraApi::set_fov_scale(s, &mut cx, k)
        };
        game_core::camera::lens::set_scale(1.0);
        scale(&s, &a, &mut h, 1.5).unwrap();
        assert_eq!(game_core::camera::lens::scale(), 1.5);
        scale(&s, &b, &mut h, 0.5).unwrap();
        assert_eq!(game_core::camera::lens::scale(), 0.75, "every mod's factor multiplies");
        scale(&s, &a, &mut h, 2.0).unwrap();
        assert_eq!(game_core::camera::lens::scale(), 1.0, "a call replaces the mod's own factor");
        for bad in [0.05, 10.5, f64::NAN, f64::INFINITY] {
            let e = scale(&s, &a, &mut h, bad).expect_err("out of range");
            assert_eq!(e.class, ErrorClass::Argument, "{bad}");
        }
        s.mod_stopped(&main, &b);
        assert_eq!(game_core::camera::lens::scale(), 2.0, "the stopped mod's factor is undone");
        scale(&s, &a, &mut h, 1.0).unwrap();
        assert_eq!(game_core::camera::lens::scale(), 1.0, "1 takes the factor away");
        assert!(s.camera.borrow().fov_scales.is_empty());
        s.mod_stopped(&main, &a);
        assert_eq!(game_core::camera::lens::scale(), 1.0);
    }

    #[test]
    fn a_view_from_behind_looks_along_minus_back() {
        let rows = rows_of([0.0, 0.0, 10.0], [0.0, 0.0, 0.0]).unwrap();
        assert!(orthonormal(&rows));
        // (the target is 10 m ahead: depth 10)
        let v2 = rows[2][2] * 0.0 + rows[2][3];
        assert!((-v2 - 10.0).abs() < 1e-9);
        assert!(rows_of([0.0, 10.0, 0.0], [0.0, 0.0, 0.0]).is_none(), "straight down");
    }

    const START: ([f64; 3], [f64; 3]) = ([0.0, 0.0, 0.0], [1.0, 1.0, 0.0]);

    #[test]
    fn a_rig_starts_where_the_game_looks_with_its_defaults() {
        let r = rig_of(&CameraRig::default(), START, 7).expect("a rig");
        assert_eq!((r.attach, r.look), (CameraAttach::World, CameraLook::Target), "no rig: today's override");
        assert!((r.yaw - 90.0).abs() < 1e-9 && (r.pitch - 45.0).abs() < 1e-9, "toward +x and up: {r:?}");
        assert_eq!((r.offset, r.pitch_limits, r.blend_ns, r.near), (OFFSET, PITCH_LIMITS, 0, 0.0));
        let on_link =
            CameraRig { attach: Some(CameraAttach::Player), blend_seconds: Some(0.25), ..CameraRig::default() };
        let r = rig_of(&on_link, START, 7).expect("a rig");
        assert_eq!(r.look, CameraLook::Input, "on Link, the stick looks by default");
        assert_eq!((r.blend_start_ns, r.blend_ns), (7, 250_000_000));
        let near = CameraRig { near: Some(0.05), ..CameraRig::default() };
        let r = rig_of(&near, START, 0).expect("a rig");
        assert_eq!(r.near, 0.05);
        assert_eq!(
            Override { eye: START.0, target: START.1, fov: 0.0, rig: r, key: LiveKey::default() }.view().near,
            0.05
        );
        assert!(!r.drive_facing, "left out: the game's camera keeps its own yaw");
        let facing = CameraRig { drive_player_facing: Some(true), ..CameraRig::default() };
        assert!(rig_of(&facing, START, 0).expect("a rig").drive_facing);
        let collide = CameraRig { collide: Some(true), attach: Some(CameraAttach::Player), ..CameraRig::default() };
        let c = rig_of(&collide, START, 0).expect("a rig");
        assert!(c.collide && c.reach == f64::INFINITY && c.ray.is_none(), "no ray yet: as far as the rig puts it");
        let low = CameraRig { pitch_min: Some(-10.0), pitch_max: Some(10.0), ..CameraRig::default() };
        assert_eq!(rig_of(&low, START, 0).expect("a rig").pitch, 10.0, "the start held to the limits");
    }

    #[test]
    fn a_rigs_options_out_of_range_are_refused() {
        let bad = [
            CameraRig { pitch_min: Some(10.0), pitch_max: Some(-10.0), ..CameraRig::default() },
            CameraRig { pitch_min: Some(-90.0), ..CameraRig::default() },
            CameraRig { pitch_min: Some(85.0), ..CameraRig::default() },
            CameraRig { pitch_max: Some(f64::NAN), ..CameraRig::default() },
            CameraRig { blend_seconds: Some(5.5), ..CameraRig::default() },
            CameraRig { blend_seconds: Some(-1.0), ..CameraRig::default() },
            CameraRig { near: Some(0.0), ..CameraRig::default() },
            CameraRig { near: Some(10.5), ..CameraRig::default() },
            CameraRig { near: Some(f64::NAN), ..CameraRig::default() },
            CameraRig { collide: Some(true), look: Some(CameraLook::Fixed), ..CameraRig::default() },
            CameraRig {
                offset: Some(CameraOffset { y: Some(101.0), ..CameraOffset::default() }),
                ..CameraRig::default()
            },
            CameraRig {
                offset: Some(CameraOffset { x: Some(f64::NAN), ..CameraOffset::default() }),
                ..CameraRig::default()
            },
        ];
        for r in &bad {
            let e = rig_of(r, START, 0).expect_err("refused");
            assert_eq!(e.class, ErrorClass::Argument, "{r:?}");
        }
    }

    #[test]
    fn a_lens_is_a_zoom_and_a_point_or_a_tile() {
        use crate::bindings::CameraTile;
        let tile = |grid, col, row| CameraLens {
            tile: Some(CameraTile { grid: Some(grid), col: Some(col), row: Some(row) }),
            ..CameraLens::default()
        };
        assert_eq!(lens_of(&CameraLens::default()).expect("none"), NO_LENS);
        let l = lens_of(&CameraLens { zoom: Some(2.0), x: Some(0.25), y: Some(-0.125), tile: None }).expect("a lens");
        assert_eq!(l, [2.0, 0.5, -0.25], "x and y in pictures, kept in clip units");
        assert_eq!(lens_of(&tile(2, 0, 0)).expect("top left"), [2.0, -0.5, 0.5]);
        assert_eq!(lens_of(&tile(2, 1, 1)).expect("bottom right"), [2.0, 0.5, -0.5]);
        assert_eq!(lens_of(&tile(3, 1, 1)).expect("the middle of three"), [3.0, 0.0, 0.0]);
        assert_eq!(lens_of(&tile(1, 0, 0)).expect("one tile: the picture"), [1.0, 0.0, 0.0]);
        for bad in [
            tile(0, 0, 0),
            tile(17, 0, 0),
            tile(2, 2, 0),
            tile(2, 0, -1),
            CameraLens { zoom: Some(2.0), ..tile(2, 0, 0) },
            CameraLens { tile: Some(CameraTile { grid: Some(2), col: None, row: Some(0) }), ..CameraLens::default() },
            CameraLens { zoom: Some(0.5), ..CameraLens::default() },
            CameraLens { zoom: Some(17.0), ..CameraLens::default() },
            CameraLens { x: Some(9.0), ..CameraLens::default() },
            CameraLens { x: Some(0.1), ..CameraLens::default() },
            CameraLens { zoom: Some(2.0), x: Some(0.3), ..CameraLens::default() },
            CameraLens { y: Some(f64::NAN), ..CameraLens::default() },
        ] {
            assert_eq!(lens_of(&bad).expect_err("refused").class, ErrorClass::Argument, "{bad:?}");
        }
        assert_eq!(roll_of(181.0).expect_err("refused").class, ErrorClass::Argument);
        assert_eq!(
            rig_of(&CameraRig { roll: Some(-30.0), ..CameraRig::default() }, START, 0).expect("a rig").roll,
            -30.0
        );
    }

    #[test]
    fn a_projected_point_goes_through_the_lens() {
        let base = Projection {
            have: true,
            rows: rows_of([0.0, 0.0, 0.0], [0.0, 0.0, -1.0]).expect("rows"),
            tan_half: 1.0,
            aspect: 1.0,
            lens: NO_LENS,
        };
        let at = |p: Projection, w: [f64; 3]| {
            let s = Services::for_tests(Arc::new(MemDisk::new()));
            s.camera.borrow_mut().proj = p;
            s.camera.borrow_mut().proj_frame = s.frame_no();
            s.project(w).expect("projected")
        };
        let plain = at(base, [0.5, 0.0, -1.0]);
        assert!((plain.fx - 0.75).abs() < 1e-9, "{}", plain.fx);
        let lensed = at(Projection { lens: [2.0, 1.0, 0.0], ..base }, [0.5, 0.0, -1.0]);
        assert!(
            lensed.fx.abs() < 1e-9,
            "magnified twice about the right edge: half way there is the left edge: {}",
            lensed.fx
        );
        assert!((lensed.px_per_metre - 2.0 * plain.px_per_metre).abs() < 1e-9);
    }

    #[test]
    fn a_projected_point_is_where_the_games_lens_draws_it() {
        use game_core::camera::lens;
        for picture in [5.0 / 4.0, 4.0 / 3.0, 1.6, 16.0 / 9.0, 21.0 / 9.0, 32.0 / 9.0f32] {
            for fov in [0.4f32, 45.0f32.to_radians(), 50.0f32.to_radians(), 1.2] {
                let s = Services::for_tests(Arc::new(MemDisk::new()));
                s.camera.borrow_mut().proj = Projection {
                    have: true,
                    rows: rows_of([0.0, 0.0, 0.0], [0.0, 0.0, -1.0]).expect("rows"),
                    tan_half: half_height(f64::from(fov), picture),
                    aspect: f64::from(picture),
                    lens: NO_LENS,
                };
                s.camera.borrow_mut().proj_frame = s.frame_no();
                // (the game's matrix: the cotangent of the half-angle its lens site leaves, and that over the ratio)
                let cot = 1.0 / f64::from((lens::framed(fov, lens::taller(picture)) * 0.5).tan());
                for [x, y, z] in [[0.0, 0.0, -5.0], [1.5, 0.7, -4.0], [-2.0, 1.1, -6.0], [0.3, -0.9, -2.5]] {
                    let at = s.project([x, y, z]).expect("projected");
                    let (fx, fy) = (0.5 + 0.5 * x * cot / f64::from(picture) / -z, 0.5 - 0.5 * y * cot / -z);
                    assert!((at.fx - fx).abs() < 1e-5, "{picture} {fov}: {} for {fx} across", at.fx);
                    assert!((at.fy - fy).abs() < 1e-5, "{picture} {fov}: {} for {fy} down", at.fy);
                }
            }
        }
    }

    #[test]
    fn the_stick_turns_an_input_rig_within_its_limits() {
        let rig = CameraRig { look: Some(CameraLook::Input), ..CameraRig::default() };
        let mut o = Override {
            eye: START.0,
            target: START.1,
            fov: 0.0,
            rig: rig_of(&rig, ([0.0; 3], [0.0, 0.0, 1.0]), 0).expect("a rig"),
            key: LiveKey::default(),
        };
        assert!(!o.turn([0.0, 0.0], 0.1), "at rest: no turn");
        assert!(!o.turn([1.0, 0.0], 0.0), "no time: no turn");
        assert!(o.turn([1.0, 1.0], 0.5));
        assert!((o.rig.yaw + 60.0).abs() < 1e-9, "right: the yaw falls 120 a second: {}", o.rig.yaw);
        assert!((o.rig.pitch - 45.0).abs() < 1e-9, "up: 90 a second");
        assert!(o.turn([-1.0, 1.0], 1.0));
        assert_eq!(o.rig.pitch, 80.0, "held to the limit");
        assert!((o.rig.yaw - 60.0).abs() < 1e-9);
        assert!(o.turn([-1.0, 0.0], 1.0));
        assert!((o.rig.yaw - 180.0).abs() < 1e-9 || (o.rig.yaw + 180.0).abs() < 1e-9, "wrapped: {}", o.rig.yaw);
        o.rig.look = CameraLook::Fixed;
        assert!(!o.turn([1.0, 1.0], 0.1), "fixed: the stick does not turn it");
        let v = o.view();
        assert_eq!(v.look, game_core::camera::Look::Angles);
        assert!(!v.attach_player);
    }

    #[test]
    fn a_colliding_rigs_reach_is_in_front_of_what_its_ray_hit() {
        let hit =
            |distance| game_core::rays::Answer { hit: Some(true), distance, ..game_core::rays::Answer::default() };
        assert!((reach_of(&hit(3.0)) - 2.8).abs() < 1e-9, "the clearance in front of the wall");
        assert_eq!(reach_of(&hit(0.05)), COLLIDE_MIN, "never into the pivot");
        assert_eq!(reach_of(&hit(f32::NAN)), f64::INFINITY);
        assert_eq!(
            reach_of(&game_core::rays::Answer { hit: Some(false), ..hit(3.0) }),
            f64::INFINITY,
            "nothing between"
        );
        assert_eq!(reach_of(&game_core::rays::Answer { hit: None, ..hit(3.0) }), f64::INFINITY, "not cast");
        assert_eq!(beyond([0.0; 3], [0.0, 0.0, 2.0], 0.5), [0.0, 0.0, 2.5]);
        assert_eq!(beyond([1.0; 3], [1.0; 3], 0.5), [1.0; 3]);
    }

    #[test]
    fn angles_wrap_to_a_half_turn_either_way() {
        assert_eq!(wrap180(190.0), -170.0);
        assert_eq!(wrap180(-180.0), -180.0);
        assert_eq!(wrap180(540.0), -180.0);
        let (yaw, pitch) = angles_of([0.0; 3], [0.0, 0.0, -1.0]);
        assert!((yaw.abs() - 180.0).abs() < 1e-9 && pitch == 0.0);
    }

    #[test]
    fn nudge_validates_bounds_and_suppress_auto_center_cleans_up() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let s = Services::for_tests(Arc::new(MemDisk::new()));
        let mut h = TestHost::default();
        let id = ModId::new("me/cam");
        {
            let mut cx = CallCx::on_main(&main, &id, &mut h);
            let bad = CameraApi::nudge(&s, &mut cx, &CameraNudge { yaw: Some(45.0), pitch: None }).unwrap_err();
            assert_eq!(bad.class, ErrorClass::Argument);
            CameraApi::nudge(&s, &mut cx, &CameraNudge { yaw: Some(10.0), pitch: Some(-2.5) }).unwrap();

            let sup = CameraApi::suppress_auto_center(&s, &mut cx).unwrap();
            assert!(game_core::camera::mod_suppress_auto_center());
            CameraAutoCenterSuppressApi::release(&s, &mut cx, sup).unwrap();
            assert!(!game_core::camera::mod_suppress_auto_center());

            let lock_sup = CameraApi::suppress_lock_on_look(&s, &mut cx).unwrap();
            assert!(game_core::camera::mod_suppress_lock_on_look());
            CameraLockOnLookSuppressApi::release(&s, &mut cx, lock_sup).unwrap();
            assert!(!game_core::camera::mod_suppress_lock_on_look());
        }
    }
}
