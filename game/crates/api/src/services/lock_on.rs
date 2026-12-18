//! Link's lock-on kept from him (`player.blockLockOn`): the mods' blocks, each a handle, and the frame's step that has
//! the core hold his lock-on invalid while any stands (`game_core::player::hold_lock_on_block`, published by the main
//! thread after the update listeners, made by his own update). The blocks stand together: lock-on is the game's again
//! once the last is released.
//!
//! And the target each mod prefers (`player.preferTarget`): one actor a mod, published by the same step in the mods'
//! load order for the site where the game picks what Link locks on to (`game_core::player::prefer_target`).

use game_sites::MainThread;

use crate::bindings::{AttentionScoringOptions, HandleType, LockOnBlockApi, Permission, ReceiverOwnedMode};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::value::Handle;

use super::Services;
use super::slots::Slots;

/// The blocks a mod may hold at once.
pub(crate) const BLOCKS_PER_MOD: usize = 16;
/// The blocks held at once, every mod's together.
const BLOCKS: usize = 256;

/// The mods' blocks, preferred targets, attention directions, and attention scoring overrides.
pub(crate) struct LockOn {
    blocks: Slots<LiveKey>,
    prefers: Vec<Prefer>,
    attention_dirs: Vec<AttentionDir>,
    attention_scorings: Vec<AttentionScoreOverride>,
}

/// A mod's preferred target: the actor's handle, the game's serial for it when the mod named it (0 unread then), and
/// its live effect's key.
struct Prefer {
    owner: ModId,
    actor: Handle,
    serial: u32,
    live: LiveKey,
}

/// A mod's horizontal attention direction override (`player.setAttentionDirection`), in degrees.
struct AttentionDir {
    owner: ModId,
    yaw: f64,
    live: LiveKey,
}

/// A mod's custom attention scoring override (`player.setAttentionScoring`).
struct AttentionScoreOverride {
    owner: ModId,
    scoring: game_core::player::AttentionScoring,
    live: LiveKey,
}

impl Default for LockOn {
    fn default() -> Self {
        Self {
            blocks: Slots::new(HandleType::LockOnBlock, BLOCKS),
            prefers: Vec::new(),
            attention_dirs: Vec::new(),
            attention_scorings: Vec::new(),
        }
    }
}

