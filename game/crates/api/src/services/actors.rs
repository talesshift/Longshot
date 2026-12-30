//! `longshot/actors` (actors.c, attach.c, spawn.c): the game's live actors through game-core's actor list, their events,
//! the writes made at each actor's next update, lighting bombs, attaching one actor to another's bone, the mods'
//! answers to the game's behaviour queries, spawning and despawning; posing and holding actors (poses.rs); animations
//! and faces (animations.rs).
//!
//! While a running mod holds `actors.read` (or the service needs the list: a spawn waiting for its key, an attachment,
//! an answer hook), the list is watched and polled after the items' events: `removed`, `spawned`, `died`, then
//! `lifted`, `thrown`, `dropped`, then the frame's hits (`damaged`). With nothing of the kind nothing is read.
//!
//! An actor's handle is the list's (slot, generation): an actor that is gone stays stale. Its key is the same as text,
//! `"<slot>.<generation>"`. A list query's answer is kept for the frame by its fields, so a second call is a lookup
//! (`CallCx::result_key` lets the engine keep the array it made).
//!
//! Writes, lights and despawns are checked at the call and handed to the game after `update`; a stopped mod's queued
//! ones are dropped. Attachments, spawned actors and answer hooks are live effects in the journal.

use std::collections::BTreeMap;

use game_sites::MainThread;

use crate::bindings::{
    ActorDamage, ActorEvent, ActorGuard, ActorInfo, ActorLiftEvent, ActorQuery, ActorSpawn, ActorsApi, AnimPlayOptions,
    AnimRateOptions, AnimSlots, AnimationRule, AnimationRuleOptions, AnimationSlot, AnswerFilter, AttachMode,
    AttachOptions, BehaviourQuery, BonePose, BoneState, DamageSourceKind, DamageType, DespawnOptions, DropKind,
    EventId, Gait, GameMode, GuardReaction, HandleType, LiftState, MaterialState, Permission, PlayerAttention,
    PositionOptions, Rotation, Vec3,
};
use crate::call::{CallCx, ModId, Promise};
use crate::error::{ApiError, ApiResult, ErrorClass};
use crate::journal::{LiveKey, Write};
use crate::script::ScriptHost;
use crate::value::{CallbackId, Handle, Json, ToValue, Value};

use game_core::actors::{Actor, ActorWrite, Hit, WriteTarget};
use game_core::sounds::Found;

use super::Services;

/// List answers kept a frame.
pub const QUERIES: usize = 16;
/// Writes one mod queues a frame.
pub const WRITES_PER_MOD: usize = 64;
/// Sounds one mod plays (`playSound`) in [`SOUND_WINDOW_NS`].
pub const SOUNDS_A_SECOND: usize = 8;
/// The window [`SOUNDS_A_SECOND`] counts in: a second.
pub const SOUND_WINDOW_NS: i64 = 1_000_000_000;
/// Metres from the origin a position may be, on each axis.
pub const POSITION_LIMIT: f64 = 1e6;
/// Degrees an angle may be.
pub const ANGLE_LIMIT: f64 = 3600.0;
/// Metres a second a velocity may be, on each axis.
pub const VELOCITY_LIMIT: f64 = 100.0;
/// A mod's actors attached at once.
pub const ATTACH_PER_MOD: usize = 16;
/// Metres from the bone an offset may be, on each axis.
pub const OFFSET_LIMIT: f64 = 1000.0;
/// A mod's answer hooks at once.
pub const HOOKS_PER_MOD: usize = 16;
/// Every mod's together.
pub const HOOKS_MAX: usize = 128;
/// Actors a hook is asked about a frame.
pub const ANSWER_ACTORS: usize = 32;
/// Actors one query's answers hold a frame, every hook's together (the game's table,
/// [`game_core::queries::ANSWERS_MAX`]): room for every hook answering all its actors, so none goes unasked.
pub const ANSWERS_A_QUERY: usize = game_core::queries::ANSWERS_MAX;
const _: () = assert!(HOOKS_MAX * ANSWER_ACTORS <= ANSWERS_A_QUERY, "the answer table holds every hook's answers");
/// A mod's actors spawned or waiting at once.
pub const SPAWN_PER_MOD: usize = 64;
/// Spawns a mod asks for ...
pub const SPAWN_RATE: usize = 32;
/// ... in this many frames.
pub const SPAWN_RATE_FRAMES: i64 = 60;
/// Frames a made actor may go unlisted before it is removed and its Promise settles null.
pub const SPAWN_LIST_FRAMES: i64 = 120;
const TOLD_MAX: u32 = 32;
const TEXT_CAP: usize = 64;

pub(crate) fn handle_of(a: &Actor) -> Handle {
    Handle { ty: HandleType::Actor as u16, id: a.handle.id, generation: a.handle.generation }
}

pub(super) fn game_handle(h: Handle) -> game_core::actors::Handle {
    game_core::actors::Handle { id: h.id, generation: h.generation }
}

/// An actor's key: its handle as text.
pub(crate) fn key_of(a: &Actor) -> String {
    format!("{}.{}", a.handle.id, a.handle.generation)
}

/// Whether a running mod listens to an event the actors' list tells.
fn list_heard(scripts: &dyn ScriptHost) -> bool {
    [
        EventId::ActorsSpawned,
        EventId::ActorsRemoved,
        EventId::ActorsDied,
        EventId::ActorsLifted,
        EventId::ActorsThrown,
        EventId::ActorsDropped,
    ]
    .iter()
    .any(|&ev| scripts.listened(ev as u16))
}

fn v3f(v: [f32; 3]) -> Vec3 {
    Vec3 { x: f64::from(v[0]), y: f64::from(v[1]), z: f64::from(v[2]) }
}

fn lift_state(l: game_core::actors::Lift) -> LiftState {
    use game_core::actors::Lift as L;
    match l {
        L::Free => LiftState::Free,
        L::Lifting => LiftState::Lifting,
        L::Carried => LiftState::Carried,
        L::Thrown => LiftState::Thrown,
        L::Fell => LiftState::Fell,
        L::PuttingDown => LiftState::PuttingDown,
        L::PutDown => LiftState::PutDown,
        L::PuttingAway => LiftState::PuttingAway,
        L::PutAway => LiftState::PutAway,
    }
}

fn finite_within(v: f64, limit: f64) -> bool {
    v.is_finite() && v.abs() <= limit
}

struct Queued {
    owner: ModId,
    /// The permission the write needs when it is made: `actors.write`, or `state.write` for Link's own.
    perm: Permission,
    /// The test runner's run whose setup queued it ([`crate::perms::Perms::setup_run`]): made with the setup's grants
    /// too, while that run goes on. `None` for a mod's write, and for one a test's own code queued.
    setup: Option<u64>,
    /// The address of the actor it is to, however its target names it (`None`: not listed): writes to one actor are
    /// made in the order they were queued.
    at: Option<u64>,
    w: ActorWrite,
}

struct Attachment {
    owner: ModId,
    slot: usize,
    child: Handle,
    parent: Handle,
    ending: bool,
    what: String,
    live: LiveKey,
}

struct Hook {
    owner: ModId,
    cb: CallbackId,
    query: game_core::queries::Query,
    filter: AnswerFilter,
    live: LiveKey,
}

struct Spawned {
    owner: Option<ModId>,
    slot: usize,
    promise: Option<Promise>,
    made_frame: Option<i64>,
    key: Option<String>,
    removing: bool,
    live: LiveKey,
}

/// One mod's defeat of Link while it is not taken: whose, its hits' tag in the core's table (its own: taken back when
/// its mod stops, without touching another's), the Link it was asked for (his actor's address: another Link, a new
/// session or map, ends it), the frames to its next hit, and the hits made.
pub(crate) struct PlayerKill {
    owner: ModId,
    tag: u32,
    link: u64,
    wait: u32,
    hits: u32,
    /// Whose setup asked for it, as [`Queued::setup`]: its later hits are made as its first was.
    setup: Option<u64>,
}

/// Frames between the hits of `player.kill`, and the most hits it makes.
pub(crate) const PLAYER_KILL_EVERY: u32 = 10;
pub(crate) const PLAYER_KILL_HITS: u32 = 12;

/// What a pending `player.kill` does this frame: Link's actor now (None while the game shows none: a pause, a menu, a
/// load) and his life, whether the game is in play, whether it is at the title, and the hold. `Some(true)`: hit again
/// (the caller counts the hit only if it queues it); `Some(false)`: wait; None: done (he fell, another Link replaced
/// him, the game went back to the title, or the hits ran out).
pub(crate) fn player_kill_next(
    link: Option<u64>,
    life: Option<i32>,
    play: bool,
    title: bool,
    k: &mut PlayerKill,
) -> Option<bool> {
    if title {
        return None;
    }
    // (no Link now is not the end: a pause or a menu hides him; another one is a new session or map)
    let Some(link) = link else { return Some(false) };
    if link != k.link {
        return None;
    }
    match life {
        Some(l) if l < 1 => return None,
        None => return Some(false),
        _ => {}
    }
    k.wait = k.wait.saturating_sub(1);
    if k.wait > 0 || !play {
        // (outside play the hit waits, as the game takes none then)
        return Some(false);
    }
    if k.hits >= PLAYER_KILL_HITS {
        return None;
    }
    Some(true)
}

/// The deadly hit of `player.kill` on Link's actor: the most a hit may be, from himself (by his address: the core
/// takes it only for Link, alive), tagged with its defeat's tag.
fn player_kill_write(link: u64, tag: u32) -> ActorWrite {
    let mut w = ActorWrite::new(WriteTarget::Address(link));
    w.damage =
        Some(Hit { amount: game_core::layout::actors::DAMAGE_MAX, source: game_core::actors::Handle::default() });
    w.tag = tag;
    w
}

/// The address of the actor a write is to, `None` for one no longer listed: Link is written by his address
/// (`player.setPosition`) and by his handle in the list (`actors.setPosition`).
fn written_actor(main: &MainThread, target: WriteTarget) -> Option<u64> {
    match target {
        WriteTarget::Listed(h) => game_core::actors::find(main, h).map(|a| a.address),
        WriteTarget::Address(at) => Some(at),
    }
}

/// The actors service's state.
#[derive(Default)]
pub(crate) struct ActorsService {
    pub(super) snapshots: Vec<ActorInfo>,
    snap_frame: i64,
    snap_poll: u64,
    polls: u64,
    pub(super) answers: Vec<(ActorQuery, u64, Vec<ActorInfo>)>,
    answer_no: u64,
    queued: Vec<Queued>,
    /// Link's defeat asked for (`player.kill`), each mod's own, given again until his life is 0.
    pending_kills: Vec<PlayerKill>,
    /// The last defeat's tag (each a new one, never 0).
    kill_tag: u32,
    /// The tags of the stopped mods' defeats: their hits still waiting in the core's table are taken back at the next
    /// step (only theirs: another mod's hits on Link stay).
    cancel_kills: Vec<u32>,
    lights: Vec<(ModId, Handle)>,
    attachments: Vec<Attachment>,
    attach_told: u32,
    hooks: Vec<Hook>,
    answering: bool,
    answer_lines: u32,
    spawned: Vec<Spawned>,
    spawn_asked: BTreeMap<ModId, Vec<i64>>,
    /// When each mod's sounds were queued (`playSound`), in the last [`SOUND_WINDOW_NS`].
    sound_asked: BTreeMap<ModId, Vec<i64>>,
    despawned: Vec<(ModId, u64, u32)>,
    told_writes: bool,
    told_despawn: bool,
    pub(crate) posings: Vec<super::poses::Posing>,
    pub(crate) holdings: Vec<super::poses::Holding>,
    pub(crate) directings: Vec<super::direct::Directing>,
    pub(crate) hidings: Vec<super::materials::Hiding>,
    pub(crate) anims: super::animations::Anims,
    /// Link's speed rates held (`player.setSpeedRate`): each mod's own, at most one on every path and one for each
    /// gait a mod, multiplied together into the core's ([`Services::speed_rates_publish`]).
    speed_holds: Vec<SpeedHold>,
    /// Link's lock-on blocked (`player.blockLockOn`): every mod's blocks.
    pub(crate) lock_on: super::lock_on::LockOn,
    /// Link's roll asked for, and the rates of his rolls (`player.roll`, `player.setRollRate`).
    pub(crate) rolls: super::roll::Rolls,
}

/// A mod's hold on one of Link's speed rates (`player.setSpeedRate`): on every path (`gait` none) or for one gait.
struct SpeedHold {
    owner: ModId,
    gait: Option<Gait>,
    rate: f32,
    live: LiveKey,
}

/// The feature a mod requires to have Link's gait classed (`player.state().gait`), beside holding a rate for a gait.
const GAIT_FEATURE: &str = "player.state.gait";

/// A speed rate's gait in the log and the live effect's name: `" while he runs"`, or nothing for every path.
fn of_gait(gait: Option<Gait>) -> &'static str {
    match gait {
        None => "",
        Some(Gait::Walk) => " while he walks",
        Some(Gait::Run) => " while he runs",
        Some(Gait::Sprint) => " while he sprints",
    }
}

