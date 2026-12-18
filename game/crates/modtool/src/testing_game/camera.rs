//! The fake game's camera: the view the game builds each frame (a test's `game.camera.set`), handed to the hooks the
//! game's view and lens sites call (`game_core::camera`'s `view_hook`, `fov_hook`, `matrix_hook`), its angle scaled by the
//! mods' field-of-view factors as the game's lens does (`game_core::camera::lens`), and the view the game draws then: a
//! mod's override while one is on.

use serde_json::{Value as J, json};

/// The game's camera as a test sets it, and the view last drawn.
#[derive(Debug, Clone)]
pub struct Camera {
    /// The game's own view: eye, target, vertical field of view in degrees (`None`: none, a title screen or a load).
    pub game: Option<([f64; 3], [f64; 3], f64)>,
    /// The view drawn at the last frame: eye, target, degrees, overridden.
    pub drawn: Option<([f64; 3], [f64; 3], f64, bool)>,
    /// Camera nudges queued via `camera.nudge` and consumed at each frame build.
    pub nudges: Vec<(f32, f32)>,
}

impl Default for Camera {
    /// The game's camera until a test sets one: from (0, 1.6, 3) toward (0, 1, 0), 50 degrees.
    fn default() -> Self {
        Self { game: Some(([0.0, 1.6, 3.0], [0.0, 1.0, 0.0], FOV)), drawn: None, nudges: Vec::new() }
    }
}

/// The game's default field of view, degrees (what a camera set without one has).
const FOV: f64 = 50.0;

fn vec3(v: Option<&J>, or: [f64; 3]) -> [f64; 3] {
    let n = |k: &str, d: f64| v.and_then(|v| v.get(k)).and_then(J::as_f64).unwrap_or(d);
    [n("x", or[0]), n("y", or[1]), n("z", or[2])]
}

fn point(p: [f64; 3]) -> J {
    json!({ "x": p[0], "y": p[1], "z": p[2] })
}

/// The view matrix the game lays out for a view: world to view, row-major 3x4, rows right, up and back.
fn matrix(eye: [f64; 3], target: [f64; 3]) -> [f32; 12] {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross =
        |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |a: [f64; 3]| {
        let l = dot(a, a).sqrt();
        if l > 1e-9 { [a[0] / l, a[1] / l, a[2] / l] } else { [0.0, 0.0, 1.0] }
    };
    let back = unit(sub(eye, target));
    let right = unit(cross([0.0, 1.0, 0.0], back));
    let up = cross(back, right);
    let mut m = [0f32; 12];
    for (r, row) in [right, up, back].iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            m[4 * r + c] = *v as f32;
        }
        m[4 * r + 3] = -dot(*row, eye) as f32;
    }
    m
}

impl Camera {
    /// The game's camera from now on (`null`: none); a field left out keeps the last one's.
    pub fn set(&mut self, a: &J) {
        if a.is_null() {
            self.game = None;
            return;
        }
        let (eye, target, fov) = self.game.unwrap_or(([0.0, 2.0, 5.0], [0.0, 2.0, 0.0], FOV));
        let fov = match a.get("fov") {
            Some(J::Null) => FOV,
            Some(v) => v.as_f64().unwrap_or(fov),
            None => fov,
        };
        self.game = Some((vec3(a.get("position"), eye), vec3(a.get("target"), target), fov));
    }

    /// The game builds its view (after the mods' phase): the hooks told, and what they draw kept.
    pub fn build(&mut self) {
        let (ny, np) = game_core::camera::fake_take_nudge();
        let Some((mut eye, target, fov)) = self.game else {
            self.drawn = None;
            return;
        };
        if ny != 0.0 || np != 0.0 {
            self.nudges.push((ny, np));
            let rad = f64::from(ny).to_radians();
            let (s, c) = rad.sin_cos();
            let vx = eye[0] - target[0];
            let vz = eye[2] - target[2];
            eye[0] = target[0] + vx * c + vz * s;
            eye[2] = target[2] - vx * s + vz * c;
            self.game = Some((eye, target, fov));
        }
        let (e, t, overridden) = match game_core::camera::view_hook(eye, target) {
            Some((e, t)) => (e, t, true),
            None => (eye, target, false),
        };
        // (the game's lens: the mods' field-of-view factor on its angle, then an override's in its place)
        let game = fov.to_radians() as f32;
        let scaled = game_core::camera::lens::angle_at(game, game_core::camera::lens::scale());
        let degrees = |a: f32| f64::from(a).to_degrees();
        let angle = match game_core::camera::fov_hook(scaled.unwrap_or(game)) {
            Some(a) => degrees(a),
            None => scaled.map_or(fov, degrees),
        };
        game_core::camera::matrix_hook(&matrix(e, t));
        // (the game's lens is an f32 in radians: its degrees are given as that f32's shortest decimal, 20 and not
        //  19.999999 for a mod's 20)
        let angle = (angle as f32).to_string().parse().unwrap_or(angle);
        self.drawn = Some((e, t, angle, overridden));
    }

    /// `game.camera.view`: the view drawn, or null.
    pub fn view(&self) -> J {
        match self.drawn {
            Some((e, t, fov, overridden)) => {
                // (a rig's roll and lens, as the game's view and jitter sites put them on the picture)
                let lens = game_core::camera::lens_now().map_or(
                    J::Null,
                    |[z, x, y]| json!({ "zoom": z, "x": f64::from(x) / 2.0, "y": f64::from(y) / 2.0 }),
                );
                let roll = if overridden { game_core::camera::roll() } else { 0.0 };
                json!({ "position": point(e), "target": point(t), "fov": fov, "overridden": overridden, "roll": roll,
                        "lens": lens })
            }
            None => J::Null,
        }
    }

    /// `game.camera.nudges`: all nudges applied so far.
    pub fn nudges(&self) -> J {
        J::Array(self.nudges.iter().map(|&(y, p)| json!({ "yaw": y, "pitch": p })).collect())
    }
}