impl Services {
    /// `player.blockLockOn`: a block of this mod's, standing until it is released or the mod stops.
    pub(crate) fn player_block_lock_on(&self, cx: &CallCx<'_>) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let (h, first) = {
            let mut s = self.actors.borrow_mut();
            let l = &mut s.lock_on;
            let held = l.blocks.count_of(&id);
            if held >= BLOCKS_PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod holds at most {BLOCKS_PER_MOD} lock-on blocks at once: release one first"
                )));
            }
            let first = held == 0;
            let h = l.blocks.insert(&id, LiveKey::default()).ok_or_else(|| {
                ApiError::limit(format!("{BLOCKS} lock-on blocks stand already (every mod's): release one first"))
            })?;
            (h, first)
        };
        let owner = id.clone();
        let live = self.live_add(main, &id, "a block of Link's lock-on (player.blockLockOn)".into(), move |s, _| {
            s.lock_on_drop(&owner, h);
        });
        if let Some(k) = self.actors.borrow_mut().lock_on.blocks.get_mut(&id, h) {
            *k = live;
        }
        if first {
            host_sys::log::info(&format!("mods: {id}: blocks Link's lock-on"));
        }
        Ok(h)
    }

    /// This mod's block `h` taken out: its live effect's key, if it was one of the mod's.
    fn lock_on_drop(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut s = self.actors.borrow_mut();
        let key = s.lock_on.blocks.remove(id, h)?;
        if s.lock_on.blocks.count_of(id) == 0 {
            host_sys::log::info(&format!("mods: {id}: lets go of Link's lock-on"));
        }
        Some(key)
    }

    /// Whether a block stands now: one that holds `state.write`, of a running mod or of its tests (`tests:<id>`, which
    /// block as their mod while it runs; their blocks go when they end, as a mod's go when it stops).
    fn lock_on_blocked(&self) -> bool {
        self.actors.borrow().lock_on.blocks.iter().any(|(_, owner, _)| {
            self.runs_id(owner.as_str().strip_prefix("tests:").unwrap_or(owner.as_str()))
                && self.holds_p(owner, Permission::StateWrite)
        })
    }

    /// `player.preferTarget` (`None`: `player.clearPreferredTarget`): this mod's preferred target from now, `None`
    /// none. It stands until the mod names another or clears it, or stops. False, and nothing changed, for an actor
    /// not in the list now or whose serial cannot be read (0): which actor it is could not be told at the pick.
    pub(crate) fn player_prefer_target(&self, cx: &CallCx<'_>, actor: Option<Handle>) -> ApiResult<bool> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        // (the actor's identity as the mod names it now: the list keeps an entry's handle when another actor comes to
        // be in its memory, and reads the new one's serial into it)
        let serial = match actor {
            None => 0,
            Some(a) => match game_core::actors::find(main, super::actors::game_handle(a)) {
                Some(found) if found.serial != 0 => found.serial,
                _ => return Ok(false),
            },
        };
        let had = {
            let mut s = self.actors.borrow_mut();
            let p = &mut s.lock_on.prefers;
            match (p.iter_mut().find(|x| x.owner == id), actor) {
                (Some(x), Some(a)) => {
                    (x.actor, x.serial) = (a, serial);
                    return Ok(true);
                }
                (Some(_), None) => p.iter().position(|x| x.owner == id).map(|i| p.remove(i)),
                (None, None) => return Ok(true),
                (None, Some(_)) => None,
            }
        };
        if let Some(x) = had {
            self.live_end(x.live);
            host_sys::log::info(&format!("mods: {id}: prefers no lock-on target"));
            return Ok(true);
        }
        let Some(a) = actor else { return Ok(true) };
        if self.actors.borrow().lock_on.prefers.len() >= game_core::player::PREFER_MAX {
            return Err(ApiError::limit(format!(
                "{} mods prefer a lock-on target already (every mod's): one must clear its own first",
                game_core::player::PREFER_MAX
            )));
        }
        let owner = id.clone();
        let live = self.live_add(main, &id, "a preferred lock-on target (player.preferTarget)".into(), move |s, _| {
            let mut a = s.actors.borrow_mut();
            a.lock_on.prefers.retain(|x| x.owner != owner);
        });
        self.actors.borrow_mut().lock_on.prefers.push(Prefer { owner: id.clone(), actor: a, serial, live });
        host_sys::log::info(&format!("mods: {id}: prefers a lock-on target"));
        Ok(true)
    }

    /// The actors the mods prefer now, in the mods' load order (a mod the load order does not name yet, after the
    /// rest): each one's still in the list, of a running mod that holds `state.write` (or of its tests); each by its
    /// address and the serial it had when the mod named it. One whose list entry holds another serial now is another
    /// actor in its memory (the list keeps the entry's handle), and is left out; so is one whose serial was not read
    /// when it was named (0): which actor it was cannot be told.
    fn lock_on_preferred(&self, main: &MainThread) -> Vec<game_core::actors::ActorRef> {
        let order = std::rc::Rc::clone(&self.load_order.borrow());
        let s = self.actors.borrow();
        let runner = |owner: &ModId| ModId::new(owner.as_str().strip_prefix("tests:").unwrap_or(owner.as_str()));
        let rank = |x: &Prefer| order.iter().position(|id| *id == runner(&x.owner)).unwrap_or(usize::MAX);
        let mut all: Vec<&Prefer> = s
            .lock_on
            .prefers
            .iter()
            .filter(|x| self.runs(&runner(&x.owner)) && self.holds_p(&x.owner, Permission::StateWrite))
            .collect();
        all.sort_by_key(|x| rank(x));
        all.iter()
            .filter_map(|x| {
                let a = game_core::actors::find(main, super::actors::game_handle(x.actor))?;
                (x.serial != 0 && (a.serial == 0 || a.serial == x.serial))
                    .then_some(game_core::actors::ActorRef { address: a.address, serial: x.serial })
            })
            .collect()
    }

    /// `player.setAttentionDirection` (`None`: `player.clearAttentionDirection`): horizontal yaw in degrees used by
    /// Link's attention cone and candidate priority. Updates in place when the mod already sets one.
    pub(crate) fn player_set_attention_direction(&self, cx: &CallCx<'_>, yaw: Option<f64>) -> ApiResult<()> {
        if let Some(y) = yaw
            && !y.is_finite()
        {
            return Err(ApiError::argument("attention direction yaw must be finite"));
        }
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let had = {
            let mut s = self.actors.borrow_mut();
            let dirs = &mut s.lock_on.attention_dirs;
            match (dirs.iter_mut().find(|x| x.owner == id), yaw) {
                (Some(x), Some(y)) => {
                    x.yaw = y;
                    return Ok(());
                }
                (Some(_), None) => dirs.iter().position(|x| x.owner == id).map(|i| dirs.remove(i)),
                (None, None) => return Ok(()),
                (None, Some(_)) => None,
            }
        };
        if let Some(x) = had {
            self.live_end(x.live);
            host_sys::log::info(&format!("mods: {id}: clears attention direction"));
            return Ok(());
        }
        let Some(y) = yaw else { return Ok(()) };
        if self.actors.borrow().lock_on.attention_dirs.len() >= game_core::player::ATTENTION_DIR_MAX {
            return Err(ApiError::limit(format!(
                "{} mods set an attention direction already (every mod's): one must clear its own first",
                game_core::player::ATTENTION_DIR_MAX
            )));
        }
        let owner = id.clone();
        let live =
            self.live_add(main, &id, "Link's attention direction (player.setAttentionDirection)".into(), move |s, _| {
                s.actors.borrow_mut().lock_on.attention_dirs.retain(|x| x.owner != owner);
            });
        self.actors.borrow_mut().lock_on.attention_dirs.push(AttentionDir { owner: id.clone(), yaw: y, live });
        host_sys::log::info(&format!("mods: {id}: sets attention direction"));
        Ok(())
    }

    /// Winning horizontal attention direction among running mods holding `state.write`, by load order.
    fn lock_on_attention_direction(&self) -> Option<f64> {
        let order = std::rc::Rc::clone(&self.load_order.borrow());
        let s = self.actors.borrow();
        let runner = |owner: &ModId| ModId::new(owner.as_str().strip_prefix("tests:").unwrap_or(owner.as_str()));
        let rank = |x: &AttentionDir| order.iter().position(|id| *id == runner(&x.owner)).unwrap_or(usize::MAX);
        s.lock_on
            .attention_dirs
            .iter()
            .filter(|x| self.runs(&runner(&x.owner)) && self.holds_p(&x.owner, Permission::StateWrite))
            .min_by_key(|x| rank(x))
            .map(|x| x.yaw)
    }

    /// `player.setAttentionScoring` (`None`: `player.clearAttentionScoring`): custom weights for candidate scoring.
    pub(crate) fn player_set_attention_scoring(
        &self,
        cx: &CallCx<'_>,
        opts: Option<&AttentionScoringOptions>,
    ) -> ApiResult<()> {
        let scoring = match opts {
            None => None,
            Some(o) => {
                let aw = o.angle_weight.unwrap_or(1.0);
                let dw = o.distance_weight.unwrap_or(1.0);
                let ma = o.max_angle.unwrap_or(180.0);
                let lw = o.line_weight.unwrap_or(0.0);
                let rs = o.range_scale.unwrap_or(1.0);
                let md = o.max_distance.unwrap_or(0.0);
                let npw = o.native_priority_weight.unwrap_or(1.0);
                let hs = o.hysteresis_scale.unwrap_or(1.0);
                let rom = match o.receiver_owned_mode.unwrap_or(ReceiverOwnedMode::Keep) {
                    ReceiverOwnedMode::Keep => game_core::player::ReceiverOwnedMode::Keep,
                    ReceiverOwnedMode::ExpandRange => game_core::player::ReceiverOwnedMode::ExpandRange,
                    ReceiverOwnedMode::Full => game_core::player::ReceiverOwnedMode::Full,
                };
                if !aw.is_finite() || !(0.0..=32.0).contains(&aw) {
                    return Err(ApiError::argument(format!("angleWeight must be finite in 0..=32, given {aw}")));
                }
                if !dw.is_finite() || !(0.0..=8.0).contains(&dw) {
                    return Err(ApiError::argument(format!("distanceWeight must be finite in 0..=8, given {dw}")));
                }
                if !ma.is_finite() || !(5.0..=180.0).contains(&ma) {
                    return Err(ApiError::argument(format!("maxAngle must be finite in 5..=180, given {ma}")));
                }
                if !lw.is_finite() || !(0.0..=4.0).contains(&lw) {
                    return Err(ApiError::argument(format!("lineWeight must be finite in 0..=4, given {lw}")));
                }
                if !rs.is_finite() || !(0.25..=4.0).contains(&rs) {
                    return Err(ApiError::argument(format!("rangeScale must be finite in 0.25..=4, given {rs}")));
                }
                if !md.is_finite() || !(0.0..=60.0).contains(&md) {
                    return Err(ApiError::argument(format!("maxDistance must be finite in 0..=60, given {md}")));
                }
                if !npw.is_finite() || !(0.0..=1.0).contains(&npw) {
                    return Err(ApiError::argument(format!(
                        "nativePriorityWeight must be finite in 0..=1, given {npw}"
                    )));
                }
                if !hs.is_finite() || !(0.0..=1.0).contains(&hs) {
                    return Err(ApiError::argument(format!("hysteresisScale must be finite in 0..=1, given {hs}")));
                }
                Some(game_core::player::AttentionScoring {
                    angle_weight: aw as f32,
                    distance_weight: dw as f32,
                    max_angle: ma as f32,
                    line_weight: lw as f32,
                    range_scale: rs as f32,
                    max_distance: md as f32,
                    native_priority_weight: npw as f32,
                    hysteresis_scale: hs as f32,
                    receiver_owned_mode: rom,
                })
            }
        };
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let had = {
            let mut s = self.actors.borrow_mut();
            let list = &mut s.lock_on.attention_scorings;
            match (list.iter_mut().find(|x| x.owner == id), scoring) {
                (Some(x), Some(sc)) => {
                    x.scoring = sc;
                    return Ok(());
                }
                (Some(_), None) => list.iter().position(|x| x.owner == id).map(|i| list.remove(i)),
                (None, None) => return Ok(()),
                (None, Some(_)) => None,
            }
        };
        if let Some(x) = had {
            self.live_end(x.live);
            host_sys::log::info(&format!("mods: {id}: clears attention scoring"));
            return Ok(());
        }
        let Some(sc) = scoring else { return Ok(()) };
        if self.actors.borrow().lock_on.attention_scorings.len() >= game_core::player::ATTENTION_SCORING_MAX {
            return Err(ApiError::limit(format!(
                "{} mods set attention scoring already (every mod's): one must clear its own first",
                game_core::player::ATTENTION_SCORING_MAX
            )));
        }
        let owner = id.clone();
        let live =
            self.live_add(main, &id, "Link's attention scoring (player.setAttentionScoring)".into(), move |s, _| {
                s.actors.borrow_mut().lock_on.attention_scorings.retain(|x| x.owner != owner);
            });
        self.actors.borrow_mut().lock_on.attention_scorings.push(AttentionScoreOverride {
            owner: id.clone(),
            scoring: sc,
            live,
        });
        host_sys::log::info(&format!("mods: {id}: sets attention scoring"));
        Ok(())
    }

    /// Winning attention scoring weights among running mods holding `state.write`, by load order.
    fn lock_on_attention_scoring(&self) -> Option<game_core::player::AttentionScoring> {
        let order = std::rc::Rc::clone(&self.load_order.borrow());
        let s = self.actors.borrow();
        let runner = |owner: &ModId| ModId::new(owner.as_str().strip_prefix("tests:").unwrap_or(owner.as_str()));
        let rank =
            |x: &AttentionScoreOverride| order.iter().position(|id| *id == runner(&x.owner)).unwrap_or(usize::MAX);
        s.lock_on
            .attention_scorings
            .iter()
            .filter(|x| self.runs(&runner(&x.owner)) && self.holds_p(&x.owner, Permission::StateWrite))
            .min_by_key(|x| rank(x))
            .map(|x| x.scoring)
    }

    /// The frame's step, after every update listener and the journal's undos: whether a block stands published for
    /// Link's update, which holds his lock-on invalid from his next one and gives it back once the last ends; the
    /// mods' preferred targets; and the winning attention direction + scoring weights published.
    pub(crate) fn lock_on_step(&mut self, main: &MainThread) {
        let held = self.lock_on_blocked();
        let preferred = self.lock_on_preferred(main);
        let attention_dir = self.lock_on_attention_direction();
        let attention_score = self.lock_on_attention_scoring();
        game_core::player::hold_lock_on_block(main, held);
        game_core::player::prefer_target(main, &preferred);
        game_core::player::set_attention_direction(main, attention_dir);
        game_core::player::set_attention_scoring(main, attention_score);
    }
}

