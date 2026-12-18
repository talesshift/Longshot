//! Camera centering at the hook site `camera.followYaw` (this mod's `sites.toml`).
//!
//! The player camera's update, in its state 3 (the follow camera), derives a heading from Link's movement and eases
//! the yaw toward it. The site is a jump before that block's first instruction: a non-zero answer skips it, to the
//! join of the other yaw paths, with x25 set to its parameter base (x26) as the skipped path leaves it. The stick's
//! state 4, the explicit recenter of state 2, the authored overrides, the pitch and the collision all stay.
//!
//! It is an outcome site, so no handler may be set there at run time: its engine callback
//! ([`on_camera_follow_yaw`], in [`ENGINE_CALLBACKS`]) is installed by `longshot-game` at start, beside the core's,
//! and reads [`DISABLED`], which the mod sets from its setting while it runs.

use std::sync::atomic::{AtomicBool, Ordering};

use game_sites::{SiteCx, SiteFn};
use guest::GuestCtx;

use crate::layout;

/// Whether the movement yaw is skipped: the setting's value while the mod runs; off (the game as shipped) otherwise.
/// Set on the main thread; the site reads it with one relaxed load at each hit.
pub static DISABLED: AtomicBool = AtomicBool::new(false);

/// The mod's engine callbacks, by site: installed by `longshot-game` at start (an outcome site takes no handler at
/// run time), whether the mod runs or not; [`DISABLED`] says whether it does anything.
pub const ENGINE_CALLBACKS: &[(&str, SiteFn)] = &[("camera.followYaw", on_camera_follow_yaw)];

/// `camera.followYaw`'s logic: with `disabled`, x25 is its parameter base again and the jump is taken (1); else the
/// game's own path runs (0) and nothing is touched.
pub fn follow_yaw(g: &mut GuestCtx<'_>, disabled: bool) -> i32 {
    if !disabled {
        return 0;
    }
    let base = g.x(layout::FROM_REG);
    g.set_x(layout::BASE_REG, base);
    1
}

/// `camera.followYaw`'s engine callback, installed at start (an outcome site).
pub fn on_camera_follow_yaw(cx: &mut SiteCx<'_, '_>) -> i32 {
    follow_yaw(cx.guest(), DISABLED.load(Ordering::Relaxed) || game_core::camera::mod_suppress_auto_center())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skip_keeps_the_base() {
        let mut raw = guest::Ctx::zeroed();
        raw.x[26] = 0x8000_1000;
        let mut g = GuestCtx::new(&mut raw);
        assert_eq!(follow_yaw(&mut g, false), 0, "off: the game's own path");
        assert_eq!(g.x(25), 0, "off: untouched");
        assert_eq!(follow_yaw(&mut g, true), 1, "on: the jump taken");
        assert_eq!(g.x(25), 0x8000_1000, "x25 is the base, as the skipped path leaves it");
    }

    #[test]
    fn its_engine_site_is_an_outcome_site() {
        for (site, _) in ENGINE_CALLBACKS {
            let id = game_sites::SiteId::by_name(site).expect("in the site tables");
            assert!(id.is_outcome(), "{site}: an engine callback alone answers there");
        }
    }
}