/// What a poll saw, gathered so the events fire with no borrow held.
#[derive(Default)]
struct Seen {
    out: Vec<(EventId, Actor, Option<DropKind>)>,
}

impl game_core::actors::ActorsSink for Seen {
    fn spawned(&mut self, a: &Actor) {
        self.out.push((EventId::ActorsSpawned, a.clone(), None));
    }
    fn removed(&mut self, a: &Actor) {
        self.out.push((EventId::ActorsRemoved, a.clone(), None));
    }
    fn died(&mut self, a: &Actor) {
        self.out.push((EventId::ActorsDied, a.clone(), None));
    }
    fn lifted(&mut self, a: &Actor) {
        self.out.push((EventId::ActorsLifted, a.clone(), None));
    }
    fn thrown(&mut self, a: &Actor) {
        self.out.push((EventId::ActorsThrown, a.clone(), None));
    }
    fn dropped(&mut self, a: &Actor, fell: bool) {
        self.out.push((EventId::ActorsDropped, a.clone(), Some(if fell { DropKind::Fell } else { DropKind::Put })));
    }
}

fn query_matches(a: &ActorInfo, q: &ActorQuery) -> bool {
    q.r#type.as_ref().is_none_or(|t| &a.r#type == t)
        && q.type_prefix.as_ref().is_none_or(|p| a.r#type.starts_with(p.as_str()))
        && q.file.as_ref().is_none_or(|f| &a.file == f)
        && q.key.as_ref().is_none_or(|k| &a.key == k)
        && q.near.as_ref().is_none_or(|n| match (&a.position, &n.position, n.within) {
            (Some(p), Some(c), Some(w)) => dist2(p, c) <= w * w,
            _ => false,
        })
}

fn dist2(p: &Vec3, c: &crate::bindings::ActorPoint) -> f64 {
    let (x, y, z) = (p.x - c.x.unwrap_or(0.0), p.y - c.y.unwrap_or(0.0), p.z - c.z.unwrap_or(0.0));
    x * x + y * y + z * z
}

impl Services {
    fn actor_info(&self, main: &MainThread, a: &Actor) -> ActorInfo {
        let by = |r: Option<game_core::actors::ActorRef>| {
            r.and_then(|r| game_core::actors::by_address(main, r.address, r.serial)).map(|t| handle_of(&t))
        };
        ActorInfo {
            actor: handle_of(a),
            key: key_of(a),
            r#type: a.type_name.clone(),
            file: a.file.clone(),
            position: a.pos.map(v3f),
            life: a.life.map(i64::from),
            max_life: a.max_life.map(i64::from),
            rotation: a.rot.as_ref().and_then(game_core::actors::rotation_to_angles).map(|g| Rotation {
                yaw: g.yaw,
                pitch: g.pitch,
                roll: g.roll,
            }),
            scale: a.scale.map(v3f),
            velocity: a.vel.map(v3f),
            speed: a.vel.map(|v| v.iter().map(|c| f64::from(*c).powi(2)).sum::<f64>().sqrt()),
            on_ground: a.on_ground,
            visible: a.shown,
            lift: a.lift.map(lift_state),
            target: by(a.target),
            behaviour: a.behaviour.map(|b| b.name.to_owned()),
            directed_by: self.directed_by(handle_of(a)),
            frame: self.frame_no(),
        }
    }

    /// Link's own actor (`player.actor`): the list's snapshot of him while he is present (null while he is not, or the
    /// list does not have him yet: his first frame after a load).
    pub(crate) fn player_actor(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<ActorInfo>> {
        let main = cx.main()?;
        Ok(game_core::player::actor()
            .and_then(|link| game_core::actors::by_address(main, link, 0))
            .map(|a| self.actor_info(main, &a)))
    }

    /// What Link is locked on to (`player.target`): the attention system's lock-on, the list's snapshot of it (null
    /// for an actor the list does not have).
    pub(crate) fn player_target(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<ActorInfo>> {
        let main = cx.main()?;
        Ok(game_core::player::target()
            .and_then(|r| game_core::actors::by_address(main, r.address, r.serial))
            .map(|a| self.actor_info(main, &a)))
    }

    /// What Navi attends to (`player.attention`): her attention link's actor, the list's snapshot of it (null for an
    /// actor the list does not have), and the game's kind for it.
    pub(crate) fn player_attention(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<PlayerAttention>> {
        let main = cx.main()?;
        Ok(game_core::player::attention().and_then(|at| {
            let a = game_core::actors::by_address(main, at.target.address, at.target.serial)?;
            Some(PlayerAttention {
                frame: self.frame_no(),
                target: self.actor_info(main, &a),
                kind: i64::from(at.kind),
            })
        }))
    }

    /// Link's live Z-targeting candidate actors (`player.attentionCandidates`), in priority order.
    pub(crate) fn player_attention_candidates(&self, cx: &mut CallCx<'_>) -> ApiResult<Vec<ActorInfo>> {
        let main = cx.main()?;
        Ok(game_core::player::attention_candidates()
            .into_iter()
            .filter_map(|r| game_core::actors::by_address(main, r.address, r.serial))
            .map(|a| self.actor_info(main, &a))
            .collect())
    }

    fn lift_event(&self, main: &MainThread, a: &Actor) -> ActorLiftEvent {
        let lifter =
            a.lifter.and_then(|r| game_core::actors::by_address(main, r.address, r.serial)).map(|t| handle_of(&t));
        ActorLiftEvent {
            actor: handle_of(a),
            key: key_of(a),
            r#type: a.type_name.clone(),
            file: a.file.clone(),
            lift: lift_state(a.lift.unwrap_or_default()),
            velocity: None,
            how: None,
            lifter,
            position: a.pos.map(v3f),
            frame: self.frame_no(),
        }
    }

    /// The frame's snapshots of every listed actor, made once (or again after a poll).
    fn snapshots(&self, main: &MainThread) {
        let frame = self.frame_no();
        {
            let s = self.actors.borrow();
            if s.snap_frame == frame && s.snap_poll == s.polls && frame != 0 {
                return;
            }
        }
        let n = game_core::actors::count(main);
        let infos: Vec<ActorInfo> =
            (0..n).filter_map(|i| game_core::actors::at(main, i)).map(|a| self.actor_info(main, &a)).collect();
        let mut s = self.actors.borrow_mut();
        s.snapshots = infos;
        s.snap_frame = frame;
        s.snap_poll = s.polls;
        s.answers.clear();
    }

    /// Link's life written by `player.set` or `game.flags.set`: the same value to his life component, at his next
    /// update (the flag alone does not hold: the game copies his component into it each frame). `setup`: the flag's
    /// write's ([`Queued::setup`]).
    pub(crate) fn actor_player_life(&self, main: &MainThread, id: &ModId, setup: Option<u64>, life: i64) -> bool {
        let Some(link) = game_core::player::actor() else { return false };
        if !self.actor_player_life_ready(main, id, 1) {
            return false;
        }
        let mut w = ActorWrite::new(WriteTarget::Address(link));
        w.life = Some(life.clamp(0, i64::from(i32::MAX)) as i32);
        let perm = Permission::StateWrite;
        self.actors.borrow_mut().queued.push(Queued { owner: id.clone(), perm, setup, at: Some(link), w });
        true
    }

    /// Whether `writes` writes of Link's (his life, [`Self::actor_player_life`], or his defeat, [`Self::kill_link`])
    /// can be queued for him by `id` now: he is there, the build writes life, and the frame's queue, the mod's part of
    /// it and the game's table of writes waiting for their actors all have room for them. A write of the flag alone the
    /// game would copy back over.
    pub(crate) fn actor_player_life_ready(&self, main: &MainThread, id: &ModId, writes: usize) -> bool {
        let s = self.actors.borrow();
        let mine = s.queued.iter().filter(|q| &q.owner == id).count();
        let all = s.queued.len() + writes;
        game_core::player::actor().is_some()
            && game_core::actors::features().contains(game_core::actors::Features::LIFE)
            && mine + writes <= WRITES_PER_MOD
            && all <= game_core::actors::WRITES_MAX / 2
            && all <= game_core::actors::writes_room(main)
    }

    /// `player.setPosition`: Link moved by his character controller at his next update, or set there by his own direct
    /// set (`exact`).
    pub(crate) fn actor_write_position(&self, cx: &CallCx<'_>, link: u64, p: &Vec3, exact: bool) -> ApiResult<bool> {
        let main = cx.main()?;
        if ![p.x, p.y, p.z].iter().all(|v| finite_within(*v, POSITION_LIMIT)) {
            return Err(ApiError::argument(format!(
                "a position is finite and within {POSITION_LIMIT:.0} m of the origin on each axis"
            )));
        }
        if self.game_mode() != GameMode::Play
            || !game_core::actors::features().contains(game_core::actors::Features::WRITE_POS)
            || (exact && !game_core::actors::features().contains(game_core::actors::Features::WRITE_POS_EXACT))
            || game_core::actors::controller(link).is_none()
        {
            return Ok(false);
        }
        let mut w = ActorWrite::new(WriteTarget::Address(link));
        w.pos = Some([p.x as f32, p.y as f32, p.z as f32]);
        w.exact = exact;
        self.queue_write(main, cx.mod_id, Permission::StateWrite, w)
    }

    /// `player.kill`: Link's own defeat, a deadly hit from himself through the game's damage path, queued for his next
    /// update and made again until his life is 0 (`player_kill_next`).
    pub(crate) fn player_kill(&self, cx: &CallCx<'_>) -> ApiResult<bool> {
        let setup = self.perms.borrow().setup_run(cx.mod_id.as_str());
        self.kill_link(cx.main()?, cx.mod_id, setup)
    }

    /// [`Self::player_kill`] for the mod `id`: also what a write of his life to 0 makes. `setup`: [`Queued::setup`].
    pub(crate) fn kill_link(&self, main: &MainThread, id: &ModId, setup: Option<u64>) -> ApiResult<bool> {
        let Some(link) = game_core::player::actor() else { return Ok(false) };
        if self.game_mode() != GameMode::Play
            || !game_core::actors::life_now(link).is_some_and(|l| l >= 1)
            || !game_core::actors::features()
                .contains(game_core::actors::Features::DAMAGE | game_core::actors::Features::LIFE)
        {
            return Ok(false);
        }
        if self.actors.borrow().pending_kills.iter().any(|k| &k.owner == id && k.link == link) {
            // (this mod's defeat of him is still being made: the one asked for goes on)
            return Ok(true);
        }
        // (each mod's own, with its own tag: another mod's pending defeat is not this one's, and ends with its mod)
        let tag = {
            let mut s = self.actors.borrow_mut();
            s.kill_tag = s.kill_tag.wrapping_add(1).max(1);
            s.kill_tag
        };
        let taken = self.queue_write_as(main, id, setup, Permission::StateWrite, player_kill_write(link, tag))?;
        if taken {
            self.actors.borrow_mut().pending_kills.push(PlayerKill {
                owner: id.clone(),
                tag,
                link,
                wait: PLAYER_KILL_EVERY,
                hits: 1,
                setup,
            });
        }
        Ok(taken)
    }

    /// `player.resetAirPeak`: Link's air peak set to his y at his next update, on his own thread (the site
    /// `actors.write`), before his update reads it; in play, with his air peak read.
    pub(crate) fn player_reset_air_peak(&self, cx: &CallCx<'_>) -> ApiResult<bool> {
        let main = cx.main()?;
        let Some(link) = game_core::player::actor() else { return Ok(false) };
        if self.game_mode() != GameMode::Play || game_core::player::air_peak(link).is_none() {
            return Ok(false);
        }
        let mut w = ActorWrite::new(WriteTarget::Address(link));
        w.air_peak = true;
        self.queue_write(main, cx.mod_id, Permission::StateWrite, w)
    }

    /// `player.setSpeedRate`: one of Link's speed rates held by this mod (on every path, or for `gait`), multiplied
    /// with the other mods' into the core's, taken in play only.
    pub(crate) fn player_set_speed_rate(&self, cx: &CallCx<'_>, rate: f64, gait: Option<Gait>) -> ApiResult<bool> {
        let main = cx.main()?;
        let play = self.game_mode() == GameMode::Play;
        self.speed_rate_take(main, cx.mod_id, rate, gait, play)
    }

    /// [`Self::player_set_speed_rate`] with whether the game is in play given: the rate's bounds, then play (false
    /// outside it), then a gait where none is classed (false); the same mod's call for the same gait changes its rate.
    fn speed_rate_take(
        &self,
        main: &MainThread,
        id: &ModId,
        rate: f64,
        gait: Option<Gait>,
        play: bool,
    ) -> ApiResult<bool> {
        let (lo, hi) = (game_core::debug::SPEED_RATE_MIN, game_core::debug::SPEED_RATE_MAX);
        if !(f64::from(lo)..=f64::from(hi)).contains(&rate) {
            return Err(ApiError::argument(format!("the speed rate is from {lo} to {hi}, given {rate}")));
        }
        #[allow(clippy::cast_possible_truncation, reason = "0.25 to 4, checked above")]
        let rate = rate as f32;
        if !play || (gait.is_some() && !game_core::debug::speeds_known()) {
            return Ok(false);
        }
        let mine = |h: &SpeedHold| &h.owner == id && h.gait == gait;
        let held = match self.actors.borrow_mut().speed_holds.iter_mut().find(|h| mine(h)) {
            // (this mod's own hold: its rate changed, its live effect stands)
            Some(h) => {
                h.rate = rate;
                true
            }
            None => false,
        };
        if !held {
            let owner = id.clone();
            let what = format!("Link's speed rate{} (player.setSpeedRate)", of_gait(gait));
            let live = self.live_add(main, id, what, move |s, _| {
                s.speed_rate_drop(&owner, gait);
            });
            self.actors.borrow_mut().speed_holds.push(SpeedHold { owner: id.clone(), gait, rate, live });
            host_sys::log::info(&format!("mods: {id}: holds Link's speed rate{} ({rate}x)", of_gait(gait)));
        }
        self.speed_rates_publish();
        Ok(true)
    }

    /// The mods' speed rates together, on every path and for each gait (those on every path times the gait's), handed
    /// to the core with whether a mod wants his gait. Each is made from the sum of the rates' logarithms
    /// ([`game_core::debug::mod_rate_of_logs`]), so no product of many holds overflows or underflows before the bounds,
    /// and rates on every path and for a gait that cancel do so exactly.
    fn speed_rates_publish(&self) {
        {
            let s = self.actors.borrow();
            let logs = |gait: Option<Gait>| -> f64 {
                s.speed_holds.iter().filter(|h| h.gait == gait).map(|h| f64::from(h.rate).ln()).sum()
            };
            let all = logs(None);
            let of = game_core::debug::mod_rate_of_logs;
            let gaits = [Gait::Walk, Gait::Run, Gait::Sprint].map(|g| of(all + logs(Some(g))));
            game_core::debug::set_mod_speed_rates(of(all), gaits);
        }
        self.gait_wanted_publish();
    }

    /// Whether a mod wants Link's gait, handed to the core (each frame, and as the holds change): one holds a rate for
    /// a gait, or a mod that runs requires `player.state.gait`. While none does, the core reads nothing for it at his
    /// update and `player.state().gait` is null.
    pub(crate) fn gait_wanted_publish(&self) {
        let held = self.actors.borrow().speed_holds.iter().any(|h| h.gait.is_some());
        let wanted = held || {
            let manifests = self.manifests.borrow();
            self.running
                .borrow()
                .keys()
                .any(|id| manifests.get(id).is_some_and(|m| m.requires.iter().any(|r| r == GAIT_FEATURE)))
        };
        game_core::debug::set_gait_wanted(wanted);
    }

    /// This mod's hold on Link's speed rate for `gait` (none: on every path) ended, the core's rates made again
    /// without it: its live effect's key, if it held one.
    fn speed_rate_drop(&self, id: &ModId, gait: Option<Gait>) -> Option<LiveKey> {
        let h = {
            let mut s = self.actors.borrow_mut();
            let i = s.speed_holds.iter().position(|h| &h.owner == id && h.gait == gait)?;
            s.speed_holds.remove(i)
        };
        self.speed_rates_publish();
        host_sys::log::info(&format!("mods: {id}: lets go of Link's speed rate{}", of_gait(gait)));
        Some(h.live)
    }

    /// `player.clearSpeedRate`: this mod's hold on Link's speed rate for `gait` ended, or with none every hold of its;
    /// true when it held one.
    pub(crate) fn player_clear_speed_rate(&self, cx: &CallCx<'_>, gait: Option<Gait>) -> bool {
        self.speed_rates_clear(cx.mod_id, gait)
    }

    /// [`Self::player_clear_speed_rate`] for the mod `id`.
    fn speed_rates_clear(&self, id: &ModId, gait: Option<Gait>) -> bool {
        let gaits = match gait {
            Some(g) => vec![Some(g)],
            None => vec![None, Some(Gait::Walk), Some(Gait::Run), Some(Gait::Sprint)],
        };
        let mut any = false;
        for g in gaits {
            any |= self.live_end(self.speed_rate_drop(id, g));
        }
        any
    }

    /// A write queued for the frame, merged into the newest one for the same actor when that is the mod's too (never a
    /// hit, an air peak reset or a sound: each a write of its own; a second reset of the frame is the first).
    fn queue_write(&self, main: &MainThread, id: &ModId, perm: Permission, w: ActorWrite) -> ApiResult<bool> {
        let setup = self.perms.borrow().setup_run(id.as_str());
        self.queue_write_as(main, id, setup, perm, w)
    }

    /// [`Self::queue_write`] with [`Queued::setup`] given: a setup's write is merged only with its own run's. A write is
    /// merged only into the newest one for its actor, whoever queued that and however it names the actor, so what was
    /// written last is made last.
    fn queue_write_as(
        &self,
        main: &MainThread,
        id: &ModId,
        setup: Option<u64>,
        perm: Permission,
        w: ActorWrite,
    ) -> ApiResult<bool> {
        self.queue_write_at(main, id, setup, perm, written_actor(main, w.target), w)
    }

    /// [`Self::queue_write_as`] with the address of the actor given ([`Queued::at`]).
    fn queue_write_at(
        &self,
        main: &MainThread,
        id: &ModId,
        setup: Option<u64>,
        perm: Permission,
        at: Option<u64>,
        w: ActorWrite,
    ) -> ApiResult<bool> {
        let mut s = self.actors.borrow_mut();
        let frame_max = game_core::actors::WRITES_MAX / 2;
        let mine = s.queued.iter().filter(|q| &q.owner == id).count();
        let alone = |w: &ActorWrite| w.damage.is_some() || w.air_peak || w.sound.is_some();
        if w.air_peak && s.queued.iter().any(|q| &q.owner == id && q.w.target == w.target && q.w.air_peak) {
            return Ok(true);
        }
        let newest =
            s.queued.iter_mut().rfind(|q| (q.w.target == w.target || (at.is_some() && q.at == at)) && !alone(&q.w));
        if let Some(q) = newest.filter(|q| &q.owner == id && q.perm == perm && q.setup == setup && !alone(&w)) {
            q.w.life = w.life.or(q.w.life);
            if w.pos.is_some() {
                // (how it is set goes with it: a move after an exact set is a move)
                (q.w.pos, q.w.exact) = (w.pos, w.exact);
            }
            q.w.rot = w.rot.or(q.w.rot);
            q.w.vel = w.vel.or(q.w.vel);
            q.w.shown = w.shown.or(q.w.shown);
            return Ok(true);
        }
        if mine >= WRITES_PER_MOD || s.queued.len() >= frame_max {
            return Err(ApiError::limit(format!(
                "a mod may write to {WRITES_PER_MOD} actors a frame, and the mods together to {frame_max}"
            )));
        }
        if s.queued.len() >= game_core::actors::writes_room(main) {
            return Err(ApiError::limit(
                "the game's table of writes waiting for their actors is full: try again at a later frame",
            ));
        }
        s.queued.push(Queued { owner: id.clone(), perm, setup, at, w });
        Ok(true)
    }

    /// The common checks of a listed actor's write: in play, listed and able to take it now; then queued.
    fn queue_checked(&self, cx: &CallCx<'_>, actor: Handle, w: ActorWrite) -> ApiResult<bool> {
        self.queue_checked_as(cx, actor, w, Permission::ActorsWrite)
    }

    /// [`Self::queue_checked`] under the permission `perm` (the queued write is made while the mod holds it).
    fn queue_checked_as(&self, cx: &CallCx<'_>, actor: Handle, w: ActorWrite, perm: Permission) -> ApiResult<bool> {
        let main = cx.main()?;
        let h = game_handle(actor);
        if game_core::actors::find(main, h).is_none()
            || self.game_mode() != GameMode::Play
            || !game_core::actors::can_write(main, h, w.kinds())
        {
            return Ok(false);
        }
        self.queue_write(main, cx.mod_id, perm, w)
    }

    /// `playSound`: the actor's event of that key, checked against its live table, queued as a sound write of its own
    /// under `actors.sound`, at most [`SOUNDS_A_SECOND`] a second a mod.
    fn play_sound_of(&self, cx: &CallCx<'_>, actor: Handle, key: &str) -> ApiResult<bool> {
        let main = cx.main()?;
        let Some(a) = game_core::actors::find(main, game_handle(actor)) else { return Ok(false) };
        // (Link's sounds are read only: false before any search, whatever the key, as the writes refuse him)
        if self.game_mode() != GameMode::Play || a.type_name == "Player" {
            return Ok(false);
        }
        // (the rate before the table's search: a mod past it pays no search)
        let now = host_sys::time::now_ns();
        {
            let mut s = self.actors.borrow_mut();
            let v = s.sound_asked.entry(cx.mod_id.clone()).or_default();
            v.retain(|t| now - *t < SOUND_WINDOW_NS);
            if v.len() >= SOUNDS_A_SECOND {
                return Ok(false);
            }
        }
        // (one pass over the table: a key it has not is told without its keys copied)
        let k = match game_core::sounds::find(a.address, key) {
            Found::Key(k) => k,
            Found::NotIn => {
                return Err(ApiError::argument(format!(
                    "the actor has no sound event {key:?}: `sounds(actor)` lists its keys"
                )));
            }
            // (no sound user, or a table not set up or empty: nothing to play now)
            Found::NoEvents => return Ok(false),
        };
        let mut w = ActorWrite::new(WriteTarget::Listed(game_handle(actor)));
        w.sound = Some(k);
        let queued = self.queue_checked_as(cx, actor, w, Permission::ActorsSound)?;
        if queued {
            self.actors.borrow_mut().sound_asked.entry(cx.mod_id.clone()).or_default().push(now);
        }
        Ok(queued)
    }

    /// The frame's end, after the last of the mods' code: a mod that began to listen to the list's events in this frame hears
    /// of what changes from now on, so a list whose polls are put off is made now, not at the next frame's poll (an enemy
    /// felled between the two would be dead in the first list, and its death told to no one).
    pub(crate) fn actors_frame_end(&mut self, main: &MainThread, scripts: &dyn ScriptHost) {
        if game_core::actors::putting_off(main) && list_heard(scripts) {
            game_core::actors::ask(main);
        }
    }

    /// The actors' frame, after the items' events: the list watched and polled, its events fired; spawns followed.
    pub(crate) fn actors_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        // (whether a mod wants Link's gait: a mod that requires it may have started or stopped)
        self.gait_wanted_publish();
        let mut read = self.held_by_any_p(Permission::ActorsRead);
        // (what the services themselves follow in the list)
        let follows = {
            let s = self.actors.get_mut();
            s.spawned.iter().any(|x| x.owner.is_some() && x.key.is_none() && !x.removing)
                || !s.attachments.is_empty()
                || !s.hooks.is_empty()
                || !s.posings.is_empty()
                || !s.holdings.is_empty()
                || !s.hidings.is_empty()
                || !s.anims.is_empty()
                || !s.directings.is_empty()
        };
        read |= follows;
        let f = game_core::actors::features();
        let watch = read && f.contains(game_core::actors::Features::LIST);
        if watch != game_core::actors::watching() {
            game_core::actors::watch(main, watch);
            if !watch {
                self.actors.get_mut().anims.list_emptied();
            }
        }
        // (the subscriptions looked at only while a running mod may read: a frame with none makes no list)
        let damage_listened = self.perms.borrow().running_bits() & Permission::ActorsRead.bit() != 0
            && scripts
                .subscriptions(EventId::ActorsDamaged as u16)
                .iter()
                .any(|(id, _)| self.holds_p(id, Permission::ActorsRead));
        let damage = watch && game_core::rules::features().damage && damage_listened;
        if damage != game_core::rules::damage_watching() {
            let _ = game_core::rules::damage_watch(main, damage);
        }
        let guard_listened = self.perms.borrow().running_bits() & Permission::ActorsRead.bit() != 0
            && scripts
                .subscriptions(EventId::ActorsGuarded as u16)
                .iter()
                .any(|(id, _)| self.holds_p(id, Permission::ActorsRead));
        let guard = watch && guard_listened;
        if guard != game_core::guard::watching() {
            game_core::guard::watch(main, guard);
        }
        let noting = watch && game_core::anim::features().hook && self.animated_listened(scripts);
        if noting != game_core::anim::watching() {
            game_core::anim::watch(main, noting);
        }
        // (a poll is for an event a mod hears, for the services, or for a mod that has asked for the list: none yet, it waits
        // for the first question)
        let heard = follows || damage || guard || noting || list_heard(scripts);
        if watch && (heard || !game_core::actors::put_off(main, self.frame_no())) {
            let mut seen = Seen::default();
            game_core::actors::poll(main, &mut seen, self.frame_no());
            self.actors.get_mut().polls += 1;
            for (ev, a, how) in seen.out {
                match ev {
                    EventId::ActorsRemoved => {
                        self.attach_actor_gone(main, handle_of(&a), false);
                        self.poses_actor_gone(main, handle_of(&a));
                        self.materials_actor_gone(main, handle_of(&a));
                        self.anims_actor_gone(main, handle_of(&a));
                        self.directings_actor_gone(handle_of(&a));
                    }
                    EventId::ActorsDied => self.attach_actor_gone(main, handle_of(&a), true),
                    _ => {}
                }
                let payload = match ev {
                    EventId::ActorsLifted | EventId::ActorsThrown | EventId::ActorsDropped => {
                        let mut e = self.lift_event(main, &a);
                        if ev == EventId::ActorsThrown && a.thrown != [0.0; 3] {
                            e.velocity = Some(v3f(a.thrown));
                        }
                        e.how = how;
                        e.to_value()
                    }
                    _ => ActorEvent {
                        actor: handle_of(&a),
                        key: key_of(&a),
                        r#type: a.type_name.clone(),
                        file: a.file.clone(),
                        frame: self.frame_no(),
                    }
                    .to_value(),
                };
                scripts.fire(main, self, ev as u16, &payload, None);
            }
            if game_core::rules::damage_watching() {
                self.fire_damage(main, scripts);
            }
            if game_core::anim::watching() {
                self.fire_animated(main, scripts);
            }
        }
        self.spawn_step(main);
        self.answers_step(main, scripts);
        self.attach_sweep(main);
        game_core::attach::frame(main);
        game_core::pose::frame(main);
        self.anims_frame(main);
    }

    fn fire_damage(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        loop {
            let d = game_core::rules::damage_take(main, 64);
            let n = d.len();
            for hit in d {
                let Some(a) = game_core::actors::by_life(main, hit.target) else { continue };
                let src = game_core::actors::by_address(main, hit.source.source, hit.source.source_serial);
                let own = game_core::actors::by_address(main, hit.source.owner, hit.source.owner_serial);
                let e = ActorDamage {
                    actor: handle_of(&a),
                    key: key_of(&a),
                    r#type: a.type_name.clone(),
                    file: a.file.clone(),
                    amount: i64::from(hit.hit),
                    life: i64::from(hit.life),
                    source_kind: hit.from.map(|k| match k {
                        game_core::rules::SourceKind::Player => DamageSourceKind::Player,
                        game_core::rules::SourceKind::Other => DamageSourceKind::Other,
                    }),
                    source_key: src.as_ref().map(key_of),
                    source_type: src.as_ref().map(|s| s.type_name.clone()),
                    owner_key: own.as_ref().map(key_of),
                    owner_type: own.as_ref().map(|s| s.type_name.clone()),
                    damage_type: game_core::rules::damage_type_names(hit.damage_types)
                        .into_iter()
                        .find_map(|n| DamageType::by_name(&(n[..1].to_lowercase() + &n[1..]))),
                    frame: self.frame_no(),
                };
                scripts.fire(main, self, EventId::ActorsDamaged as u16, &e.to_value(), None);
            }
            if n < 64 {
                break;
            }
        }
    }

    /// `actors.guarded` (order 32): after the frame's other events, the blocks noted since the last frame.
    pub(crate) fn guarded_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        if !game_core::guard::watching() {
            return;
        }
        loop {
            let g = game_core::guard::take(main, 64);
            let n = g.len();
            for block in g {
                let Some(a) = game_core::actors::by_life(main, block.target) else { continue };
                let src = game_core::actors::by_address(main, block.source, block.source_serial);
                let own = game_core::actors::by_address(main, block.owner, block.owner_serial);
                let e = ActorGuard {
                    actor: handle_of(&a),
                    key: key_of(&a),
                    r#type: a.type_name.clone(),
                    file: a.file.clone(),
                    reaction: game_core::guard::reaction_name(block.guard_type).and_then(GuardReaction::by_name),
                    nayrus_love: block.nayrus_love,
                    source_kind: block.from.map(|k| match k {
                        game_core::rules::SourceKind::Player => DamageSourceKind::Player,
                        game_core::rules::SourceKind::Other => DamageSourceKind::Other,
                    }),
                    source_key: src.as_ref().map(key_of),
                    source_type: src.as_ref().map(|s| s.type_name.clone()),
                    owner_key: own.as_ref().map(key_of),
                    owner_type: own.as_ref().map(|s| s.type_name.clone()),
                    frame: self.frame_no(),
                };
                scripts.fire(main, self, EventId::ActorsGuarded as u16, &e.to_value(), None);
            }
            if n < 64 {
                break;
            }
        }
    }

    /// After every update listener (and the flags' writes): the lights and the queued writes handed to the game.
    pub(crate) fn actor_writes_step(&mut self, main: &MainThread) {
        self.player_kill_step(main);
        let lights = std::mem::take(&mut self.actors.get_mut().lights);
        for (id, h) in lights {
            if self.writes_from(&id) && self.holds_p(&id, Permission::ActorsWrite) {
                game_core::actors::light(main, game_handle(h));
            }
        }
        game_core::actors::lights_frame(main);
        let w = self.actor_writes_due();
        let s = self.actors.get_mut();
        if !w.is_empty() && !s.told_writes {
            s.told_writes = true;
            host_sys::log::info("script runtime: a mod wrote to an actor: made at the actor's next update");
        }
        game_core::actors::writes(main, &w);
        // (the despawns' respawn writes are their mods' writes: the journal's)
        let respawns = game_core::spawn::respawn_writes(main);
        for r in respawns {
            let who = self
                .actors
                .get_mut()
                .despawned
                .iter()
                .find(|(_, a, s)| *a == r.actor && *s == r.serial)
                .map(|(m, _, _)| m.clone());
            if let Some(id) = who {
                self.journal.get_mut().write(
                    main,
                    &id,
                    Write::Placement { id: r.placement, before: r.before, after: r.after },
                );
            }
        }
        if game_core::spawn::despawns() == 0 {
            self.actors.get_mut().despawned.clear();
        }
    }

    /// The frame's queued writes taken, those to make given back: whose owner still writes ([`Self::writes_from`]) and
    /// holds the write's permission, or whose runner's setup does while the run that queued it goes on.
    fn actor_writes_due(&mut self) -> Vec<ActorWrite> {
        let queued = std::mem::take(&mut self.actors.get_mut().queued);
        let setup_holds =
            |q: &Queued| q.setup.is_some_and(|run| self.perms.borrow().setup_runs(q.perm).any(|(_, r)| r == run));
        queued
            .into_iter()
            .filter(|q| self.writes_from(&q.owner) && (self.holds_p(&q.owner, q.perm) || setup_holds(q)))
            .map(|q| q.w)
            .collect()
    }

    /// The kills whose owner no longer writes dropped, their hits taken back as a stopped mod's are: a test runner's
    /// whose mod stopped before it did ([`Self::actors_gone`] takes a stopped mod's own).
    fn kills_lost(&mut self) {
        let kills = std::mem::take(&mut self.actors.get_mut().pending_kills);
        let (kept, lost): (Vec<PlayerKill>, Vec<PlayerKill>) =
            kills.into_iter().partition(|k| self.writes_from(&k.owner));
        let s = self.actors.get_mut();
        s.pending_kills = kept;
        s.cancel_kills.extend(lost.iter().map(|k| k.tag));
    }

    /// The repeat of `player.kill`: its hit made again every [`PLAYER_KILL_EVERY`] frames while Link lives, up to [`PLAYER_KILL_HITS`].
    fn player_kill_step(&mut self, main: &MainThread) {
        self.kills_lost();
        for tag in std::mem::take(&mut self.actors.get_mut().cancel_kills) {
            // (a stopped mod's hits still waiting are taken back by their tag, shown or hidden Link alike, and its hit
            // made and not applied yet (a pause holds it) is refused when the game applies it; one his update holds
            // now is his to make; the other mods' hits stay)
            game_core::actors::cancel_hits(main, tag);
        }
        let kills = std::mem::take(&mut self.actors.get_mut().pending_kills);
        if kills.is_empty() {
            return;
        }
        let link = game_core::player::actor();
        let life = link.and_then(game_core::actors::life_now);
        let mode = self.game_mode();
        let (play, title) = (mode == GameMode::Play, mode == GameMode::Title);
        let mut kept = Vec::with_capacity(kills.len());
        for mut k in kills {
            match player_kill_next(link, life, play, title, &mut k) {
                Some(true) => {
                    // (only with room in the core's table for it: a hit not queued is not counted, and is tried at
                    // the next frame)
                    let s = self.actors.get_mut();
                    if game_core::actors::writes_room(main) > s.queued.len() {
                        s.queued.push(Queued {
                            owner: k.owner.clone(),
                            perm: Permission::StateWrite,
                            setup: k.setup,
                            at: Some(k.link),
                            w: player_kill_write(k.link, k.tag),
                        });
                        k.hits += 1;
                        k.wait = PLAYER_KILL_EVERY;
                    } else {
                        k.wait = 1;
                    }
                    kept.push(k);
                }
                Some(false) => kept.push(k),
                None => {
                    if link == Some(k.link) && life.is_some_and(|l| l >= 1) && k.hits >= PLAYER_KILL_HITS {
                        host_sys::log::warn(&format!(
                            "mod runtime: {}: player.kill: Link did not fall after {PLAYER_KILL_HITS} hits (the game took none)",
                            k.owner
                        ));
                    }
                }
            }
        }
        self.actors.get_mut().pending_kills = kept;
    }

    /// A stopped mod's queued writes and lights dropped.
    pub(crate) fn actors_gone(&self, id: &ModId) {
        let mut s = self.actors.borrow_mut();
        s.queued.retain(|q| &q.owner != id);
        let gone: Vec<u32> = s.pending_kills.iter().filter(|k| &k.owner == id).map(|k| k.tag).collect();
        s.pending_kills.retain(|k| &k.owner != id);
        s.cancel_kills.extend(gone);
        s.lights.retain(|(m, _)| m != id);
        s.spawn_asked.remove(id);
        s.sound_asked.remove(id);
    }

    // ---- attachments ----

    fn attach_refused(&self, id: &ModId, ty: &str, why: &str) {
        let mut s = self.actors.borrow_mut();
        if s.attach_told >= TOLD_MAX {
            return;
        }
        s.attach_told += 1;
        host_sys::log::info(&format!(
            "mods: {id}: actors.attach of {}: false ({why}){}",
            if ty.is_empty() { "an actor" } else { ty },
            if s.attach_told == TOLD_MAX { "; later attach lines not logged" } else { "" }
        ));
    }

    fn attach_undo(main: &MainThread, a: &mut Attachment) {
        if !a.ending {
            game_core::attach::unbind(main, a.slot);
            a.ending = true;
        }
    }

    fn attach_actor_gone(&self, main: &MainThread, h: Handle, died: bool) {
        let mut s = self.actors.borrow_mut();
        let mut lines = Vec::new();
        for a in &mut s.attachments {
            if a.ending {
                continue;
            }
            if a.child == h {
                if died {
                    lines.push((a.owner.clone(), "the child died: a breakable actor bound into its parent's body may break there; bind it with an offset that keeps it clear, or bind one that does not break", a.what.clone()));
                    Self::attach_undo(main, a);
                } else {
                    lines.push((a.owner.clone(), "the child went", a.what.clone()));
                    game_core::attach::forget(main, a.slot);
                    a.ending = true;
                }
            } else if a.parent == h {
                lines.push((a.owner.clone(), if died { "the parent died" } else { "the parent went" }, a.what.clone()));
                Self::attach_undo(main, a);
            }
        }
        for (id, why, what) in lines {
            if s.attach_told < TOLD_MAX {
                s.attach_told += 1;
                host_sys::log::info(&format!("mods: {id}: an attachment ended ({why}): {what}"));
            }
        }
    }

    /// Once a frame: an ended attachment leaves the list once the game is done with it, its slot given back to the
    /// game's side and its live entry ended. Ended by the mod's side (a detach, a re-attach, a stop, an actor gone) or
    /// by the game's (its own bind of the child, a bind refused or given up).
    /// Cost: one atomic poll per tracked attachment (at most 64 together), none with no attachment; it runs once a
    /// frame and in each `attach()` and `detach()` call.
    fn attach_sweep(&self, main: &MainThread) {
        let mut over = Vec::new();
        self.actors.borrow_mut().attachments.retain(|a| match game_core::attach::poll(main, a.slot) {
            game_core::attach::AttachState::Ended(_) => {
                game_core::attach::release(main, a.slot);
                over.push(a.live);
                false
            }
            game_core::attach::AttachState::None => {
                over.push(a.live);
                false
            }
            _ => true,
        });
        for k in over {
            self.live_end(k);
        }
    }

    fn attach_drop(&self, main: &MainThread, id: &ModId, child: Handle) -> Option<LiveKey> {
        let mut s = self.actors.borrow_mut();
        let a = s.attachments.iter_mut().find(|a| &a.owner == id && !a.ending && a.child == child)?;
        Self::attach_undo(main, a);
        Some(a.live)
    }

    // ---- answers ----

    fn answers_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        let (empty, answering) = {
            let s = self.actors.get_mut();
            (s.hooks.is_empty(), s.answering)
        };
        if empty && !answering {
            return;
        }
        // (hooks whose subscription ended, or whose mod stopped or lost actors.write: gone)
        let hooks = std::mem::take(&mut self.actors.get_mut().hooks);
        let keep: Vec<Hook> = hooks
            .into_iter()
            .filter(|h| {
                self.writes_from(&h.owner)
                    && self.holds_p(&h.owner, Permission::ActorsWrite)
                    && scripts.callback_live(&h.owner, h.cb)
            })
            .collect();
        self.actors.get_mut().hooks = keep;
        let order = self.answer_order();
        let n = game_core::actors::count(main);
        let mut any = false;
        for q in game_core::queries::Query::ALL {
            let mut got: Vec<game_core::queries::QueryAnswer> = Vec::new();
            let mut hooked = 0;
            let hooks: Vec<(ModId, CallbackId, AnswerFilter)> = order
                .iter()
                .flat_map(|id| {
                    self.actors
                        .get_mut()
                        .hooks
                        .iter()
                        .filter(|h| &h.owner == id && h.query == q)
                        .map(|h| (h.owner.clone(), h.cb, h.filter.clone()))
                        .collect::<Vec<_>>()
                })
                .collect();
            let mut unasked = 0;
            for (owner, cb, f) in hooks {
                hooked += 1;
                if got.len() >= ANSWERS_A_QUERY {
                    unasked += 1;
                    continue;
                }
                let mut asked = 0;
                for i in 0..n {
                    if asked >= ANSWER_ACTORS || got.len() >= ANSWERS_A_QUERY {
                        break;
                    }
                    let Some(a) = game_core::actors::at(main, i) else { continue };
                    let info = self.actor_info(main, &a);
                    let fq = ActorQuery {
                        r#type: f.r#type.clone(),
                        type_prefix: f.type_prefix.clone(),
                        file: f.file.clone(),
                        key: f.key.clone(),
                        ..ActorQuery::default()
                    };
                    if !query_matches(&info, &fq) || got.iter().any(|g| g.actor == a.address) {
                        continue;
                    }
                    asked += 1;
                    let at = format!("longshot/actors answer() hook ({})", query_name(q));
                    match scripts.call_kept(main, self, &owner, cb, &[info.to_value()], &at) {
                        Some(Value::Bool(v)) => {
                            got.push(game_core::queries::QueryAnswer { actor: a.address, value: v })
                        }
                        Some(Value::Null) | None => {}
                        Some(_) => host_sys::log::warn(&format!(
                            "mod runtime: {owner}: {at}: its answer is true or false, or null or undefined for the game's own: nothing answered"
                        )),
                    }
                    if !self.writes_from(&owner) {
                        break;
                    }
                }
            }
            let published = game_core::queries::set(main, q, &got);
            any |= published > 0;
            let s = self.actors.get_mut();
            if unasked > 0 && s.answer_lines < TOLD_MAX {
                s.answer_lines += 1;
                host_sys::log::warn(&format!(
                    "mods: answers: {}: the {ANSWERS_A_QUERY} answers a frame are taken: {unasked} of {hooked} hook(s) were not asked",
                    query_name(q)
                ));
            }
            if hooked > 0 && s.answer_lines < TOLD_MAX && !got.is_empty() {
                s.answer_lines += 1;
                host_sys::log::info(&format!(
                    "mods: answers: {}: {hooked} hook(s): {} answered ({} true), {published} published for the game's threads",
                    query_name(q),
                    got.len(),
                    got.iter().filter(|g| g.value).count()
                ));
            }
        }
        self.actors.get_mut().answering = any;
    }

    /// Whose answer hooks are asked, in order (an actor's first answer is the one the game gets): the mods in load
    /// order, the live test runner right after its mod, so a test's hooks answer where its mod's would.
    fn answer_order(&self) -> Vec<ModId> {
        let mut order = self.load_order.borrow().to_vec();
        let perms = self.perms.borrow();
        if let Some(runner) = perms.runner_id()
            && let Some(of) = perms.runner_parent(runner)
            && let Some(i) = order.iter().position(|id| id.as_str() == of)
        {
            order.insert(i + 1, ModId::new(runner));
        }
        order
    }

    fn actor_hook_drop(&self, id: &ModId, cb: CallbackId) -> Option<LiveKey> {
        let mut s = self.actors.borrow_mut();
        let i = s.hooks.iter().position(|h| &h.owner == id && h.cb == cb)?;
        Some(s.hooks.remove(i).live)
    }

    // ---- spawns ----

    fn spawn_step(&mut self, main: &MainThread) {
        let (none, despawns) = (self.actors.get_mut().spawned.is_empty(), game_core::spawn::despawns());
        if none && despawns == 0 {
            return;
        }
        let mode = self.game_mode();
        let played = matches!(mode, GameMode::Play | GameMode::Paused | GameMode::Movie)
            && self.storage.get_mut().actor_play_open();
        game_core::spawn::play(played);
        let frame = self.frame_no();
        // (a running mod's tests' actors stay as its own do, while their run goes on)
        let owners: Vec<ModId> = self.actors.get_mut().spawned.iter().filter_map(|x| x.owner.clone()).collect();
        let gone: Vec<ModId> = owners.into_iter().filter(|o| !self.writes_from(o)).collect();
        let perms = self.perms.get_mut();
        let s = self.actors.get_mut();
        let mut i = 0;
        while i < s.spawned.len() {
            let x = &mut s.spawned[i];
            if let Some(o) = x.owner.as_ref().filter(|o| gone.contains(o))
                && !x.removing
            {
                game_core::spawn::remove(x.slot);
                x.removing = true;
                // (a test that goes on after its mod stopped is told: its actor is not made)
                if let Some(p) = x.promise.take()
                    && perms.runner_parent(o.as_str()).is_some()
                {
                    crate::bindings::resolve::actors_spawn(p, Json::null());
                }
            }
            let info = game_core::spawn::poll(x.slot);
            match info.state {
                game_core::spawn::SpawnState::Ended(_) | game_core::spawn::SpawnState::None => {
                    if let Some(p) = x.promise.take() {
                        crate::bindings::resolve::actors_spawn(p, Json::null());
                    }
                    game_core::spawn::release(main, x.slot);
                    s.spawned.swap_remove(i);
                    continue;
                }
                game_core::spawn::SpawnState::Made if x.key.is_none() && !x.removing => {
                    let made = *x.made_frame.get_or_insert(frame);
                    let listed = (0..game_core::actors::count(main))
                        .filter_map(|k| game_core::actors::at(main, k))
                        .find(|a| a.address == info.actor);
                    if let Some(a) = listed {
                        let key = key_of(&a);
                        if let Some(p) = x.promise.take() {
                            crate::bindings::resolve::actors_spawn(
                                p,
                                Json::parse(&format!("{key:?}")).unwrap_or_else(|_| Json::null()),
                            );
                        }
                        x.key = Some(key);
                    } else if frame - made >= SPAWN_LIST_FRAMES {
                        host_sys::log::warn(&format!(
                            "mods: actors.spawn: an actor {} asked for was made but never listed: removed",
                            x.owner.as_ref().map_or("a gone mod".into(), ToString::to_string)
                        ));
                        game_core::spawn::remove(x.slot);
                        x.removing = true;
                        if let Some(p) = x.promise.take() {
                            crate::bindings::resolve::actors_spawn(p, Json::null());
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn spawn_drop(&self, id: &ModId, slot: usize) {
        let mut s = self.actors.borrow_mut();
        if let Some(x) = s.spawned.iter_mut().find(|x| x.owner.as_ref() == Some(id) && x.slot == slot) {
            x.owner = None;
            x.promise = None;
            if !x.removing {
                game_core::spawn::remove(x.slot);
                x.removing = true;
            }
        }
    }
}

fn query_name(q: game_core::queries::Query) -> &'static str {
    match q {
        game_core::queries::Query::Dead => "isDead",
        game_core::queries::Query::Thrown => "isThrown",
        game_core::queries::Query::Put => "isPutAway",
    }
}

fn text_ok(s: &str) -> bool {
    !s.is_empty() && s.len() < TEXT_CAP && !s.contains('\0')
}

impl ActorsApi for Services {
    fn list(&self, cx: &mut CallCx<'_>, filter: &ActorQuery) -> ApiResult<Vec<ActorInfo>> {
        let main = cx.main()?;
        let mut q = filter.clone();
        // (a mod's own actor by its id, as its type or its file: its game name)
        if let Some(t) = &q.r#type
            && t.contains(':')
            && let Some(n) = self.content_resolve(cx.mod_id, t)
        {
            q.r#type = Some(n);
        }
        if let Some(f) = &q.file
            && f.contains(':')
            && let Some(n) = self.content_resolve(cx.mod_id, f)
        {
            q.file = Some(n);
        }
        if let Some(n) = &q.near {
            let p = n.position.as_ref();
            if p.is_none_or(|p| p.x.is_none() || p.y.is_none() || p.z.is_none()) || n.within.is_none() {
                return Err(ApiError::argument("near is { position: { x, y, z }, within }, every field given"));
            }
            let w = n.within.unwrap_or(0.0);
            if !(0.0..=100_000.0).contains(&w) {
                return Err(ApiError::argument(format!("near.within is 0 to 100,000 metres, not {w}")));
            }
        }
        if q.nearest == Some(true) && q.near.is_none() {
            return Err(ApiError::argument("nearest needs near: the point to be nearest to"));
        }
        if let Some(l) = q.limit
            && !(1..=game_core::actors::ACTORS_MAX as i64).contains(&l)
        {
            return Err(ApiError::argument(format!("limit is 1 to {}, not {l}", game_core::actors::ACTORS_MAX)));
        }
        self.snapshots(main);
        let mut s = self.actors.borrow_mut();
        if let Some((_, n, items)) = s.answers.iter().find(|(k, _, _)| k == &q) {
            cx.result_key = *n;
            return Ok(items.clone());
        }
        let limit = q.limit.map_or(usize::MAX, |l| l as usize);
        let mut out: Vec<ActorInfo> = s.snapshots.iter().filter(|a| query_matches(a, &q)).cloned().collect();
        if q.nearest == Some(true)
            && let Some(c) = q.near.as_ref().and_then(|n| n.position.clone())
        {
            // (a stable sort: the list's order where two are as near)
            out.sort_by(|a, b| {
                let (da, db) = (
                    a.position.as_ref().map_or(f64::MAX, |p| dist2(p, &c)),
                    b.position.as_ref().map_or(f64::MAX, |p| dist2(p, &c)),
                );
                da.total_cmp(&db)
            });
        }
        out.truncate(limit);
        if s.answers.len() == QUERIES {
            s.answers.remove(0);
        }
        s.answer_no += 1;
        let n = s.answer_no;
        s.answers.push((q, n, out.clone()));
        cx.result_key = n;
        Ok(out)
    }

    fn info(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<Option<ActorInfo>> {
        let main = cx.main()?;
        Ok(game_core::actors::find(main, game_handle(actor)).map(|a| self.actor_info(main, &a)))
    }

    fn alive(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<bool> {
        let main = cx.main()?;
        Ok(game_core::actors::find(main, game_handle(actor)).is_some())
    }

    fn damage(&self, cx: &mut CallCx<'_>, actor: Handle, amount: i64, source: Handle) -> ApiResult<bool> {
        let main = cx.main()?;
        let max = game_core::layout::actors::DAMAGE_MAX;
        if !(1..=i64::from(max)).contains(&amount) {
            return Err(ApiError::argument(format!("damage is 1 to {max} quarter hearts")));
        }
        if game_core::actors::find(main, game_handle(source)).is_none() {
            return Ok(false);
        }
        let mut w = ActorWrite::new(WriteTarget::Listed(game_handle(actor)));
        w.damage = Some(Hit { amount: amount as i32, source: game_handle(source) });
        self.queue_checked(cx, actor, w)
    }

    fn set_life(&self, cx: &mut CallCx<'_>, actor: Handle, life: i64) -> ApiResult<bool> {
        let main = cx.main()?;
        let a = game_core::actors::find(main, game_handle(actor));
        if let Some(max) = a.as_ref().and_then(|a| a.max_life)
            && !(1..=i64::from(max)).contains(&life)
        {
            return Err(ApiError::argument(format!(
                "an actor's life is 1 to its maxLife ({max}), not {life} (0 is not set: a defeat is the game's)"
            )));
        }
        let mut w = ActorWrite::new(WriteTarget::Listed(game_handle(actor)));
        w.life = Some(life.clamp(0, i64::from(i32::MAX)) as i32);
        self.queue_checked(cx, actor, w)
    }

    fn set_position(
        &self,
        cx: &mut CallCx<'_>,
        actor: Handle,
        position: &Vec3,
        options: &PositionOptions,
    ) -> ApiResult<bool> {
        let p = [position.x, position.y, position.z];
        if !p.iter().all(|v| finite_within(*v, POSITION_LIMIT)) {
            return Err(ApiError::argument(format!(
                "a position is finite and within {POSITION_LIMIT:.0} m of the origin on each axis"
            )));
        }
        let mut w = ActorWrite::new(WriteTarget::Listed(game_handle(actor)));
        w.pos = Some(p.map(|v| v as f32));
        w.exact = options.exact.unwrap_or(false);
        self.queue_checked(cx, actor, w)
    }

    fn set_rotation(&self, cx: &mut CallCx<'_>, actor: Handle, rotation: &Rotation) -> ApiResult<bool> {
        if ![rotation.yaw, rotation.pitch, rotation.roll].iter().all(|v| finite_within(*v, ANGLE_LIMIT)) {
            return Err(ApiError::argument(format!(
                "a rotation's angles are finite and within {ANGLE_LIMIT:.0} degrees"
            )));
        }
        let mut w = ActorWrite::new(WriteTarget::Listed(game_handle(actor)));
        w.rot = Some(game_core::actors::rotation_from_angles(rotation.yaw, rotation.pitch, rotation.roll));
        self.queue_checked(cx, actor, w)
    }

    fn set_velocity(&self, cx: &mut CallCx<'_>, actor: Handle, velocity: &Vec3) -> ApiResult<bool> {
        let v = [velocity.x, velocity.y, velocity.z];
        if !v.iter().all(|c| finite_within(*c, VELOCITY_LIMIT)) {
            return Err(ApiError::argument(format!(
                "a velocity is finite and within {VELOCITY_LIMIT:.0} m/s on each axis"
            )));
        }
        let mut w = ActorWrite::new(WriteTarget::Listed(game_handle(actor)));
        w.vel = Some(v.map(|c| c as f32));
        self.queue_checked(cx, actor, w)
    }

    fn set_visible(&self, cx: &mut CallCx<'_>, actor: Handle, visible: bool) -> ApiResult<bool> {
        let mut w = ActorWrite::new(WriteTarget::Listed(game_handle(actor)));
        w.shown = Some(visible);
        self.queue_checked(cx, actor, w)
    }

    fn light(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<bool> {
        let main = cx.main()?;
        if self.game_mode() != GameMode::Play || !game_core::actors::can_light(main, game_handle(actor)) {
            return Ok(false);
        }
        let mut s = self.actors.borrow_mut();
        if s.lights.iter().any(|(_, h)| *h == actor) {
            return Ok(true);
        }
        if s.lights.len() >= game_core::actors::LIGHTS_MAX {
            return Ok(false);
        }
        s.lights.push((cx.mod_id.clone(), actor));
        Ok(true)
    }

    fn spawn(&self, cx: &mut CallCx<'_>, actor: &ActorSpawn, promise: Promise) -> ApiResult<()> {
        let main = cx.main()?;
        let shape = || {
            ApiError::argument(
                "an actor to spawn is { type, position: { x, y, z }, rotation? }: type and position given",
            )
        };
        let t = actor.r#type.as_deref().ok_or_else(shape)?;
        let p = actor.position.as_ref().ok_or_else(shape)?;
        let (Some(x), Some(y), Some(z)) = (p.x, p.y, p.z) else { return Err(shape()) };
        let ty = if t.contains(':') {
            self.content_resolve(cx.mod_id, t)
                .ok_or_else(|| ApiError::argument(format!("{t:?} is not an actor of this mod's content")))?
        } else {
            t.to_owned()
        };
        let cap = game_core::spawn::NAME_MAX;
        if ty.is_empty() || ty.len() >= cap || !ty.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Err(ApiError::argument(format!(
                "an actor's type is 1 to {} letters, digits and _ (the game's own name of its actor file, as Obj_Pot_Middle), or :id for the mod's own",
                cap - 1
            )));
        }
        if ![x, y, z].iter().all(|v| finite_within(*v, POSITION_LIMIT)) {
            return Err(ApiError::argument(format!(
                "a position is finite and within {POSITION_LIMIT:.0} m of the origin on each axis"
            )));
        }
        let r = actor.rotation.clone().unwrap_or_default();
        let (yaw, pitch, roll) = (r.yaw.unwrap_or(0.0), r.pitch.unwrap_or(0.0), r.roll.unwrap_or(0.0));
        if ![yaw, pitch, roll].iter().all(|v| finite_within(*v, ANGLE_LIMIT)) {
            return Err(ApiError::argument(format!(
                "a rotation's angles are finite and within {ANGLE_LIMIT:.0} degrees"
            )));
        }
        let id = cx.mod_id.clone();
        let frame = self.frame_no();
        {
            let s = self.actors.borrow();
            if s.spawned.iter().filter(|x| x.owner.as_ref() == Some(&id)).count() >= SPAWN_PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod has at most {SPAWN_PER_MOD} actors spawned or waiting at once (remove one first)"
                )));
            }
            let asked =
                s.spawn_asked.get(&id).map_or(0, |v| v.iter().filter(|f| frame - **f < SPAWN_RATE_FRAMES).count());
            if asked >= SPAWN_RATE {
                return Err(ApiError::limit(format!(
                    "a mod asks for at most {SPAWN_RATE} actors in {SPAWN_RATE_FRAMES} frames"
                )));
            }
        }
        let played = matches!(self.game_mode(), GameMode::Play | GameMode::Paused | GameMode::Movie);
        let slot = if played {
            let rot = game_core::actors::rotation_from_angles(yaw, pitch, roll);
            Some(game_core::spawn::ask(main, &ty, &[x as f32, y as f32, z as f32], &rot).ok_or_else(|| {
                ApiError::limit(format!(
                    "the mods together have {} actors spawned or waiting, the most there may be",
                    game_core::spawn::SLOTS
                ))
            })?)
        } else {
            None
        };
        {
            let mut s = self.actors.borrow_mut();
            let v = s.spawn_asked.entry(id.clone()).or_default();
            v.retain(|f| frame - *f < SPAWN_RATE_FRAMES);
            v.push(frame);
        }
        // (outside play nothing is asked: the Promise settles null)
        let Some(slot) = slot else {
            crate::bindings::resolve::actors_spawn(promise, Json::null());
            return Ok(());
        };
        let owner = id.clone();
        let live = self.live_add(main, &id, format!("a spawned {ty}"), move |s, _| s.spawn_drop(&owner, slot));
        self.actors.borrow_mut().spawned.push(Spawned {
            owner: Some(id),
            slot,
            promise: Some(promise),
            made_frame: None,
            key: None,
            removing: false,
            live,
        });
        Ok(())
    }

    fn remove(&self, cx: &mut CallCx<'_>, key: &str) -> ApiResult<bool> {
        let live = {
            let mut s = self.actors.borrow_mut();
            let Some(x) = s
                .spawned
                .iter_mut()
                .find(|x| x.owner.as_ref() == Some(cx.mod_id) && !x.removing && x.key.as_deref() == Some(key))
            else {
                return Ok(false);
            };
            game_core::spawn::remove(x.slot);
            x.removing = true;
            x.live
        };
        self.live_end(live);
        Ok(true)
    }

    fn despawn(&self, cx: &mut CallCx<'_>, actor: Handle, options: &DespawnOptions) -> ApiResult<bool> {
        let main = cx.main()?;
        let a = game_core::actors::find(main, game_handle(actor));
        if a.as_ref().is_some_and(|a| a.type_name == "Player") {
            return Err(ApiError::argument("Link is never despawned: he is the game's"));
        }
        let Some(a) = a else { return Ok(false) };
        if self.game_mode() != GameMode::Play || Some(a.address) == game_core::player::actor() {
            return Ok(false);
        }
        if a.lift.is_some_and(game_core::actors::Lift::is_bound) || game_core::actors::held(a.address) {
            return Ok(false);
        }
        let respawn = match options.respawn {
            None => game_core::spawn::Respawn::Game,
            Some(true) => game_core::spawn::Respawn::Back,
            Some(false) => game_core::spawn::Respawn::Never,
        };
        let done = game_core::spawn::despawn(main, a.address, a.serial, options.fade == Some(true), respawn);
        if done {
            let mut s = self.actors.borrow_mut();
            if respawn != game_core::spawn::Respawn::Game
                && !s.despawned.iter().any(|(_, ad, se)| *ad == a.address && *se == a.serial)
            {
                if s.despawned.len() >= game_core::spawn::DESPAWNS {
                    s.despawned.remove(0);
                }
                s.despawned.push((cx.mod_id.clone(), a.address, a.serial));
            }
            if !s.told_despawn {
                s.told_despawn = true;
                host_sys::log::info(&format!(
                    "mods: {}: an actor of the game's is despawned: deleted at Link's next update",
                    cx.mod_id
                ));
            }
            drop(s);
            game_core::spawn::play(self.storage.borrow().actor_play_open());
        }
        Ok(done)
    }

    fn attach(&self, cx: &mut CallCx<'_>, child: Handle, parent: Handle, options: &AttachOptions) -> ApiResult<bool> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let bone = options.bone.as_deref().unwrap_or_default();
        if bone.is_empty() || bone.len() >= game_core::attach::BONE_MAX {
            return Err(ApiError::argument(format!(
                "options.bone is the bone's name, 1 to {} bytes: it must be given",
                game_core::attach::BONE_MAX - 1
            )));
        }
        if !bone.bytes().all(|c| (0x21..=0x7e).contains(&c)) {
            return Err(ApiError::argument(
                "options.bone is printable ASCII with no space, as the game's models name their bones",
            ));
        }
        let off = options.offset.clone();
        if let Some(p) = &off
            && ![p.x, p.y, p.z].iter().all(|v| v.is_some_and(|v| finite_within(v, OFFSET_LIMIT)))
        {
            return Err(ApiError::argument(format!(
                "options.offset is {{ x, y, z }}, each finite and within {OFFSET_LIMIT:.0} m"
            )));
        }
        let r = options.rotation.clone().unwrap_or_default();
        let (yaw, pitch, roll) = (r.yaw.unwrap_or(0.0), r.pitch.unwrap_or(0.0), r.roll.unwrap_or(0.0));
        if ![yaw, pitch, roll].iter().all(|v| finite_within(*v, ANGLE_LIMIT)) {
            return Err(ApiError::argument(format!(
                "options.rotation's angles are finite and within {ANGLE_LIMIT:.0} degrees"
            )));
        }
        if child == parent {
            return Err(ApiError::argument("an actor is not attached to itself"));
        }
        let c = game_core::actors::find(main, game_handle(child));
        let pa = game_core::actors::find(main, game_handle(parent));
        if c.as_ref().is_some_and(|c| c.type_name == "Player") {
            return Err(ApiError::argument(
                "Link is never attached: his place is the game's and player.setPosition's (he can be a parent)",
            ));
        }
        // (an attachment ended since the frame's sweep, one `attached` already says false of, holds nothing here)
        self.attach_sweep(main);
        {
            let s = self.actors.borrow();
            if let Some(o) = s.attachments.iter().find(|a| a.owner != id && !a.ending && a.child == child) {
                return Err(ApiError::argument(format!(
                    "the actor is attached by another mod ({}): it stays as that mod attached it",
                    o.owner
                )));
            }
        }
        let (Some(c), Some(pa)) = (c, pa) else {
            self.attach_refused(&id, "", "the child or the parent is not listed now");
            return Ok(false);
        };
        if self.game_mode() != GameMode::Play {
            self.attach_refused(&id, &c.type_name, "not in play");
            return Ok(false);
        }
        let again = self.actors.borrow().attachments.iter().any(|a| a.owner == id && !a.ending && a.child == child);
        if !again && c.lift.is_some_and(game_core::actors::Lift::is_bound) {
            self.attach_refused(&id, &c.type_name, "its lifter holds it");
            return Ok(false);
        }
        if !again && let Some(why) = game_core::attach::why_not(c.address) {
            self.attach_refused(&id, &c.type_name, &why);
            return Ok(false);
        }
        if !game_core::attach::parent_ok(pa.address) {
            self.attach_refused(&id, &c.type_name, "the parent is not a live GameActor now");
            return Ok(false);
        }
        {
            let s = self.actors.borrow();
            let count = s.attachments.iter().filter(|a| a.owner == id && !a.ending).count();
            if !again && count >= ATTACH_PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod has at most {ATTACH_PER_MOD} actors attached at once (detach one first)"
                )));
            }
            if s.attachments.len() >= game_core::attach::SLOTS {
                return Err(ApiError::limit(format!(
                    "the mods together have {} actors attached, the most there may be",
                    game_core::attach::SLOTS
                )));
            }
        }
        let rot = game_core::actors::rotation_from_angles(yaw, pitch, roll);
        let t =
            off.map_or([0.0; 3], |p| [p.x.unwrap_or(0.0) as f32, p.y.unwrap_or(0.0) as f32, p.z.unwrap_or(0.0) as f32]);
        let mut offset = [0f32; 12];
        for row in 0..3 {
            offset[4 * row..4 * row + 3].copy_from_slice(&rot[3 * row..3 * row + 3]);
            offset[4 * row + 3] = t[row];
        }
        let mode = match options.mode.unwrap_or(AttachMode::Follow) {
            AttachMode::Follow => game_core::attach::AttachMode::Follow,
            AttachMode::Upright => game_core::attach::AttachMode::Upright,
            AttachMode::Position => game_core::attach::AttachMode::Position,
            AttachMode::ModelTurn => game_core::attach::AttachMode::ModelTurn,
            AttachMode::Scaled => game_core::attach::AttachMode::Scaled,
            AttachMode::PositionScaled => game_core::attach::AttachMode::PositionScaled,
        };
        if again {
            self.live_end(self.attach_drop(main, &id, child));
        }
        let ask =
            game_core::attach::AttachAsk { child: c.address, parent: pa.address, bone: bone.to_owned(), mode, offset };
        let Some(slot) = game_core::attach::bind(main, &ask) else {
            self.attach_refused(
                &id,
                &c.type_name,
                "the game's side took no slot (no model bind now, or no memory for the request)",
            );
            return Ok(false);
        };
        let what = format!(
            "{} to {}'s {bone}",
            if c.type_name.is_empty() { "an actor" } else { &c.type_name },
            if pa.type_name.is_empty() { "actor" } else { &pa.type_name }
        );
        let owner = id.clone();
        let live = self.live_add(main, &id, format!("an attachment: {what}"), move |s, main| {
            s.attach_drop(main, &owner, child);
        });
        self.actors.borrow_mut().attachments.push(Attachment {
            owner: id,
            slot,
            child,
            parent,
            ending: false,
            what,
            live,
        });
        Ok(true)
    }

    fn detach(&self, cx: &mut CallCx<'_>, child: Handle) -> ApiResult<bool> {
        let main = cx.main()?;
        // (an attachment the game ended is gone here, as `attached` says: false whenever the row would go)
        self.attach_sweep(main);
        Ok(self.live_end(self.attach_drop(main, cx.mod_id, child)))
    }

    fn attached(&self, cx: &mut CallCx<'_>, child: Handle) -> ApiResult<bool> {
        let main = cx.main()?;
        let s = self.actors.borrow();
        let Some(a) = s.attachments.iter().find(|a| &a.owner == cx.mod_id && !a.ending && a.child == child) else {
            return Ok(false);
        };
        Ok(matches!(
            game_core::attach::poll(main, a.slot),
            game_core::attach::AttachState::Asked | game_core::attach::AttachState::Made
        ))
    }

    fn pose(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<Option<Vec<BoneState>>> {
        self.pose_read(cx, actor)
    }

    fn pose_bone(&self, cx: &mut CallCx<'_>, actor: Handle, pose: &BonePose) -> ApiResult<bool> {
        Services::pose_bone(self, cx, actor, pose)
    }

    fn set_pose(&self, cx: &mut CallCx<'_>, actor: Handle, bones: &[BonePose]) -> ApiResult<bool> {
        self.pose_set(cx, actor, bones)
    }

    fn clear_pose(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<bool> {
        self.pose_clear(cx, actor)
    }

    fn freeze(&self, cx: &mut CallCx<'_>, actor: Handle, frozen: bool) -> ApiResult<bool> {
        self.pose_freeze(cx, actor, frozen)
    }

    fn direct(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<bool> {
        self.direct_actor(cx, actor)
    }

    fn let_go(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<bool> {
        self.direct_end(cx, actor)
    }

    fn materials(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<Option<Vec<MaterialState>>> {
        self.materials_read(cx, actor)
    }

    fn set_material_visible(
        &self,
        cx: &mut CallCx<'_>,
        actor: Handle,
        material: &str,
        visible: bool,
    ) -> ApiResult<bool> {
        self.material_set_visible(cx, actor, material, visible)
    }

    fn anim_slots(&self, _cx: &mut CallCx<'_>) -> ApiResult<AnimSlots> {
        Ok(Self::anim_slots_value())
    }

    fn animation(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<Option<Vec<AnimationSlot>>> {
        self.animation_read(cx, actor)
    }

    fn face_names(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<Option<Vec<String>>> {
        self.anim_face_names(cx, actor)
    }

    fn sounds(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<Option<Vec<String>>> {
        let main = cx.main()?;
        Ok(game_core::actors::find(main, game_handle(actor)).and_then(|a| game_core::sounds::keys(a.address)))
    }

    fn play_sound(&self, cx: &mut CallCx<'_>, actor: Handle, key: &str) -> ApiResult<bool> {
        self.play_sound_of(cx, actor, key)
    }

    fn play(
        &self,
        cx: &mut CallCx<'_>,
        actor: Handle,
        slot: i64,
        name: &str,
        options: &AnimPlayOptions,
    ) -> ApiResult<bool> {
        self.anim_play(cx, actor, slot, name, options)
    }

    fn stop_animation(
        &self,
        cx: &mut CallCx<'_>,
        actor: Handle,
        slot: i64,
        options: &AnimPlayOptions,
    ) -> ApiResult<bool> {
        self.anim_stop(cx, actor, slot, options)
    }

    fn expression(&self, cx: &mut CallCx<'_>, actor: Handle, name: &str, options: &AnimPlayOptions) -> ApiResult<bool> {
        self.anim_expression(cx, actor, name, options)
    }

    fn set_anim_rate(&self, cx: &mut CallCx<'_>, actor: Handle, slot: i64, rate: f64) -> ApiResult<bool> {
        self.anim_set_rate(cx, actor, slot, rate)
    }

    fn clear_anim_rate(&self, cx: &mut CallCx<'_>, actor: Handle, options: &AnimRateOptions) -> ApiResult<bool> {
        self.anim_clear_rate(cx, actor, options)
    }

    fn set_anim_var(&self, cx: &mut CallCx<'_>, actor: Handle, name: &str, value: &Json) -> ApiResult<bool> {
        self.anim_set_var(cx, actor, name, value)
    }

    fn set_animation_rules(
        &self,
        cx: &mut CallCx<'_>,
        rules: &[AnimationRule],
        options: &AnimationRuleOptions,
    ) -> ApiResult<bool> {
        self.anim_set_rules(cx, rules, options)
    }

    fn clear_animation_rules(&self, cx: &mut CallCx<'_>, options: &AnimationRuleOptions) -> ApiResult<bool> {
        self.anim_clear_rules(cx, options)
    }

    fn answer(
        &self,
        cx: &mut CallCx<'_>,
        query: BehaviourQuery,
        filter: &AnswerFilter,
        r#fn: CallbackId,
    ) -> ApiResult<()> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        if filter.r#type.is_none() && filter.type_prefix.is_none() && filter.file.is_none() && filter.key.is_none() {
            return Err(ApiError::argument(
                "the filter names a type, a typePrefix, a file or a key: a hook is called only for the actors it is about",
            ));
        }
        let mut f = filter.clone();
        if let Some(t) = &filter.r#type {
            f.r#type = Some(
                if t.contains(':') { self.content_resolve(&id, t) } else { text_ok(t).then(|| t.clone()) }.ok_or_else(
                    || {
                        ApiError::argument(format!(
                            "filter.type is an actor's type of 1 to {} bytes, or :id for one of the mod's own",
                            TEXT_CAP - 1
                        ))
                    },
                )?,
            );
        }
        if let Some(t) = &filter.file {
            f.file = Some(
                if t.contains(':') { self.content_resolve(&id, t) } else { text_ok(t).then(|| t.clone()) }.ok_or_else(
                    || {
                        ApiError::argument(format!(
                            "filter.file is an actor file's name of 1 to {} bytes, or :id for one of the mod's own",
                            TEXT_CAP - 1
                        ))
                    },
                )?,
            );
        }
        if filter.type_prefix.as_deref().is_some_and(|p| !text_ok(p)) {
            return Err(ApiError::argument(format!("filter.typePrefix is 1 to {} bytes", TEXT_CAP - 1)));
        }
        if filter.key.as_deref().is_some_and(|k| !text_ok(k)) {
            return Err(ApiError::argument("filter.key is an actor's key (ActorInfo.key)"));
        }
        let q = match query {
            BehaviourQuery::IsDead => game_core::queries::Query::Dead,
            BehaviourQuery::IsThrown => game_core::queries::Query::Thrown,
            BehaviourQuery::IsPutAway => game_core::queries::Query::Put,
        };
        if !game_core::queries::has(q) {
            return Err(ApiError::new(
                ErrorClass::NotAvailable,
                format!("this game build has no query {} to answer", query.name()),
            ));
        }
        {
            let s = self.actors.borrow();
            if s.hooks.iter().filter(|h| h.owner == id).count() >= HOOKS_PER_MOD || s.hooks.len() >= HOOKS_MAX {
                return Err(ApiError::limit(format!(
                    "a mod has at most {HOOKS_PER_MOD} answer hooks at once, the mods together {HOOKS_MAX} (stop one first)"
                )));
            }
        }
        let owner = id.clone();
        let live = self.live_add(main, &id, format!("an answer hook ({})", query.name()), move |s, _| {
            s.actor_hook_drop(&owner, r#fn);
        });
        self.actors.borrow_mut().hooks.push(Hook { owner: id, cb: r#fn, query: q, filter: f, live });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `player.setSpeedRate`: 0.25 to 4; outside play false; each mod holds its own rates (one on every path, one a
    /// gait) and the core is given their products; a mod's call again changes its rate; its clear (of a gait, or of
    /// all) or its stop takes its rates out and leaves the others'; a gait where none is classed (another build) is
    /// false.
    #[test]
    fn links_speed_rates_are_each_mods_own_and_multiply() {
        let main = MainThread::for_tests();
        let mut s = crate::services::Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let (a, b) = (ModId::new("local/a"), ModId::new("local/b"));
        let rates = game_core::debug::mod_speed_rates;
        host_sys::fake::set_build("t", game_core::layout::debug::SPEEDS_BUILD);
        game_core::debug::set_mod_speed_rates(1.0, [1.0; 3]);
        for bad in [0.2, 4.5, f64::NAN, f64::INFINITY, -1.0] {
            let e = s.speed_rate_take(&main, &a, bad, None, true).expect_err("out of bounds");
            assert_eq!(e.class, ErrorClass::Argument, "{bad}");
        }
        assert!(!s.speed_rate_take(&main, &a, 2.0, None, false).unwrap(), "outside play: false");
        assert_eq!(rates(), (1.0, [1.0; 3]), "nothing held outside play");
        assert!(s.speed_rate_take(&main, &a, 2.0, None, true).unwrap());
        assert!(s.speed_rate_take(&main, &b, 0.5, None, true).unwrap(), "another mod's rate: no error");
        assert!(s.speed_rate_take(&main, &b, 1.5, Some(Gait::Sprint), true).unwrap(), "b's sprint");
        assert!(s.speed_rate_take(&main, &a, 2.0, Some(Gait::Sprint), true).unwrap(), "a's sprint");
        assert_eq!(rates(), (1.0, [1.0, 1.0, 3.0]), "2 x 0.5 on every path, 1.5 x 2 while he sprints");
        assert!(s.speed_rate_take(&main, &a, 4.0, None, true).unwrap(), "a's call again changes its rate");
        assert_eq!(rates().0, 2.0);
        assert_eq!(s.actors.borrow().speed_holds.len(), 4, "a hold a mod and a gait");
        // (a load: false, as any call outside play; the holds stay)
        assert!(!s.speed_rate_take(&main, &b, 3.0, None, false).unwrap());
        // (by gait the whole of the mods' rates: every path's 2 times the gait's, 4 at most)
        assert_eq!(rates(), (2.0, [2.0, 2.0, 4.0]), "the holds survive the load");
        assert!(game_core::debug::gait_wanted(), "a mod holds a rate for a gait");
        assert!(s.speed_rates_clear(&a, Some(Gait::Sprint)), "a's sprint cleared");
        assert!(!s.speed_rates_clear(&a, Some(Gait::Walk)), "a holds no walk's rate");
        assert_eq!(rates(), (2.0, [2.0, 2.0, 3.0]), "b's sprint left");
        assert!(s.speed_rate_take(&main, &a, 0.5, Some(Gait::Run), true).unwrap());
        assert!(s.speed_rates_clear(&a, None), "all of a's");
        assert_eq!(rates(), (0.5, [0.5, 0.5, 0.75]), "b's alone");
        assert!(!s.speed_rates_clear(&a, None), "nothing left of a's");
        assert!(s.speed_rate_take(&main, &a, 2.0, Some(Gait::Walk), true).unwrap());
        s.mod_stopped(&main, &a);
        assert_eq!(rates(), (0.5, [0.5, 0.5, 0.75]), "a's stop takes its rates out, b's stay");
        s.mod_stopped(&main, &b);
        assert_eq!(rates(), (1.0, [1.0; 3]), "b's stop lets go of the rest");
        assert!(s.actors.borrow().speed_holds.is_empty());
        assert!(!game_core::debug::gait_wanted(), "no rate for a gait, no mod requiring it: nothing classed");
        // (many mods' rates: 64 holds of 4x are 4x, not an overflow back to 1x; 64 of 4x on every path and 64 of 0.25x
        //  for the run cancel while he runs)
        let many: Vec<ModId> = (0..64).map(|i| ModId::new(format!("local/m{i}"))).collect();
        for id in &many {
            assert!(s.speed_rate_take(&main, id, 4.0, None, true).unwrap());
        }
        assert_eq!(rates(), (4.0, [4.0; 3]), "64 x 4x");
        for id in &many {
            assert!(s.speed_rate_take(&main, id, 0.25, Some(Gait::Run), true).unwrap());
        }
        assert_eq!(rates(), (4.0, [4.0, 1.0, 4.0]), "the run's cancel the ones on every path");
        for id in &many {
            s.mod_stopped(&main, id);
        }
        assert_eq!(rates(), (1.0, [1.0; 3]));
        // (a running mod that requires the gait wants it; once it stops, none does)
        let reader = ModId::new("local/reader");
        let m = crate::manifest::parse(
            br#"{"id":"local/reader","name":"R","version":"1.0.0","requires":["player.state.gait"]}"#,
            crate::manifest::Reader::Player,
        )
        .unwrap();
        s.set_manifest(&reader, Some(std::sync::Arc::new(m)));
        s.running.borrow_mut().insert(reader.clone(), false);
        s.gait_wanted_publish();
        assert!(game_core::debug::gait_wanted(), "a mod requires player.state.gait");
        s.running.borrow_mut().remove(&reader);
        s.gait_wanted_publish();
        assert!(!game_core::debug::gait_wanted());
        // (another build: no gait is classed there, so a rate for one is false; one on every path is taken)
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!s.speed_rate_take(&main, &a, 2.0, Some(Gait::Run), true).unwrap());
        assert!(s.speed_rate_take(&main, &a, 2.0, None, true).unwrap());
        s.mod_stopped(&main, &a);
        assert_eq!(rates(), (1.0, [1.0; 3]));
    }

    #[test]
    fn a_stopped_mods_kill_is_dropped_and_only_its_tag_taken_back() {
        let s = crate::services::Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        s.actors.borrow_mut().pending_kills = vec![kill("local/a", 3), kill("local/b", 4)];
        s.actors_gone(&ModId::new("local/a"));
        let st = s.actors.borrow();
        assert_eq!(st.pending_kills.iter().map(|k| k.tag).collect::<Vec<_>>(), [4], "the other mod's kill goes on");
        assert_eq!(st.cancel_kills, [3], "only the stopped mod's hits are taken back");
    }

    fn kill(owner: &str, tag: u32) -> PlayerKill {
        PlayerKill { owner: ModId::new(owner), tag, link: 0x1000, wait: 1, hits: 1, setup: None }
    }

    /// Services with these mods running, each granted `grants`.
    fn running(main: &MainThread, ids: &[&str], grants: &[&str]) -> Services {
        use crate::manifest::{Reader, parse};
        let mut s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        for id in ids {
            let json = format!(r#"{{"id":"{id}","name":"M","version":"1.0.0"}}"#);
            let m = std::sync::Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            let g = crate::perms::Grants::from_names(grants.iter().copied());
            s.mod_starting(main, &ModId::new(*id), &m, &g, false);
        }
        s
    }

    #[test]
    fn a_runners_kill_is_taken_back_when_its_mod_stops_first() {
        // (the runner's own stop has not come, so `actors_gone` did not see its kill)
        let main = MainThread::for_tests();
        let mut s = running(&main, &["local/a", "local/b"], &["state.write"]);
        s.perms.get_mut().runner_of("tests:local/a", "local/a", crate::perms::Grants::default());
        s.actors.get_mut().pending_kills = vec![kill("tests:local/a", 3), kill("local/b", 4)];
        s.kills_lost();
        assert_eq!(s.actors.get_mut().pending_kills.len(), 2, "both mods run: both kills go on");
        s.mod_stopped(&main, &ModId::new("local/a"));
        s.kills_lost();
        let st = s.actors.get_mut();
        assert_eq!(st.pending_kills.iter().map(|k| k.tag).collect::<Vec<_>>(), [4], "the running mod's kill goes on");
        assert_eq!(st.cancel_kills, [3], "the runner's hits alone are taken back");
    }

    #[test]
    fn a_runners_setup_write_is_made_with_its_setups_grants_while_its_run_goes_on() {
        // (`game.setPosition` in the tests of a mod without `state.write`: the setup holds it only during the call, and
        // the write is made at the frame's end)
        const RUNNER: &str = "tests:local/a";
        let main = MainThread::for_tests();
        let runner = ModId::new(RUNNER);
        let to = |x: f32| {
            let mut w = ActorWrite::new(WriteTarget::Address(0x1000));
            w.pos = Some([x, 0.0, 0.0]);
            w
        };
        let state_write = || crate::perms::Grants::from_names(["state.write"]);
        let queue = |s: &mut Services, id: &ModId, in_setup: bool, x: f32| {
            s.perms.get_mut().runner_setup(RUNNER, in_setup);
            assert_eq!(s.queue_write(&main, id, Permission::StateWrite, to(x)), Ok(true));
            s.perms.get_mut().runner_setup(RUNNER, false);
        };
        let due = |s: &mut Services| s.actor_writes_due().iter().map(|w| w.pos.unwrap()[0]).collect::<Vec<_>>();

        let mut s = running(&main, &["local/a"], &[]);
        s.perms.get_mut().runner_of(RUNNER, "local/a", state_write());
        queue(&mut s, &runner, true, 1.0);
        queue(&mut s, &runner, false, 2.0);
        assert_eq!(due(&mut s), [1.0], "the setup's, not the test's own, nor the two merged");
        queue(&mut s, &runner, true, 1.0);
        queue(&mut s, &runner, true, 2.0);
        assert_eq!(due(&mut s), [2.0], "one setup's are merged");
        // (another run of the same mod's tests: the same id, not the setup that queued it)
        queue(&mut s, &runner, true, 3.0);
        s.perms.get_mut().runner_of(RUNNER, "local/a", state_write());
        assert!(due(&mut s).is_empty(), "the run that queued it is over");
        queue(&mut s, &runner, true, 4.0);
        s.perms.get_mut().gone(RUNNER);
        assert!(due(&mut s).is_empty(), "the runner is gone");

        let mut s = running(&main, &["local/a"], &["state.write"]);
        s.perms.get_mut().runner_of(RUNNER, "local/a", crate::perms::Grants::default());
        queue(&mut s, &ModId::new("local/a"), false, 5.0);
        queue(&mut s, &runner, false, 6.0);
        assert_eq!(due(&mut s), [5.0, 6.0], "a mod that holds the grant: its own, and its tests'");
        for (in_setup, x) in [(true, 7.0), (false, 8.0), (true, 9.0)] {
            queue(&mut s, &runner, in_setup, x);
        }
        assert_eq!(due(&mut s).last(), Some(&9.0), "the last written is the last made");
    }

    #[test]
    fn the_last_write_to_an_actor_is_the_last_made_however_it_is_named_and_whoever_wrote_between() {
        const LINK: u64 = 0x1000;
        let main = MainThread::for_tests();
        let mut s = running(&main, &["local/a", "local/b"], &["state.write", "actors.write"]);
        let (a, b) = (ModId::new("local/a"), ModId::new("local/b"));
        let listed = WriteTarget::Listed(game_core::actors::Handle { id: 1, generation: 1 });
        let to = |target, x: f32, exact| {
            let mut w = ActorWrite::new(target);
            w.pos = Some([x, 0.0, 0.0]);
            w.exact = exact;
            w
        };
        let queue = |s: &Services, id: &ModId, perm, w| {
            assert_eq!(s.queue_write_at(&main, id, None, perm, Some(LINK), w), Ok(true));
        };
        let due =
            |s: &mut Services| s.actor_writes_due().iter().map(|w| (w.pos.unwrap()[0], w.exact)).collect::<Vec<_>>();
        let by_address = WriteTarget::Address(LINK);
        // (`player.setPosition`, `actors.setPosition` of his handle, `player.setPosition`)
        queue(&s, &a, Permission::StateWrite, to(by_address, 1.0, false));
        queue(&s, &a, Permission::ActorsWrite, to(listed, 2.0, false));
        queue(&s, &a, Permission::StateWrite, to(by_address, 3.0, false));
        assert_eq!(due(&mut s).last(), Some(&(3.0, false)), "not merged into the first, which the second follows");
        // (another mod's between two of one mod's)
        queue(&s, &a, Permission::StateWrite, to(by_address, 1.0, false));
        queue(&s, &b, Permission::StateWrite, to(by_address, 2.0, false));
        queue(&s, &a, Permission::StateWrite, to(by_address, 3.0, false));
        assert_eq!(due(&mut s).last(), Some(&(3.0, false)), "nor past another mod's");
        // (merged: how the position is set is the later one's, both ways)
        for exact in [true, false] {
            queue(&s, &a, Permission::StateWrite, to(by_address, 1.0, !exact));
            queue(&s, &a, Permission::StateWrite, to(by_address, 2.0, exact));
            assert_eq!(due(&mut s), [(2.0, exact)]);
        }
        // (a write with no position leaves the one before it as it was)
        queue(&s, &a, Permission::ActorsWrite, to(listed, 1.0, true));
        let mut turned = ActorWrite::new(listed);
        turned.rot = Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        queue(&s, &a, Permission::ActorsWrite, turned);
        assert_eq!(due(&mut s), [(1.0, true)]);
    }

    #[test]
    fn a_runners_answers_are_asked_right_after_its_mods() {
        let main = MainThread::for_tests();
        let mut s = running(&main, &["local/a", "local/b"], &[]);
        let order = |s: &Services| s.answer_order().iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(order(&s), ["local/a", "local/b"]);
        s.perms.get_mut().runner_of("tests:local/a", "local/a", crate::perms::Grants::default());
        assert_eq!(order(&s), ["local/a", "tests:local/a", "local/b"]);
    }

    #[test]
    fn a_kill_is_hit_again_every_ten_frames_until_link_falls_and_waits_while_he_is_hidden() {
        const LINK: u64 = 0x1000;
        let kill =
            |wait, hits| PlayerKill { owner: ModId::new("local/test"), tag: 1, link: LINK, wait, hits, setup: None };
        let mut k = kill(PLAYER_KILL_EVERY, 1);
        // (the first hit was asked for at the call: nine frames wait, the tenth hits again; the caller counts it)
        for _ in 1..PLAYER_KILL_EVERY {
            assert_eq!(player_kill_next(Some(LINK), Some(4), true, false, &mut k), Some(false));
        }
        assert_eq!(player_kill_next(Some(LINK), Some(4), true, false, &mut k), Some(true));
        assert_eq!(k.hits, 1, "not counted until it is queued");
        // outside play, and while the game shows no Link (a pause, a menu), it waits however long
        for _ in 0..600 {
            assert_eq!(player_kill_next(Some(LINK), Some(4), false, false, &mut k), Some(false));
            assert_eq!(player_kill_next(None, None, false, false, &mut k), Some(false));
        }
        assert_eq!(player_kill_next(Some(LINK), Some(4), true, false, &mut k), Some(true));
        // he fell; another Link (a new session or map); the title: done
        assert_eq!(player_kill_next(Some(LINK), Some(0), true, false, &mut k), None);
        assert_eq!(player_kill_next(Some(0x2000), Some(4), true, false, &mut k), None);
        assert_eq!(player_kill_next(Some(LINK), Some(4), true, true, &mut k), None);
        // his life unread: it waits
        assert_eq!(player_kill_next(Some(LINK), None, true, false, &mut kill(1, 1)), Some(false));
        // the hits run out
        assert_eq!(player_kill_next(Some(LINK), Some(4), true, false, &mut kill(1, PLAYER_KILL_HITS)), None);
    }

    fn info(ty: &str, x: f64) -> ActorInfo {
        ActorInfo {
            actor: Handle { ty: HandleType::Actor as u16, id: 1, generation: 1 },
            key: "1.1".into(),
            r#type: ty.into(),
            file: "F".into(),
            position: Some(Vec3 { x, y: 0.0, z: 0.0 }),
            life: None,
            max_life: None,
            rotation: None,
            scale: None,
            velocity: None,
            speed: None,
            on_ground: None,
            visible: None,
            lift: None,
            target: None,
            behaviour: None,
            directed_by: None,
            frame: 0,
        }
    }

    #[test]
    fn a_query_matches_by_type_prefix_and_distance() {
        let a = info("Enemy_Octorok", 3.0);
        let mut q = ActorQuery { type_prefix: Some("Enemy_".into()), ..ActorQuery::default() };
        assert!(query_matches(&a, &q));
        q.near = Some(crate::bindings::ActorNear {
            position: Some(crate::bindings::ActorPoint { x: Some(0.0), y: Some(0.0), z: Some(0.0) }),
            within: Some(2.0),
        });
        assert!(!query_matches(&a, &q), "3 m away, within 2");
        q.near.as_mut().unwrap().within = Some(3.0);
        assert!(query_matches(&a, &q));
    }
}