impl LockOnBlockApi for Services {
    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        if let Some(k) = self.lock_on_drop(cx.mod_id, this) {
            self.live_end(k);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::PlayerApi;
    use crate::call::TestHost;
    use crate::disk::MemDisk;
    use crate::error::ErrorClass;
    use crate::manifest::{Reader, parse};
    use crate::perms::Grants;
    use std::sync::Arc;

    #[test]
    fn attention_direction_respects_load_order_validation_and_stop_cleanup() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let a = ModId::new("me/a");
        let b = ModId::new("me/b");
        for id in [&a, &b] {
            let json = format!(
                "{{\"id\":\"{id}\",\"name\":\"M\",\"version\":\"1.0.0\",\"multiplayer\":\"all\",\"permissions\":[\"state.write\"]}}"
            );
            let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            s.mod_starting(&main, id, &m, &Grants::from_names(["state.write"]), true);
        }
        *s.load_order.borrow_mut() = std::rc::Rc::new(vec![a.clone(), b.clone()]);
        let mut h = TestHost::default();

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut cx = CallCx::on_main(&main, &a, &mut h);
            let err = PlayerApi::set_attention_direction(&s, &mut cx, bad).unwrap_err();
            assert_eq!(err.class, ErrorClass::Argument);
        }

        {
            let mut cx = CallCx::on_main(&main, &b, &mut h);
            PlayerApi::set_attention_direction(&s, &mut cx, 45.0).unwrap();
        }
        assert_eq!(s.lock_on_attention_direction(), Some(45.0));

        {
            let mut cx = CallCx::on_main(&main, &a, &mut h);
            PlayerApi::set_attention_direction(&s, &mut cx, -90.0).unwrap();
            PlayerApi::set_attention_direction(&s, &mut cx, -30.0).unwrap();
        }
        assert_eq!(s.lock_on_attention_direction(), Some(-30.0));
        assert_eq!(s.actors.borrow().lock_on.attention_dirs.len(), 2);

        s.perms.borrow_mut().started(a.as_str(), Grants::default());
        assert_eq!(s.lock_on_attention_direction(), Some(45.0));

        s.mod_stopped(&main, &a);
        assert_eq!(s.actors.borrow().lock_on.attention_dirs.len(), 1);
        s.mod_stopped(&main, &b);
        s.lock_on_step(&main);
        assert_eq!(s.lock_on_attention_direction(), None);
        assert_eq!(game_core::player::attention_direction(), None);
    }

    #[test]
    fn attention_scoring_respects_load_order_validation_and_stop_cleanup() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let a = ModId::new("me/a");
        let b = ModId::new("me/b");
        for id in [&a, &b] {
            let json = format!(
                "{{\"id\":\"{id}\",\"name\":\"M\",\"version\":\"1.0.0\",\"multiplayer\":\"all\",\"permissions\":[\"state.write\"]}}"
            );
            let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            s.mod_starting(&main, id, &m, &Grants::from_names(["state.write"]), true);
        }
        *s.load_order.borrow_mut() = std::rc::Rc::new(vec![a.clone(), b.clone()]);
        let mut h = TestHost::default();

        for bad in [
            AttentionScoringOptions { angle_weight: Some(-1.0), ..Default::default() },
            AttentionScoringOptions { distance_weight: Some(9.0), ..Default::default() },
            AttentionScoringOptions { max_angle: Some(4.0), ..Default::default() },
            AttentionScoringOptions { line_weight: Some(5.0), ..Default::default() },
            AttentionScoringOptions { range_scale: Some(10.0), ..Default::default() },
            AttentionScoringOptions { native_priority_weight: Some(1.5), ..Default::default() },
            AttentionScoringOptions { hysteresis_scale: Some(-0.1), ..Default::default() },
        ] {
            let mut cx = CallCx::on_main(&main, &a, &mut h);
            let err = PlayerApi::set_attention_scoring(&s, &mut cx, &bad).unwrap_err();
            assert_eq!(err.class, ErrorClass::Argument);
        }

        {
            let mut cx = CallCx::on_main(&main, &b, &mut h);
            PlayerApi::set_attention_scoring(
                &s,
                &mut cx,
                &AttentionScoringOptions {
                    angle_weight: Some(2.5),
                    distance_weight: Some(0.5),
                    max_angle: Some(90.0),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        assert_eq!(
            s.lock_on_attention_scoring(),
            Some(game_core::player::AttentionScoring {
                angle_weight: 2.5,
                distance_weight: 0.5,
                max_angle: 90.0,
                ..game_core::player::AttentionScoring::default()
            })
        );

        {
            let mut cx = CallCx::on_main(&main, &a, &mut h);
            PlayerApi::set_attention_scoring(
                &s,
                &mut cx,
                &AttentionScoringOptions {
                    angle_weight: Some(0.25),
                    distance_weight: Some(0.75),
                    max_angle: Some(65.0),
                    line_weight: Some(0.45),
                    range_scale: Some(2.0),
                    max_distance: Some(20.0),
                    native_priority_weight: Some(0.25),
                    hysteresis_scale: Some(0.35),
                    receiver_owned_mode: Some(ReceiverOwnedMode::ExpandRange),
                },
            )
            .unwrap();
        }
        assert_eq!(
            s.lock_on_attention_scoring(),
            Some(game_core::player::AttentionScoring {
                angle_weight: 0.25,
                distance_weight: 0.75,
                max_angle: 65.0,
                line_weight: 0.45,
                range_scale: 2.0,
                max_distance: 20.0,
                native_priority_weight: 0.25,
                hysteresis_scale: 0.35,
                receiver_owned_mode: game_core::player::ReceiverOwnedMode::ExpandRange,
            })
        );

        s.mod_stopped(&main, &a);
        assert_eq!(
            s.lock_on_attention_scoring(),
            Some(game_core::player::AttentionScoring {
                angle_weight: 2.5,
                distance_weight: 0.5,
                max_angle: 90.0,
                ..game_core::player::AttentionScoring::default()
            })
        );
        s.mod_stopped(&main, &b);
        s.lock_on_step(&main);
        assert_eq!(s.lock_on_attention_scoring(), None);
        assert_eq!(game_core::player::attention_scoring(), None);
    }
}
