//! Link, read-only: whether he is in play, where he stands and moves, which way he faces, his life, rupees, tokens and
//! pieces of heart. The control bridge's samples and the mods' `player.state()` read here.
//!
//! Made for the acquire phase as [`crate::state`] is: bounded guest reads, no lock, no allocation, no call into the
//! game, any thread. Link's actor is the one his last update handed over ([`seen`], from his update's site, on
//! whichever job worker updates him); it is used only when that update was within [`crate::state::PLAYER_PRESENT_NS`]
//! and the actor still is Link (his vtable, and his components' movement pointing back at him), so an actor a
//! background thread deleted since reads as Link absent, not as another object's floats.
//!
//! What may be mid-update: the job worker that updates Link is not proven joined at the phase, and the background
//! threads run through it. Each field is read whole and checked: the position's three floats are copied at once and
//! must be finite and within 1e6 m (a torn or freed actor's floats are not), the flags are read as [`crate::flags`]
//! reads them. A position can still be one frame's x with the next frame's z if Link's update overlaps the read;
//! nothing here tells that apart. A field that cannot be read is `None`, never a guess.
//!
//! One write besides: [`lock_on_link_update`], Link's lock-on blocked by the mods, which his own update makes on his
//! thread through the game's own clear (`player.blockLockOn`).

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, AtomicU64, Ordering, fence};

use crate::flags::{FlagKind, GameData};
use crate::layout::player as layout;
use crate::locations::Location;
use crate::mem;
use crate::state::PLAYER_PRESENT_NS;

/// The fields this service reads, as bits of [`features`].
pub mod field {
    /// Whether Link is in play.
    pub const PRESENT: u32 = 1 << 0;
    /// His position.
    pub const POS: u32 = 1 << 1;
    /// His character controller's body's linear velocity.
    pub const VEL: u32 = 1 << 2;
    /// His life.
    pub const LIFE: u32 = 1 << 3;
    /// His most life.
    pub const MAX_LIFE: u32 = 1 << 4;
    /// His rupees.
    pub const RUPEES: u32 = 1 << 5;
    /// The wallet's size.
    pub const WALLET: u32 = 1 << 6;
    /// His facing.
    pub const FACING: u32 = 1 << 7;
    /// His Gold Skulltula tokens.
    pub const TOKENS: u32 = 1 << 8;
    /// The pieces of heart he found in all.
    pub const PIECES: u32 = 1 << 9;
    /// The highest y he reached since he last stood on the ground.
    pub const AIR_PEAK: u32 = 1 << 10;
    /// What he is locked on to ([`super::target`]).
    pub const TARGET: u32 = 1 << 11;
    /// What Navi attends to ([`super::attention`]).
    pub const ATTENTION: u32 = 1 << 12;
    /// Whether he rolls ([`crate::roll::is_rolling`]).
    pub const ROLLING: u32 = 1 << 13;
    /// All of them.
    pub const ALL: u32 = (1 << 14) - 1;
}

/// The fields this build can provide, as [`field`] bits (`game_player_features`): every one, on this game; his air
/// peak where the build names the life components' class, which tells his life component; what he is locked on to
/// where it names the attention system's variable; what Navi attends to where it names her owner and her class; whether
/// he rolls where the build's actions' numbers are known.
#[must_use]
pub fn features() -> u32 {
    let mut f = field::ALL;
    if Location::rules_lifeVtable.addr() == 0 {
        f &= !field::AIR_PEAK;
    }
    if Location::player_attention.addr() == 0 {
        f &= !field::TARGET;
    }
    if Location::player_naviOwner.addr() == 0 || Location::player_naviClass.addr() == 0 {
        f &= !field::ATTENTION;
    }
    if !crate::roll::known() {
        f &= !field::ROLLING;
    }
    f
}

/// Link now, as [`read`] reads him. A field that was not read is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Player {
    /// Link is in play: updated within [`PLAYER_PRESENT_NS`], and his actor still his.
    pub present: bool,
    /// His position: metres, the game's axes (only while present).
    pub pos: Option<[f32; 3]>,
    /// His character controller's body's velocity, metres a second (only while present).
    pub vel: Option<[f32; 3]>,
    /// His life, quarter hearts.
    pub life: Option<i64>,
    /// His most life, quarter hearts.
    pub max_life: Option<i64>,
    /// His rupees.
    pub rupees: Option<i64>,
    /// How many rupees his wallet holds (`None` while the game has not set it: 0).
    pub wallet: Option<i64>,
    /// His facing, degrees in [-180, 180): 0 toward +z, 90 toward +x.
    pub facing: Option<f64>,
    /// His Gold Skulltula tokens (the pouch's count, every 2 s: [`progress`]).
    pub tokens: Option<i64>,
    /// The pieces of heart he found in all (likewise).
    pub pieces: Option<i64>,
    /// The highest y he reached since he last stood on the ground, metres (his y while he stands): where the game
    /// measures a fall from (only while present).
    pub air_peak: Option<f32>,
}

/// The player update is the sole writer. The sequence is odd while publishing the actor, serial, time and
/// air peak together. Readers needing a pair or the whole identity check that the sequence stayed even.
struct LastSeen {
    seq: AtomicU32,
    actor: AtomicU64,
    /// Zero if the serial could not be read, otherwise one plus the observed u32.
    serial: AtomicU64,
    ns: AtomicI64,
    /// Float bits with bit 32 set when the peak was available.
    peak: AtomicU64,
}

impl LastSeen {
    const fn new() -> Self {
        Self {
            seq: AtomicU32::new(0),
            actor: AtomicU64::new(0),
            serial: AtomicU64::new(0),
            ns: AtomicI64::new(0),
            peak: AtomicU64::new(0),
        }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static LAST_SEEN: LastSeen = LastSeen::new();

// (a fake game's memory and clock are its thread's, and so is its Link: the tests run fake games side by side)
#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static LAST_SEEN: LastSeen = const { LastSeen::new() };
}

fn with_seen<R>(f: impl FnOnce(&LastSeen) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&LAST_SEEN)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        LAST_SEEN.with(f)
    }
}
/// [`progress`]'s counts, -1 until counted.
static TOKENS: AtomicI32 = AtomicI32::new(-1);
static PIECES: AtomicI32 = AtomicI32::new(-1);

/// His Gold Skulltula tokens and the pieces of heart he found, `None` each not known (`game_player_progress`):
/// counted on the game's thread every 2 s (a call into the game, the pouch's count, which no acquire-phase read may
/// make), kept here for [`read`] (any thread).
pub fn progress(tokens: Option<u32>, pieces: Option<u32>) {
    let v = |n: Option<u32>| n.map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX));
    TOKENS.store(v(tokens), Ordering::Relaxed);
    PIECES.store(v(pieces), Ordering::Relaxed);
}

/// Link's update after the movement and player checks (`game_player_seen`). Sample the serial while the
/// verified actor is live on its own thread, alongside the air peak its life component updates on this thread.
/// A deferred request must never take a new occupant's serial from an old observation.
pub fn seen(actor: u64) {
    let serial = crate::layout::actors::SERIAL.read(actor).map_or(0, |v| u64::from(v) + 1);
    let peak = air_peak_now(actor).map_or(0, |y| (1 << 32) | u64::from(y.to_bits()));
    let now = host_sys::time::now_ns();
    with_seen(|p| {
        let s = p.seq.load(Ordering::Relaxed);
        p.seq.store(s.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        p.actor.store(actor, Ordering::Relaxed);
        p.serial.store(serial, Ordering::Relaxed);
        p.peak.store(peak, Ordering::Relaxed);
        p.ns.store(now, Ordering::Release);
        p.seq.store(s.wrapping_add(2), Ordering::Release);
    });
}

/// When Link's update last ran, the host's clock in ns (`game_player_seen_ns`): `None` never.
#[must_use]
pub fn seen_ns() -> Option<i64> {
    Some(with_seen(|l| l.ns.load(Ordering::Acquire))).filter(|&t| t != 0)
}

/// A pointer field to follow: read whole, 8-aligned, not 0 (a torn record's is anything).
fn ptr_at(base: u64, f: mem::Field<u64>) -> Option<u64> {
    f.read_ptr(base).filter(|p| p & 7 == 0)
}

/// Three floats at `base + off`, when each is finite and within `limit`.
fn floats_at(base: u64, off: u64, limit: f32) -> Option<[f32; 3]> {
    let mut b = [0u8; 12];
    if !mem::read_bytes(base, off, &mut b) {
        return None;
    }
    let v: [f32; 3] =
        core::array::from_fn(|i| f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]));
    v.iter().all(|x| x.is_finite() && x.abs() <= limit).then_some(v)
}

/// His controller's body's linear velocity, for host code that has Link's actor in hand (`game_player_vel`): finite,
/// within 1e4 m/s, `None` when not read.
#[must_use]
pub fn vel(actor: u64) -> Option<[f32; 3]> {
    floats_at(cct_body(actor)?, layout::BODY_VELOCITY_AT, 1e4)
}

/// His character controller's body (the one [`vel`] reads), `None` when not found.
pub(crate) fn cct_body(actor: u64) -> Option<u64> {
    let mut p = ptr_at(actor, layout::COMPONENTS)?;
    for f in layout::CCT_CHAIN {
        p = ptr_at(p, f)?;
    }
    // (a character controller: its class's ChangePosition is the game's)
    let vtable = ptr_at(p, layout::CCT_VTABLE)?;
    let method = layout::CCT_METHOD.read(vtable)?;
    let expected = Location::actors_cctChangePosition.addr();
    if expected == 0 || method != expected {
        return None;
    }
    ptr_at(p, layout::CCT_BODY)
}

/// His position, for host code that has Link's actor in hand (`game_player_pos`): finite, within 1e6 m, `None` when
/// not read.
#[must_use]
pub fn pos(actor: u64) -> Option<[f32; 3]> {
    if actor == 0 {
        return None;
    }
    floats_at(actor, layout::POS_AT, 1e6)
}

/// His life component, where his air peak is kept: the life components' class, and its internal damage calculator's
/// actor him (`None` for another actor, a freed one, or a build whose class is not named).
fn air_peak_home(actor: u64) -> Option<u64> {
    let components = ptr_at(actor, layout::COMPONENTS)?;
    let life = ptr_at(components, layout::COMPONENTS_LIFE)?;
    let class = Location::rules_lifeVtable.addr();
    (class != 0 && layout::ACTOR_VTABLE.read(life) == Some(class) && layout::AIR_PEAK_ACTOR.read(life) == Some(actor))
        .then_some(life)
}

/// The life component's air peak now, on the thread updating him: finite, within 1e6 m.
fn air_peak_now(actor: u64) -> Option<f32> {
    let life = air_peak_home(actor)?;
    layout::AIR_PEAK_Y.read(life).filter(|y| y.is_finite() && y.abs() <= 1e6)
}

/// The highest y he reached since he last stood on the ground, metres, for host code that has Link's actor in hand
/// (`game_player_air_peak`): his y while he stands; finite, within 1e6 m. As his last update's site sampled it on his
/// own thread ([`seen`]), for `actor` only: `None` when it was not read there, was sampled for another actor, or a
/// sample was being written through every look. No guest memory is read here.
#[must_use]
pub fn air_peak(actor: u64) -> Option<f32> {
    with_seen(|p| {
        for _ in 0..4 {
            let s = p.seq.load(Ordering::Acquire);
            if s & 1 == 1 {
                core::hint::spin_loop();
                continue;
            }
            let (a, v) = (p.actor.load(Ordering::Relaxed), p.peak.load(Ordering::Relaxed));
            fence(Ordering::Acquire);
            if p.seq.load(Ordering::Relaxed) == s {
                let bits = u32::try_from(v & 0xffff_ffff).unwrap_or(0);
                return (actor != 0 && a == actor && v >> 32 == 1).then(|| f32::from_bits(bits));
            }
        }
        None
    })
}

/// His player object, where the point his fall is measured from is kept: its actor him (`None` for another actor's or a
/// freed one).
fn fall_start_home(actor: u64) -> Option<u64> {
    let components = ptr_at(actor, layout::COMPONENTS)?;
    let player = ptr_at(components, layout::COMPONENTS_PLAYER)?;
    (layout::PLAYER_ACTOR.read(player) == Some(actor)).then_some(player)
}

/// Link's air peak set to his y now (`game_player_reset_air_peak`): a jump after it peaks from here, and a fall is
/// measured from here, as from where he last stood. Three floats: his life component's air peak and his player
/// object's fall start (the y of its point, and its copy), from which the game makes the air peak again each frame.
/// False, nothing written, when `actor` is not Link's (his life component's calculator or his player object not him)
/// or his y cannot be read, or any of the three may not be written (all three are checked before the first is). For the
/// site `actors.write`, on his own thread before his update reads them (`crate::actors` writes,
/// [`crate::actors::WriteKinds::AIR_PEAK`]): a store from another thread is undone by an update in progress.
#[must_use]
pub fn reset_air_peak_of(actor: u64) -> bool {
    let (Some(p), Some(life), Some(player)) = (pos(actor), air_peak_home(actor), fall_start_home(actor)) else {
        return false;
    };
    let size = core::mem::size_of::<f32>() as u64;
    let writable = [(player, layout::FALL_START_Y), (player, layout::FALL_START_Y2), (life, layout::AIR_PEAK_Y)]
        .iter()
        .all(|&(base, f)| mem::at(base, f.offset(), size).is_some());
    if !writable {
        return false;
    }
    let y = p[1];
    layout::FALL_START_Y.write(player, y) && layout::FALL_START_Y2.write(player, y) && layout::AIR_PEAK_Y.write(life, y)
}

/// His facing from the map's flag, degrees in [-180, 180): 0 toward +z, 90 toward +x (`game_player_facing`).
#[must_use]
pub fn facing(mgr: GameData) -> Option<f64> {
    mgr.float(layout::FLAG_PLAYER_ROT).map(facing_of)
}

/// The map's rotation as Link's facing: the map's points the other way, so + 180, in [-180, 180).
fn facing_of(rot: f32) -> f64 {
    let d = (f64::from(rot) + 360.0) % 360.0;
    (if d < 0.0 { d + 360.0 } else { d }) - 180.0
}

/// An Int flag of his (`layout::player::FLAG_LIFE`, `FLAG_MAX_LIFE`, `FLAG_RUPEES`, `FLAG_MAX_RUPEES`), `None` when
/// not read (`game_player_number`).
#[must_use]
pub fn number(mgr: GameData, flag: u32) -> Option<i64> {
    mgr.number(FlagKind::Int, flag)
}

/// Whether `actor` is Link's actor: his vtable, and his movement pointing back at him, each field read with `read`.
fn is_link_by(actor: u64, read: impl Fn(mem::Field<u64>, u64) -> Option<u64>) -> bool {
    let vtable = Location::actors_vtable.addr();
    if vtable == 0 || read(layout::ACTOR_VTABLE, actor) != Some(vtable) {
        return false;
    }
    let Some(components) = read(layout::COMPONENTS, actor) else { return false };
    let Some(movement) = read(layout::COMPONENTS_MOVEMENT, components) else { return false };
    read(layout::MOVEMENT_ACTOR, movement) == Some(actor)
}

/// The last updated actor while it still is Link and was updated within [`PLAYER_PRESENT_NS`]: bounded reads.
fn now_actor() -> Option<u64> {
    now_actor_by(|f, base| f.read(base))
}

/// [`now_actor`] in copies that never fault (`Field::copy`): for the reads made at any moment, which may meet his
/// records given back by a map change within the presence window ([`target`], [`attention`]); on Windows a plain read
/// of a decommitted page would commit it.
pub(crate) fn now_actor_copied() -> Option<u64> {
    now_actor_by(|f, base| f.copy(base))
}

fn now_actor_by(read: impl Fn(mem::Field<u64>, u64) -> Option<u64>) -> Option<u64> {
    let seen = seen_ns()?;
    let actor = with_seen(|l| l.actor.load(Ordering::Relaxed));
    (host_sys::time::now_ns() - seen < PLAYER_PRESENT_NS && is_link_by(actor, read)).then_some(actor)
}

/// Link's actor while he is present, as [`read`] tells it (`game_player_actor`), `None` when he is not: for code that
/// queues a write to him. Bounded reads, any thread.
#[must_use]
pub fn actor() -> Option<u64> {
    now_actor()
}

/// The identity verified at Link's last update for a deferred operation. Fail closed during publication,
/// after a slot reuse or while the actor is being torn down. Guest reads here are bounded copies.
#[must_use]
pub fn actor_ref() -> Option<crate::actors::ActorRef> {
    use crate::layout::actors as a;
    with_seen(|p| {
        let seq = p.seq.load(Ordering::Acquire);
        if seq & 1 != 0 {
            return None;
        }
        let address = p.actor.load(Ordering::Relaxed);
        let serial = u32::try_from(p.serial.load(Ordering::Relaxed).checked_sub(1)?).ok()?;
        let ns = p.ns.load(Ordering::Relaxed);
        if ns == 0 || !(0..PLAYER_PRESENT_NS).contains(&host_sys::time::now_ns().checked_sub(ns)?) {
            return None;
        }
        if !is_link_by(address, |f, base| f.copy(base))
            || (a::STATE_TEARDOWN_FIRST..=a::STATE_TEARDOWN_LAST).contains(&a::STATE.copy(address)?)
            || a::SERIAL.copy(address)? != serial
        {
            return None;
        }
        fence(Ordering::Acquire);
        (p.seq.load(Ordering::Relaxed) == seq).then_some(crate::actors::ActorRef { address, serial })
    })
}

/// Whether `actor` is Link's, as his last update left it, however long ago: for a site in an actor's own update, which
/// also runs before Link's first look after a pause. Bounded reads.
pub(crate) fn is_links(actor: u64) -> bool {
    actor != 0 && with_seen(|l| l.actor.load(Ordering::Relaxed)) == actor && is_link_by(actor, |f, base| f.read(base))
}

/// The actor Link is locked on to now (Z-targeting), `None` when he is locked on to none, is not present, or the
/// build does not name the attention system: the actor the attention system's lock-on link names
/// ([`layout::ATTENTION_LOCK_ON`]), with its serial, as the game's own QueryAttentionSenderGetCheckIsLockedOn tests it
/// (an id, the handle's the same, an actor there not being torn down, the handle again after the serial: [`linked`]).
/// No lock, any thread, every read a copy that never faults, his presence check ([`now_actor_copied`]) included: the
/// system updates on the game's job threads, so it may be a frame late; a link read while it changes has a handle and
/// an id that do not agree, and reads as none.
#[must_use]
pub fn target() -> Option<crate::actors::ActorRef> {
    now_actor_copied()?;
    let var = Location::player_attention.addr();
    if var == 0 {
        return None;
    }
    let system = mem::copy::<u64>(var, 0).filter(|&p| p != 0 && p & 7 == 0)?;
    linked(system.checked_add(layout::ATTENTION_LOCK_ON)?)
}

/// The actor a link the game keeps on its own threads names now, with its serial: [`crate::rules::link_state`]'s test
/// (the serial read while the handle still names the actor, so a handle given to another actor between the reads is
/// none, not the new actor), in copies that never fault (the game may give the records back meanwhile: on Windows a
/// plain read of a decommitted page would commit it).
fn linked(link: u64) -> Option<crate::actors::ActorRef> {
    match crate::rules::link_state(link, crate::rules::Reads::Copied) {
        crate::rules::Linked::Actor { actor, serial } => Some(crate::actors::ActorRef { address: actor, serial }),
        _ => None,
    }
}

/// The seconds Link's lock-on stays invalid while a block holds ([`lock_on_link_update`]): set again in each of his
/// updates, so any frame shorter than this keeps it invalid. Half a second and a 512th, exactly as an `f32`: a time the
/// game's own behaviour trees are not likely to give, so the release can tell the block's timer from the game's
/// ([`layout::ATTENTION_INVALID_SET`]).
pub const LOCK_ON_BLOCK_SECS: f32 = 0.5 + 1.0 / 512.0;

/// A block of Link's lock-on as his updates make it ([`lock_on_link_update`]).
struct LockOnBlock {
    /// Whether the mods hold a block now: the main thread's, published at the frame's serial point
    /// ([`hold_lock_on_block`]), read by his update.
    held: AtomicBool,
    /// The attention component his update last blocked, 0 none: written by his update only, as the two below.
    blocked: AtomicU64,
    /// The seconds the game's own time (one its action set, not the block's) still had when the block's last update
    /// replaced it, an `f32`'s bits: counted down with the block's timer, given back at the release.
    games_left: AtomicU32,
    /// That time's set time ([`layout::ATTENTION_INVALID_SET`]), an `f32`'s bits: given back with it.
    games_set: AtomicU32,
}

impl LockOnBlock {
    const fn new() -> Self {
        Self {
            held: AtomicBool::new(false),
            blocked: AtomicU64::new(0),
            games_left: AtomicU32::new(0),
            games_set: AtomicU32::new(0),
        }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static LOCK_ON_BLOCK: LockOnBlock = LockOnBlock::new();

// (a fake game's memory is its thread's, and so is its Link's block: the tests run fake games side by side; the main
// thread's step and Link's update are that thread's too)
#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static LOCK_ON_BLOCK: LockOnBlock = const { LockOnBlock::new() };
}

fn with_block<R>(f: impl FnOnce(&LockOnBlock) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&LOCK_ON_BLOCK)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        LOCK_ON_BLOCK.with(f)
    }
}

/// The mods hold a block of Link's lock-on from now while `held` (`player.blockLockOn`): the main thread at the frame's
/// serial point. His update makes it ([`lock_on_link_update`]), on his own thread, from his next one.
pub fn hold_lock_on_block(_main: &game_sites::MainThread, held: bool) {
    with_block(|b| b.held.store(held, Ordering::Relaxed));
}

/// A new fake game's Link holds no block: none held, none made (the fake game, at its world's start).
#[cfg(feature = "fake")]
pub fn fake_reset_lock_on_block() {
    with_block(|b| {
        b.held.store(false, Ordering::Relaxed);
        b.blocked.store(0, Ordering::Relaxed);
        b.games_left.store(0, Ordering::Relaxed);
        b.games_set.store(0, Ordering::Relaxed);
    });
}

/// Whether this build can block Link's lock-on: it names the attention component's class and the game's clear of its
/// candidates (`player.blockLockOn`).
#[must_use]
pub fn block_lock_on_available() -> bool {
    Location::player_attentionClass.addr() != 0 && Location::player_attentionClear.func().is_some()
}

/// Link's attention component, `link` him and `components` his: their [`layout::COMPONENTS_ATTENTION`], of the class
/// `Location::player_attentionClass` names (its first word, as an actor's is its vtable) and with him as its actor
/// (`None` for anything else, a freed one or a build that names no class).
fn attention_component(link: u64, components: u64) -> Option<u64> {
    let class = Location::player_attentionClass.addr();
    if class == 0 {
        return None;
    }
    let component = ptr_at(components, layout::COMPONENTS_ATTENTION)?;
    (layout::ACTOR_VTABLE.read(component) == Some(class) && layout::ATTENTION_ACTOR.read(component) == Some(link))
        .then_some(component)
}

/// Link's update (`crate::debug::player_update`, on his thread; `link` him, `components` his): his lock-on blocked for
/// this frame while the mods hold a block ([`hold_lock_on_block`]), given back once they do not. On his own thread
/// because the game's records are written by the job threads through the frame (no write is made from the main
/// thread), and it is where the game's own BT action that blocks an actor's lock-on runs:
/// OneShotSetTimerInvalidAttentionLockOn, inside the actor's update.
///
/// Held, it does what that action does to an actor's attention component, every frame: the candidates emptied
/// through the game's own clear (`Location::player_attentionClear`, which reads the list and empties it under the
/// list's mutex: the attention system adds to it on its own thread), and the lock-on invalid timer set to
/// [`LOCK_ON_BLOCK_SECS`]. The game then leaves his component out of the attention system's active receivers: no
/// lock-on starts, and one that stood ends. His guard (ZL with nothing to lock on to) is his own and stays. A longer
/// time the game's own action set (its set time not the block's) is left to run: it blocks the lock-on as well.
///
/// The game's own time is never cut short: one the block's timer replaces (shorter than it, or a longer one once it
/// has counted down below it) is kept apart, counted down with the block's timer (what the game took off that since
/// the update before), and given back at the release with its own set time, the rest of it still to run. A time the
/// game's own action sets while the block holds replaces the one kept, as its write would with no block.
///
/// Released, the timer is set to what is left of the game's own time, else 0 at once, when it still holds the block's
/// time (its set time still [`LOCK_ON_BLOCK_SECS`]): with none of the game's, lock-on is the game's again from the next
/// frame. A timer the game's own action set after the block's last update (its own set time) is the game's, and left
/// to run. While Link is absent (a pause, a load) his update does not run and nothing is touched: released then, the
/// block is given back when he is there again with the same component; a new Link (a map load) is blocked afresh, or
/// his old component forgotten.
pub fn lock_on_link_update(caller: &mut impl crate::call::Caller, link: u64, components: u64) {
    with_block(|b| block_update(b, caller, link, components));
}

fn block_update(b: &LockOnBlock, caller: &mut impl crate::call::Caller, link: u64, components: u64) {
    let held = b.held.load(Ordering::Relaxed);
    let blocked = b.blocked.load(Ordering::Relaxed);
    if (!held && blocked == 0) || !block_lock_on_available() {
        return;
    }
    let Some(c) = attention_component(link, components) else { return };
    let ours = |t: f32| t.to_bits() == LOCK_ON_BLOCK_SECS.to_bits();
    let timer = layout::ATTENTION_INVALID.read(c);
    let timer_set = layout::ATTENTION_INVALID_SET.read(c);
    // (the game's own time left: kept from the update before for the same component, less what the game counted off
    // the block's timer since; or one its action set since, which replaces the one kept, as its own write would)
    let (mut left, mut left_set) = if c == blocked {
        (f32::from_bits(b.games_left.load(Ordering::Relaxed)), f32::from_bits(b.games_set.load(Ordering::Relaxed)))
    } else {
        (0.0, 0.0)
    };
    match (timer, timer_set) {
        (Some(t), Some(s)) if ours(s) && c == blocked => left = (left - (LOCK_ON_BLOCK_SECS - t).max(0.0)).max(0.0),
        (Some(t), Some(s)) if !ours(s) => (left, left_set) = (t, s),
        _ => {}
    }
    if !held {
        if c == blocked && timer_set.is_some_and(ours) && timer.is_some_and(|t| t <= LOCK_ON_BLOCK_SECS) {
            give_back(c, left, left_set);
        }
        b.blocked.store(0, Ordering::Relaxed);
        return;
    }
    if let Err(e) = crate::call::at(caller, Location::player_attentionClear, &[c]) {
        warn_block_once(&format!("player: Link's lock-on candidates could not be emptied: {e}"));
    }
    // (a timer above the block's time with the block's set time would be one written without its set time: the
    // block's again)
    let games_longer = timer_set.is_some_and(|s| !ours(s)) && timer.is_some_and(|t| t > LOCK_ON_BLOCK_SECS);
    let set = games_longer
        || (layout::ATTENTION_INVALID.write(c, LOCK_ON_BLOCK_SECS)
            && layout::ATTENTION_INVALID_SET.write(c, LOCK_ON_BLOCK_SECS)
            && layout::ATTENTION_INVALID_END.write(c, -1.0));
    // (left to run as it is, the game's longer time keeps itself: none kept apart)
    let (left, left_set) = if games_longer { (0.0, 0.0) } else { (left, left_set) };
    b.blocked.store(if set { c } else { 0 }, Ordering::Relaxed);
    b.games_left.store(left.to_bits(), Ordering::Relaxed);
    b.games_set.store(left_set.to_bits(), Ordering::Relaxed);
}

/// The block's timer in `component` given back: what is left of the game's own time with its set time, else 0 (see
/// [`lock_on_link_update`]).
fn give_back(component: u64, left: f32, left_set: f32) {
    if left > 0.0 {
        if layout::ATTENTION_INVALID.write(component, left) {
            let _ = layout::ATTENTION_INVALID_SET.write(component, left_set);
        }
    } else {
        let _ = layout::ATTENTION_INVALID.write(component, 0.0);
    }
}

/// A failed block's line, said once a run.
fn warn_block_once(line: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        host_sys::log::warn(line);
    }
}

/// The most targets the mods prefer at once, every mod's together (one a mod, and room to spare).
pub const PREFER_MAX: usize = 64;

/// One preferred target, as the site reads it: the actor and its serial when preferred (an actor whose memory holds
/// another later is not picked).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PickEntry {
    /// The actor.
    pub actor: u64,
    /// Its serial ([`crate::layout::actors::SERIAL`]) when preferred.
    pub serial: u32,
    pad: u32,
}

/// What the site met while a table was up, since the start (the log's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PickCounts {
    /// The site run with a table: the game about to lock Link on.
    pub reached: u32,
    /// Of those, a preferred target among the candidates, picked.
    pub found: u32,
    /// Of those, not the game's own first candidate.
    pub changed: u32,
}

/// [`PickCounts`] as the site adds to them.
pub struct PickSiteCounts {
    reached: AtomicU32,
    found: AtomicU32,
    changed: AtomicU32,
}

impl PickSiteCounts {
    const fn new() -> Self {
        Self { reached: AtomicU32::new(0), found: AtomicU32::new(0), changed: AtomicU32::new(0) }
    }
}

/// The table "player.lockOnPick" publishes: the mods' preferred targets in order (the first that is a candidate
/// wins), each actor once ([`prefer_target`] leaves out a second: [`site_pick`] matches a candidate to its first
/// entry only). Built whole by the main thread, never written again.
#[repr(C)]
pub struct PickTable {
    n: u32,
    pad: u32,
    e: [PickEntry; PREFER_MAX],
    counts: &'static PickSiteCounts,
}

impl PickTable {
    /// The entries, in order.
    #[must_use]
    pub fn entries(&self) -> &[PickEntry] {
        &self.e[..(self.n as usize).min(PREFER_MAX)]
    }
}

/// Whether this build can prefer Link's lock-on target: it names the attention system's update, the function the site
/// player.lockOnPick is in, and the table (`player.preferTarget`).
#[must_use]
pub fn prefer_target_available() -> bool {
    Location::player_attentionUpdate.func().is_some() && game_sites::TableId::by_name(PICK_TABLE).is_some()
}

const PICK_TABLE: &str = "player.lockOnPick";

/// The site player.lockOnPick (`hos_lock_on_pick`, the inline C's call, on the job thread that updates the attention
/// system): `component` Link's attention component, `node` its candidates' first node, the one the game is about to
/// lock him on to, with the list's mutex held. The node to lock on to: the node of the table's first entry that is
/// among his candidates (the same actor, its serial the one it had when preferred), else the game's own. The list is
/// read once, each candidate's node and actor once, in one pass while the mutex is held; the earliest entry matched
/// wins (the first entry ends the pass).
#[must_use]
pub fn site_pick(table: &PickTable, component: u64, node: u64) -> u64 {
    let entries = table.entries();
    if entries.is_empty() {
        return node;
    }
    let k = table.counts;
    k.reached.fetch_add(1, Ordering::Relaxed);
    let n = layout::ATTENTION_CANDIDATES.read(component).unwrap_or(0).clamp(0, layout::CANDIDATES_MAX);
    let Some(nodes) = ptr_at(component, layout::ATTENTION_NODES) else { return node };
    let actor_of = |nd: u64| ptr_at(nd, layout::NODE_RECORD).and_then(|r| ptr_at(r, layout::CANDIDATE_ACTOR));
    // (the best match so far: its entry's rank, list index, and node)
    let mut best: Option<(usize, u32, u64)> = None;
    for i in 0..n.unsigned_abs() {
        let Some(nd) = mem::read_ptr(nodes, u64::from(i) * 8).filter(|p| p & 7 == 0) else { continue };
        let Some(actor) = actor_of(nd) else { continue };
        let ahead = best.map_or(entries.len(), |(r, _, _)| r);
        let Some(rank) = entries[..ahead].iter().position(|e| e.actor == actor) else { continue };
        if crate::layout::actors::SERIAL.read(actor) != Some(entries[rank].serial) {
            continue;
        }
        best = Some((rank, i, nd));
        if rank == 0 {
            break;
        }
    }
    let Some((_, idx, nd)) = best else { return node };
    // Promote winning node into ATTENTION_NODES[0] under the list mutex so downstream reads (Navi, (A) Talk,
    // lock-on camera) agree with system+0xb68 (`player.target()`).
    if idx != 0
        && let Some(first_slot) = mem::read_ptr(nodes, 0)
    {
        let _ = mem::write::<u64>(nodes, 0, nd);
        let _ = mem::write::<u64>(nodes, u64::from(idx) * 8, first_slot);
    }
    k.found.fetch_add(1, Ordering::Relaxed);
    if nd != node {
        k.changed.fetch_add(1, Ordering::Relaxed);
    }
    nd
}

/// What the site met while a table was up, since the start. Any thread.
#[must_use]
pub fn pick_counts() -> PickCounts {
    let k = &PICK_COUNTS;
    PickCounts {
        reached: k.reached.load(Ordering::Relaxed),
        found: k.found.load(Ordering::Relaxed),
        changed: k.changed.load(Ordering::Relaxed),
    }
}

static PICK_COUNTS: PickSiteCounts = PickSiteCounts::new();

/// The main thread's preferred targets, to publish nothing when a frame prefers as the last did.
struct Preferred {
    last: Vec<PickEntry>,
    published: bool,
}

static PREFERRED: game_sites::MainCell<Preferred> =
    game_sites::MainCell::new(Preferred { last: Vec::new(), published: false });

/// The targets the mods prefer from now (`player.preferTarget`; the main thread, once a frame after the mods' update):
/// in order, the first that is among Link's candidates when the game locks him on wins; each the actor the mods named,
/// by its address and the serial the actor list had for it when the mod named it (`crate::actors::find`'s then), never
/// one read again here, so another actor in its memory since is not picked. One with no serial read (0), or not the
/// game's actor any more, is left out; at most [`PREFER_MAX`] (the mods' services refuse more). None: the table taken
/// back (the site one load again). Nothing published when the targets are the ones published already. How many were
/// published.
pub fn prefer_target(main: &game_sites::MainThread, actors: &[crate::actors::ActorRef]) -> usize {
    if !prefer_target_available() {
        return 0;
    }
    let mut made: Vec<PickEntry> = Vec::with_capacity(actors.len().min(PREFER_MAX));
    for a in actors {
        if made.len() == PREFER_MAX {
            break;
        }
        if a.serial == 0 || !crate::actors::is_game_actor(a.address) || made.iter().any(|e| e.actor == a.address) {
            continue;
        }
        made.push(PickEntry { actor: a.address, serial: a.serial, pad: 0 });
    }
    let mut p = PREFERRED.borrow(main);
    let m = made.len();
    if made == p.last && (m > 0) == p.published {
        return m;
    }
    if m == 0 {
        if p.published && !crate::actors::publish_rule::<PickTable>(PICK_TABLE, None) {
            return 0;
        }
        p.published = false;
        p.last.clear();
        return 0;
    }
    let mut t = Box::new(PickTable {
        n: u32::try_from(m).expect("at most PREFER_MAX"),
        pad: 0,
        e: [PickEntry::default(); PREFER_MAX],
        counts: &PICK_COUNTS,
    });
    t.e[..m].copy_from_slice(&made);
    if !crate::actors::publish_rule(PICK_TABLE, Some(t)) {
        return 0;
    }
    p.last = made;
    p.published = true;
    m
}

/// What Navi attends to now: the actor she flies to, which the target button would lock on to, and its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attention {
    /// The actor, with its serial.
    pub target: crate::actors::ActorRef,
    /// QueryNaviAttentionType's answer: the kind of what she attends to while she attends (seen: 1 a Kokiri or Saria, 2
    /// a sign), her mode otherwise ([`layout::NAVI_MODE`]).
    pub kind: u32,
}

/// Navi's part, as f_80ccf800 finds it: the owner's parts table's [`layout::NAVI_PART`], of her class.
fn navi() -> Option<u64> {
    let var = Location::player_naviOwner.addr();
    let class = Location::player_naviClass.addr();
    if var == 0 || class == 0 {
        return None;
    }
    // (each pointer followed in a copy that never faults: the game may give the records back meanwhile)
    let ptr = |base: u64, off: u64| mem::copy::<u64>(base, off).filter(|&p| p != 0 && p & 7 == 0);
    let owner = ptr(var, 0)?;
    let parts = ptr(owner, layout::NAVI_OWNER_PARTS.offset())?;
    if u64::from(layout::NAVI_PARTS_COUNT.copy(parts)?) <= layout::NAVI_PART {
        return None;
    }
    let array = ptr(parts, layout::NAVI_PARTS.offset())?;
    let part = ptr(array, 8 * layout::NAVI_PART)?;
    let vtable = ptr(part, 0)?;
    (mem::copy::<u64>(vtable, 0)? == class).then_some(part)
}

/// What Navi attends to now (`None` when nothing, Link is not present, or the build does not name her): the actor her
/// attention link names ([`layout::NAVI_ATTENTION`]), as QueryNaviGetAttentionActorLink reads it, and the kind
/// QueryNaviAttentionType answers. She attends to what Link can Z-target near him before the button is held, and to
/// what he is locked on to while it is. No lock, any thread, every read a copy that never faults (his presence check
/// included, as [`target`]'s): she updates on the game's threads, so a change may show a frame late; a link read while it changes reads as none. The kind is read after the link: when she
/// turns to another actor between the two reads, the kind may be the new one's for a frame.
#[must_use]
pub fn attention() -> Option<Attention> {
    now_actor_copied()?;
    let part = navi()?;
    let target = linked(part.checked_add(layout::NAVI_ATTENTION)?)?;
    let mode = layout::NAVI_MODE.copy(part)?;
    let kind = if mode == layout::NAVI_MODE_ATTEND { layout::NAVI_KIND.copy(part)? } else { mode };
    Some(Attention { target, kind })
}

/// Whether this build can read Link's attention component candidate list (`player.attentionCandidates`).
#[must_use]
pub fn attention_candidates_available() -> bool {
    Location::player_attentionClass.addr() != 0
}

/// The actors currently in Link's attention component candidate list, in the game's priority order.
/// Non-faulting copied reads (`Field::copy` / `mem::copy`), safe from any thread without locks.
#[must_use]
pub fn attention_candidates() -> Vec<crate::actors::ActorRef> {
    let Some(link) = now_actor_copied() else { return Vec::new() };
    let class = Location::player_attentionClass.addr();
    if class == 0 {
        return Vec::new();
    }
    let ptr = |base: u64, f: mem::Field<u64>| f.copy(base).filter(|&p| p != 0 && p & 7 == 0);
    let Some(components) = ptr(link, layout::COMPONENTS) else { return Vec::new() };
    let Some(component) = ptr(components, layout::COMPONENTS_ATTENTION) else { return Vec::new() };
    if layout::ACTOR_VTABLE.copy(component) != Some(class) || layout::ATTENTION_ACTOR.copy(component) != Some(link) {
        return Vec::new();
    }
    let count = layout::ATTENTION_CANDIDATES.copy(component).unwrap_or(0).clamp(0, layout::CANDIDATES_MAX);
    if count <= 0 {
        return Vec::new();
    }
    let Some(nodes) = ptr(component, layout::ATTENTION_NODES) else { return Vec::new() };
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count.unsigned_abs() {
        let Some(nd) = mem::copy::<u64>(nodes, u64::from(i) * 8).filter(|&p| p != 0 && p & 7 == 0) else {
            continue;
        };
        let Some(rec) = ptr(nd, layout::NODE_RECORD) else { continue };
        let Some(act) = ptr(rec, layout::CANDIDATE_ACTOR) else { continue };
        let Some(serial) = crate::layout::actors::SERIAL.copy(act).filter(|&s| s != 0) else { continue };
        if out.iter().any(|e: &crate::actors::ActorRef| e.address == act) {
            continue;
        }
        out.push(crate::actors::ActorRef { address: act, serial });
    }
    out
}

/// Link now (`game_player_read`). When he is not present, the position and velocity are not read; life, rupees and
/// facing are read from the game's flags whenever they exist (they hold the save's values in menus and loads too).
#[must_use]
pub fn read() -> Player {
    let actor = now_actor();
    let mut p = Player { present: actor.is_some(), ..Player::default() };
    if let Some(a) = actor {
        p.pos = pos(a);
        p.vel = vel(a);
        p.air_peak = air_peak(a);
    }
    if let Some(mgr) = GameData::current() {
        p.facing = facing(mgr);
        p.life = number(mgr, layout::FLAG_LIFE);
        p.max_life = number(mgr, layout::FLAG_MAX_LIFE);
        p.rupees = number(mgr, layout::FLAG_RUPEES);
        // (0 before the game sets it: not read)
        p.wallet = number(mgr, layout::FLAG_MAX_RUPEES).filter(|&w| w > 0);
    }
    let known = |n: i32| (n >= 0).then_some(i64::from(n));
    p.tokens = known(TOKENS.load(Ordering::Relaxed));
    p.pieces = known(PIECES.load(Ordering::Relaxed));
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locations::fake as locations;
    use host_sys::fake;

    const LINK: u64 = 0x8000_0000;
    const COMPONENTS: u64 = 0x8001_0000;
    const MOVEMENT: u64 = 0x8002_0000;
    const VTABLE: u64 = 0x8003_0000;

    fn link() {
        fake::reset();
        locations::reset();
        for a in [LINK, COMPONENTS, MOVEMENT, VTABLE] {
            fake::map(a, 0x1000);
        }
        locations::set(Location::actors_vtable, VTABLE);
        fake::write_u64(LINK, VTABLE);
        fake::write_u64(LINK + 624, COMPONENTS);
        fake::write_u64(COMPONENTS + 800, MOVEMENT);
        fake::write_u64(MOVEMENT + 24, LINK);
    }

    #[test]
    fn player_identity_needs_one_complete_recent_sample() {
        use crate::layout::actors as a;
        link();
        fake::set_now(10);
        fake::write_u32(LINK + a::SERIAL.offset(), u32::MAX);
        seen(LINK);
        assert_eq!(actor_ref().unwrap().serial, u32::MAX);
        with_seen(|p| {
            let seq = p.seq.load(Ordering::Relaxed);
            p.seq.store(seq.wrapping_add(1), Ordering::Release);
            assert!(actor_ref().is_none(), "publication in progress");
            p.seq.store(seq.wrapping_add(2), Ordering::Release);
        });
        fake::advance(PLAYER_PRESENT_NS);
        assert!(actor_ref().is_none(), "old timestamp");
        fake::write_u32(LINK + a::SERIAL.offset(), 0);
        seen(LINK);
        assert_eq!(actor_ref().unwrap().serial, 0);
        seen(0);
        assert!(actor_ref().is_none());
    }

    /// [`is_link_by`] with bounded reads, checked to agree with the copied reads [`target`] and [`attention`] use.
    fn is_link(actor: u64) -> bool {
        let read = is_link_by(actor, |f, b| f.read(b));
        assert_eq!(read, is_link_by(actor, |f, b| f.copy(b)), "bounded and copied reads agree");
        read
    }

    fn put_floats(at: u64, v: [f32; 3]) {
        for (i, f) in v.iter().enumerate() {
            fake::write_u32(at + 4 * i as u64, f.to_bits());
        }
    }

    #[test]
    fn link_is_his_vtable_and_his_movement_pointing_back() {
        link();
        assert!(is_link(LINK));
        fake::write_u64(MOVEMENT + 24, LINK + 8);
        assert!(!is_link(LINK), "a movement that is another's");
        link();
        fake::write_u64(LINK, VTABLE + 8);
        assert!(!is_link(LINK), "another class");
        link();
        locations::reset();
        assert!(!is_link(LINK), "a build that names no vtable has no Link to tell");
    }

    #[test]
    fn a_position_must_be_finite_and_near() {
        link();
        put_floats(LINK + 0x31c, [1.0, 2.0, -3.0]);
        assert_eq!(pos(LINK), Some([1.0, 2.0, -3.0]));
        put_floats(LINK + 0x31c, [1.0, f32::NAN, 0.0]);
        assert_eq!(pos(LINK), None);
        put_floats(LINK + 0x31c, [2e6, 0.0, 0.0]);
        assert_eq!(pos(LINK), None);
        assert_eq!(pos(0), None);
    }

    #[test]
    fn the_velocity_is_the_controllers_bodys() {
        const CHAIN: u64 = 0x8010_0000;
        const CCT_VTABLE: u64 = 0x8011_0000;
        const BODY: u64 = 0x8012_0000;
        link();
        fake::map(CHAIN, 0x1000);
        fake::map(CCT_VTABLE, 0x1000);
        fake::map(BODY, 0x1000);
        // (components +0x50 -> a +0x20 -> b +0x10 -> c +0x08 -> the controller, all in CHAIN)
        fake::write_u64(COMPONENTS + 0x50, CHAIN);
        fake::write_u64(CHAIN + 0x20, CHAIN + 0x100);
        fake::write_u64(CHAIN + 0x110, CHAIN + 0x200);
        fake::write_u64(CHAIN + 0x208, CHAIN + 0x300);
        let cct = CHAIN + 0x300;
        fake::write_u64(cct, CCT_VTABLE);
        fake::write_u64(CCT_VTABLE + 0xe8, 0x8100_0000);
        fake::write_u64(cct + 0x20, BODY);
        put_floats(BODY + 0xe0, [0.5, -1.0, 2.0]);
        assert_eq!(vel(LINK), None, "the build names no ChangePosition");
        locations::set(Location::actors_cctChangePosition, 0x8100_0000);
        assert_eq!(vel(LINK), Some([0.5, -1.0, 2.0]));
        put_floats(BODY + 0xe0, [2e4, 0.0, 0.0]);
        assert_eq!(vel(LINK), None, "faster than anything moves");
    }

    #[test]
    fn the_air_peak_is_his_life_components_and_a_reset_puts_his_y_there() {
        const LIFE: u64 = 0x8020_0000;
        const LIFE_CLASS: u64 = 0x8030_0000;
        const PLAYER: u64 = 0x8040_0000;
        link();
        fake::map(LIFE, 0x2000);
        fake::map(PLAYER, 0x2000);
        fake::write_u64(COMPONENTS + 0x358, PLAYER);
        fake::write_u64(PLAYER + 24, LINK);
        fake::write_u32(PLAYER + 0x18d4, 7.5f32.to_bits());
        fake::write_u32(PLAYER + 0x18ec, 7.5f32.to_bits());
        fake::write_u64(COMPONENTS + 0x2b8, LIFE);
        fake::write_u64(LIFE, LIFE_CLASS);
        fake::write_u64(LIFE + 0x1340, LINK);
        fake::write_u32(LIFE + 0x1898, 7.5f32.to_bits());
        put_floats(LINK + 0x31c, [1.0, 2.25, -3.0]);
        // (read as his update's site sampled it, on his thread: nothing before it, and only for him)
        let sampled = || {
            seen(LINK);
            air_peak(LINK)
        };
        assert_eq!(sampled(), None, "a build that names no life component class");
        locations::set(Location::rules_lifeVtable, LIFE_CLASS);
        assert_eq!(air_peak(LINK), None, "not sampled since");
        assert_eq!(sampled(), Some(7.5));
        fake::write_u32(LIFE + 0x1898, 8.0f32.to_bits());
        assert_eq!(air_peak(LINK), Some(7.5), "no guest read: the sample until his next update");
        assert_eq!(air_peak(LINK + 8), None, "the sample is his alone");
        assert_eq!(sampled(), Some(8.0));
        fake::write_u64(LIFE + 0x1340, LINK + 8);
        assert_eq!(sampled(), None, "a calculator that is another actor's");
        fake::write_u64(LIFE + 0x1340, LINK);
        fake::write_u64(LIFE, LIFE_CLASS + 8);
        assert_eq!(sampled(), None, "not a life component");
        fake::write_u64(LIFE, LIFE_CLASS);
        fake::write_u32(LIFE + 0x1898, f32::INFINITY.to_bits());
        assert_eq!(sampled(), None, "not finite");
        // (the reset: his y now, into the air peak and the player object's fall start; nothing for an actor whose life
        //  component's calculator or player object is not him)
        fake::write_u64(LIFE + 0x1340, LINK + 8);
        assert!(!reset_air_peak_of(LINK), "not his life component");
        fake::write_u64(LIFE + 0x1340, LINK);
        fake::write_u64(PLAYER + 24, LINK + 8);
        assert!(!reset_air_peak_of(LINK), "not his player object");
        assert_eq!(fake::read(LIFE + 0x1898, 4), f32::INFINITY.to_le_bytes(), "nothing written");
        assert_eq!(fake::read(PLAYER + 0x18d4, 4), 7.5f32.to_le_bytes(), "nothing written");
        fake::write_u64(PLAYER + 24, LINK);
        assert!(reset_air_peak_of(LINK));
        assert_eq!(sampled(), Some(2.25), "his y");
        for at in [0x18d4, 0x18ec] {
            assert_eq!(fake::read(PLAYER + at, 4), 2.25f32.to_le_bytes(), "the fall start's {at:#x}");
        }
        fake::set_now(1_000);
        seen(LINK);
        assert_eq!(read().air_peak, Some(2.25), "read() has it");
    }

    /// All three destinations are checked before the first store: a player object whose second copy of the fall start
    /// lies past the memory there leaves every value as it was.
    #[test]
    fn a_reset_writes_nothing_when_a_later_destination_cannot_be_written() {
        const LIFE: u64 = 0x8020_0000;
        const LIFE_CLASS: u64 = 0x8030_0000;
        // (the player object at the end of its mapping: +0x18d4 inside it, +0x18ec past it)
        const PLAYER: u64 = 0x8040_0000;
        link();
        fake::map(LIFE, 0x2000);
        fake::map(PLAYER, 0x18e0);
        locations::set(Location::rules_lifeVtable, LIFE_CLASS);
        fake::write_u64(COMPONENTS + 0x358, PLAYER);
        fake::write_u64(PLAYER + 24, LINK);
        fake::write_u32(PLAYER + 0x18d4, 7.5f32.to_bits());
        fake::write_u64(COMPONENTS + 0x2b8, LIFE);
        fake::write_u64(LIFE, LIFE_CLASS);
        fake::write_u64(LIFE + 0x1340, LINK);
        fake::write_u32(LIFE + 0x1898, 7.5f32.to_bits());
        put_floats(LINK + 0x31c, [1.0, 2.25, -3.0]);
        assert!(!reset_air_peak_of(LINK));
        assert_eq!(fake::read(PLAYER + 0x18d4, 4), 7.5f32.to_le_bytes(), "the first copy untouched");
        assert_eq!(fake::read(LIFE + 0x1898, 4), 7.5f32.to_le_bytes(), "the peak untouched");
    }

    #[test]
    fn the_facing_turns_the_maps_rotation_round() {
        assert_eq!(facing_of(0.0), -180.0);
        assert_eq!(facing_of(180.0), 0.0);
        assert_eq!(facing_of(270.0), 90.0);
        assert_eq!(facing_of(-90.0), 90.0);
        assert_eq!(facing_of(90.0), -90.0);
        for r in [-720.5f32, -181.0, 359.9, 1000.0] {
            let f = facing_of(r);
            assert!((-180.0..180.0).contains(&f), "{r} -> {f}");
        }
    }

    /// The lock-on is the actor the attention system's link names, with its serial; none while the link's id is
    /// none, its handle names another id, the actor is being torn down, Link is absent, or the build names no
    /// attention system.
    #[test]
    fn the_target_is_the_attention_systems_lock_on_link() {
        const VAR: u64 = 0x8050_0000;
        const SYSTEM: u64 = 0x8051_0000;
        const HANDLE: u64 = 0x8052_0000;
        const NPC: u64 = 0x8053_0000;
        link();
        for a in [VAR, SYSTEM, HANDLE, NPC] {
            fake::map(a, 0x1000);
        }
        fake::write_u64(VAR, SYSTEM);
        let lock = SYSTEM + layout::ATTENTION_LOCK_ON;
        fake::write_u64(lock + 8, HANDLE);
        fake::write_u32(lock + 0x10, 7);
        fake::write_u32(HANDLE + 0x48, 7);
        fake::write_u64(HANDLE + 0x40, NPC);
        fake::write_u32(NPC + 0x2c, 4);
        fake::write_u32(NPC + 0x458, 1234);
        fake::set_now(1_000);
        seen(LINK);
        assert_eq!(target(), None, "the build names no attention system");
        assert_eq!(features() & field::TARGET, 0);
        locations::set(Location::player_attention, VAR);
        assert_ne!(features() & field::TARGET, 0);
        assert_eq!(target(), Some(crate::actors::ActorRef { address: NPC, serial: 1234 }));
        fake::write_u32(lock + 0x10, u32::MAX);
        assert_eq!(target(), None, "locked on to nothing");
        fake::write_u32(lock + 0x10, 8);
        assert_eq!(target(), None, "a handle of another id: a link read while it changes");
        fake::write_u32(lock + 0x10, 7);
        fake::write_u32(NPC + 0x2c, 9);
        assert_eq!(target(), None, "an actor being torn down");
        fake::write_u32(NPC + 0x2c, 4);
        fake::write_u64(VAR, 0);
        assert_eq!(target(), None, "no attention system yet");
        fake::write_u64(VAR, SYSTEM);
        assert!(target().is_some());
        fake::write_u64(MOVEMENT + 24, LINK + 8);
        assert_eq!(target(), None, "no Link");
    }

    /// A held block empties Link's candidates through the game's clear and sets his lock-on invalid timer in each of
    /// his updates, as the game's BT action does; released, the timer is what is left of a time of the game's own the
    /// block's replaced, else 0 at once, unless the game's own action set it since. A longer time the game set is left
    /// to run while it holds; a component switched while held is blocked in its first update. Nothing is done for
    /// another class, another actor's component, or a build that names no clear; with no update of his (absent),
    /// nothing at all.
    #[test]
    fn a_block_empties_link_candidates_and_holds_his_lock_on_invalid() {
        const ATTENTION: u64 = 0x8060_0000;
        const CLASS: u64 = 0x8061_0000;
        const CLEAR: u64 = 0x8100_0000;
        link();
        with_block(|b| {
            b.held.store(false, Ordering::Relaxed);
            b.blocked.store(0, Ordering::Relaxed);
            b.games_left.store(0, Ordering::Relaxed);
        });
        fake::map(ATTENTION, 0x2000);
        fake::write_u64(COMPONENTS + layout::COMPONENTS_ATTENTION.offset(), ATTENTION);
        fake::write_u64(ATTENTION, CLASS);
        fake::write_u64(ATTENTION + layout::ATTENTION_ACTOR.offset(), LINK);
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = std::rc::Rc::clone(&calls);
        let expect = std::rc::Rc::new(std::cell::Cell::new(ATTENTION));
        let expected = std::rc::Rc::clone(&expect);
        fake::add_function(CLEAR, move |a| {
            assert_eq!(a[0], expected.get(), "Link's attention component");
            counted.set(counted.get() + 1);
            fake::write_u32(a[0] + layout::ATTENTION_CANDIDATES.offset(), 0);
            host_sys::call::CallResult::default()
        });
        let f32_at = |f: mem::Field<f32>| f.read(ATTENTION).unwrap_or(f32::NAN);
        let candidates = |n: u32| fake::write_u32(ATTENTION + layout::ATTENTION_CANDIDATES.offset(), n);
        let main = game_sites::MainThread::for_tests();
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        let active = || with_block(|b| b.blocked.load(Ordering::Relaxed)) != 0;
        // (the main thread's step, then his update: none while he is absent)
        let mut frame = |held: bool, here: bool| {
            hold_lock_on_block(&main, held);
            if here {
                lock_on_link_update(&mut g, LINK, COMPONENTS);
            }
        };
        candidates(2);

        frame(true, true);
        assert!(!active(), "the build names no class: nothing done");
        assert!(!block_lock_on_available());
        locations::set(Location::player_attentionClass, CLASS);
        frame(true, true);
        assert_eq!((calls.get(), active()), (0, false), "no clear named: no timer set either");
        locations::set(Location::player_attentionClear, CLEAR);
        assert!(block_lock_on_available());

        frame(true, true);
        assert_eq!(calls.get(), 1, "the candidates emptied by the game's clear");
        assert!(active());
        assert_eq!(f32_at(layout::ATTENTION_INVALID), LOCK_ON_BLOCK_SECS, "lock-on invalid");
        assert_eq!(f32_at(layout::ATTENTION_INVALID_SET), LOCK_ON_BLOCK_SECS);
        assert_eq!(f32_at(layout::ATTENTION_INVALID_END), -1.0, "as the BT action sets it");
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.1); // (the game counts it down)
        frame(true, true);
        assert_eq!(calls.get(), 2, "called in every update: the game reads the list under its own lock");
        assert_eq!(f32_at(layout::ATTENTION_INVALID), LOCK_ON_BLOCK_SECS, "set again each frame");
        candidates(1);
        frame(true, true);
        assert_eq!(
            (calls.get(), layout::ATTENTION_CANDIDATES.read(ATTENTION)),
            (3, Some(0)),
            "a candidate added since: emptied"
        );

        frame(false, true);
        assert!(!active());
        assert_eq!(f32_at(layout::ATTENTION_INVALID), 0.0, "released: lock-on is the game's again at once");
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.3);
        frame(false, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), 0.3, "no block: the timer is the game's");

        // the game's own action sets its own time after the block's last frame: the release leaves the game's timer
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 2.0);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 2.0);
        frame(false, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), 2.0, "the game's own block runs on");
        // a shorter time of its own, set after the block's last frame: its set time not the block's, left too
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.3);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 0.3);
        frame(false, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), 0.3, "the game's shorter time runs on: told by its set time");
        // and while the block holds: its longer time is left to run, and is still the game's at the release
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 2.0);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 2.0);
        frame(true, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), 2.0, "a longer time of the game's: left as it is");
        assert!(active(), "the block holds through it");
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.2); // (counted down below the block's)
        frame(true, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), LOCK_ON_BLOCK_SECS, "shorter: the block's again");
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 2.0);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 2.0);
        frame(true, true);
        frame(false, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), 2.0, "the game's, set while the block held, runs on");

        // the game's own time replaced by the block's: kept apart, counted down with the block's, given back
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.0);
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.3);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 0.3);
        frame(true, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), LOCK_ON_BLOCK_SECS, "a shorter time of the game's: the block's");
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, LOCK_ON_BLOCK_SECS - 0.1); // (the game counts 0.1 off)
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, LOCK_ON_BLOCK_SECS - 0.05);
        frame(false, true);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(f32_at(layout::ATTENTION_INVALID), 0.15), "released: the game's 0.15 left given back");
        assert_eq!(f32_at(layout::ATTENTION_INVALID_SET), 0.3, "with its own set time: the game's");
        frame(false, true);
        assert!(near(f32_at(layout::ATTENTION_INVALID), 0.15), "and left to the game");
        // a time of the game's set while one is kept: it replaces the one kept, as the game's write does
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.0);
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.4);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 0.4);
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.1);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 0.1);
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, LOCK_ON_BLOCK_SECS - 0.05);
        frame(false, true);
        assert!(near(f32_at(layout::ATTENTION_INVALID), 0.05), "the game's later, shorter time given back, less 0.05");
        assert_eq!(f32_at(layout::ATTENTION_INVALID_SET), 0.1);
        // a longer time of the game's counted down below the block's while it held: the rest given back too
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 2.0);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 2.0);
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.4);
        frame(true, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), LOCK_ON_BLOCK_SECS, "below the block's: the block's");
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, LOCK_ON_BLOCK_SECS - 0.1);
        frame(false, true);
        assert!(near(f32_at(layout::ATTENTION_INVALID), 0.3), "its 0.3 left given back, not cut to 0");
        // its time out while the block held: 0 at the release
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.0);
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.1);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION, 0.1);
        frame(true, true);
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, LOCK_ON_BLOCK_SECS - 0.2);
        frame(false, true);
        assert_eq!(f32_at(layout::ATTENTION_INVALID), 0.0, "the game's time ran out under the block's: 0");

        // not Link's component, another class: nothing touched
        let _ = layout::ATTENTION_INVALID.write(ATTENTION, 0.0);
        fake::write_u64(ATTENTION + layout::ATTENTION_ACTOR.offset(), LINK + 8);
        frame(true, true);
        assert_eq!((active(), f32_at(layout::ATTENTION_INVALID)), (false, 0.0), "another actor's component");
        fake::write_u64(ATTENTION + layout::ATTENTION_ACTOR.offset(), LINK);
        fake::write_u64(ATTENTION, CLASS + 8);
        frame(true, true);
        assert_eq!((active(), f32_at(layout::ATTENTION_INVALID)), (false, 0.0), "another class");
        fake::write_u64(ATTENTION, CLASS);
        frame(true, true);
        assert!(active());
        // released while he is absent (a pause: no update of his): his records untouched then, given back at his next
        frame(false, false);
        assert!(active(), "no update: the block kept");
        assert_eq!(f32_at(layout::ATTENTION_INVALID), LOCK_ON_BLOCK_SECS, "his records not touched while he is absent");
        frame(false, true);
        assert_eq!((active(), f32_at(layout::ATTENTION_INVALID)), (false, 0.0), "given back");

        // a new component while the block holds (a map load): its first update blocks it, the old one forgotten
        frame(true, true);
        fake::map(ATTENTION + 0x2000, 0x1000);
        fake::write_u64(ATTENTION + 0x2000, CLASS);
        fake::write_u64(ATTENTION + 0x2000 + layout::ATTENTION_ACTOR.offset(), LINK);
        fake::write_u32(ATTENTION + 0x2000 + layout::ATTENTION_CANDIDATES.offset(), 3);
        fake::write_u64(COMPONENTS + layout::COMPONENTS_ATTENTION.offset(), ATTENTION + 0x2000);
        expect.set(ATTENTION + 0x2000);
        let before = calls.get();
        frame(true, true);
        assert_eq!(calls.get(), before + 1, "the new one's candidates emptied");
        assert_eq!(layout::ATTENTION_CANDIDATES.read(ATTENTION + 0x2000), Some(0));
        assert_eq!(layout::ATTENTION_INVALID.read(ATTENTION + 0x2000), Some(LOCK_ON_BLOCK_SECS), "and blocked at once");
        assert_eq!(with_block(|b| b.blocked.load(Ordering::Relaxed)), ATTENTION + 0x2000);
        frame(false, true);
        assert_eq!(layout::ATTENTION_INVALID.read(ATTENTION + 0x2000), Some(0.0), "released: the new one's given back");
        fake::write_u64(COMPONENTS + layout::COMPONENTS_ATTENTION.offset(), ATTENTION);
        expect.set(ATTENTION);

        // a new Link (a map load) while it was released: the old component forgotten, the new one's timer the game's
        frame(true, true);
        // (the new one's timer as the block would have left it: only the component tells them apart)
        let _ = layout::ATTENTION_INVALID.write(ATTENTION + 0x1000, 0.3);
        let _ = layout::ATTENTION_INVALID_SET.write(ATTENTION + 0x1000, LOCK_ON_BLOCK_SECS);
        fake::write_u64(ATTENTION + 0x1000, CLASS);
        fake::write_u64(ATTENTION + 0x1000 + layout::ATTENTION_ACTOR.offset(), LINK);
        fake::write_u64(COMPONENTS + layout::COMPONENTS_ATTENTION.offset(), ATTENTION + 0x1000);
        frame(false, true);
        assert!(!active());
        assert_eq!(layout::ATTENTION_INVALID.read(ATTENTION + 0x1000), Some(0.3), "another component: not touched");
    }

    /// The pick takes the node of the table's first entry that is among the candidates (the same actor, its serial
    /// unchanged), the game's own first node otherwise: none preferred, none a candidate, a serial changed, an
    /// unreadable list. A list's count beyond [`layout::CANDIDATES_MAX`] is looked through that far.
    #[test]
    fn the_pick_takes_the_first_preferred_candidate_else_the_games_own() {
        const COMPONENT: u64 = 0x8070_0000;
        const NODES: u64 = COMPONENT + 0x4000;
        static COUNTS: PickSiteCounts = PickSiteCounts::new();
        fake::map(COMPONENT, 0x8000);
        let actor = |i: u64| COMPONENT + 0x1000 * (i + 1);
        let node = |i: u64| NODES + 0x100 + 8 * i;
        let serial = crate::layout::actors::SERIAL;
        for i in 0..3 {
            let _ = serial.write(actor(i), 10 + i as u32);
        }
        // (the candidates: actor 0, then actor 1)
        let candidates = |list: &[u64]| {
            for (i, &a) in list.iter().enumerate() {
                let (n, record) = (node(i as u64), NODES + 0x1000 + 0x10 * i as u64);
                fake::write_u64(NODES + 8 * i as u64, n);
                fake::write_u64(n + layout::NODE_RECORD.offset(), record);
                fake::write_u64(record + layout::CANDIDATE_ACTOR.offset(), a);
            }
            fake::write_u32(COMPONENT + layout::ATTENTION_CANDIDATES.offset(), list.len() as u32);
        };
        fake::write_u64(COMPONENT + layout::ATTENTION_NODES.offset(), NODES);
        candidates(&[actor(0), actor(1)]);
        let table = |prefer: &[u64]| {
            let mut t =
                PickTable { n: prefer.len() as u32, pad: 0, e: [PickEntry::default(); PREFER_MAX], counts: &COUNTS };
            for (e, &a) in t.e.iter_mut().zip(prefer) {
                *e = PickEntry { actor: a, serial: serial.read(a).unwrap_or(0), pad: 0 };
            }
            t
        };
        let first = node(0);

        assert_eq!(site_pick(&table(&[]), COMPONENT, first), first, "none preferred: the game's");
        assert_eq!(site_pick(&table(&[actor(1)]), COMPONENT, first), node(1), "the preferred candidate");
        assert_eq!(
            site_pick(&table(&[actor(2), actor(1)]), COMPONENT, first),
            node(1),
            "the first that is a candidate"
        );
        assert_eq!(site_pick(&table(&[actor(0), actor(1)]), COMPONENT, first), first, "the first entry wins");
        assert_eq!(
            site_pick(&table(&[actor(1), actor(0)]), COMPONENT, first),
            node(1),
            "the first entry wins, wherever it is among the candidates"
        );
        assert_eq!(site_pick(&table(&[actor(2)]), COMPONENT, first), first, "not a candidate: the game's");
        let t = table(&[actor(1)]);
        let _ = serial.write(actor(1), 99);
        assert_eq!(site_pick(&t, COMPONENT, first), first, "another actor in its memory since: not picked");
        let _ = serial.write(actor(1), 11);
        fake::write_u32(COMPONENT + layout::ATTENTION_CANDIDATES.offset(), u32::MAX);
        assert_eq!(site_pick(&t, COMPONENT, first), first, "a count below 0: no candidate");
        fake::write_u32(COMPONENT + layout::ATTENTION_CANDIDATES.offset(), 1000);
        assert_eq!(site_pick(&t, COMPONENT, first), node(1), "a count past the most: looked through that far");
        fake::write_u64(COMPONENT + layout::ATTENTION_NODES.offset(), 0);
        assert_eq!(site_pick(&t, COMPONENT, first), first, "no list: the game's");
        let k = (COUNTS.reached.load(Ordering::Relaxed), COUNTS.found.load(Ordering::Relaxed));
        assert_eq!(k, (9, 5), "the site's counts: reached with a table, a candidate found");
        assert_eq!(COUNTS.changed.load(Ordering::Relaxed), 4, "of those, not the game's own first");
    }

    /// The published targets carry the serial the actor list had for each actor the mods named, not one read when
    /// publishing: an actor whose memory another holds by the next publish (a serial read there now unlike the list's)
    /// is never picked, before or after a publish. None with no serial, not a game actor, or named twice; at most
    /// [`PREFER_MAX`].
    #[test]
    fn a_preferred_target_keeps_the_serial_the_mod_named() {
        use crate::actors::ActorRef;
        const ACTORS: u64 = 0x8080_0000;
        const VTABLE: u64 = 0x8090_0000;
        const COMPONENT: u64 = 0x80a0_0000;
        const NODES: u64 = COMPONENT + 0x1000;
        const RECORD: u64 = COMPONENT + 0x2000;
        let main = game_sites::MainThread::for_tests();
        let Some(id) = game_sites::TableId::by_name(PICK_TABLE) else { panic!("the table is named in sites.toml") };
        fake::map(ACTORS, 0x10_0000);
        fake::map(VTABLE, 0x1000);
        fake::map(COMPONENT, 0x4000);
        locations::set(Location::actors_vtable, VTABLE);
        locations::set(Location::player_attentionUpdate, 0x8100_4000);
        fake::add_function(0x8100_4000, |_| host_sys::call::CallResult::default());
        let actor = |i: u64| ACTORS + 0x1000 * i;
        let serial = crate::layout::actors::SERIAL;
        for i in 0..80 {
            fake::write_u64(actor(i), VTABLE);
            let _ = serial.write(actor(i), 100 + i as u32);
        }
        // (one candidate, actor 1, the game's first node)
        fake::write_u64(NODES, NODES + 0x100);
        fake::write_u64(NODES + 0x100 + layout::NODE_RECORD.offset(), RECORD);
        fake::write_u64(RECORD + layout::CANDIDATE_ACTOR.offset(), actor(1));
        fake::write_u64(COMPONENT + layout::ATTENTION_NODES.offset(), NODES);
        fake::write_u32(COMPONENT + layout::ATTENTION_CANDIDATES.offset(), 1);
        let pick = || game_sites::rules::with_published::<PickTable, _>(id, |t| t.map(|t| site_pick(t, COMPONENT, 0)));
        let named = |i: u64| ActorRef { address: actor(i), serial: 100 + i as u32 };

        assert_eq!(prefer_target(&main, &[named(1)]), 1);
        assert_eq!(pick(), Some(NODES + 0x100), "the actor the mod named: picked");
        // (another actor in its memory since the list read it: the list's serial is the named one's, 101)
        let _ = serial.write(actor(1), 555);
        assert_eq!(prefer_target(&main, &[named(1)]), 1, "published as named");
        assert_eq!(pick(), Some(0), "the other actor in its memory: not picked");
        assert_eq!(prefer_target(&main, &[named(2), named(1)]), 2, "published again (another list)");
        assert_eq!(pick(), Some(0), "still not, after a publish: the serial is never read again there");
        let entries = game_sites::rules::with_published::<PickTable, _>(id, |t| t.map(|t| t.entries().to_vec()));
        assert_eq!(entries.and_then(|e| e.get(1).map(|e| e.serial)), Some(101), "the list's serial kept");
        let _ = serial.write(actor(1), 101);
        assert_eq!(pick(), Some(NODES + 0x100), "the same actor again: picked");

        assert_eq!(prefer_target(&main, &[ActorRef { address: actor(1), serial: 0 }]), 0, "no serial read: none");
        assert_eq!(prefer_target(&main, &[named(1), named(1)]), 1, "named twice: once");
        assert_eq!(prefer_target(&main, &[ActorRef { address: actor(1) + 4, serial: 101 }]), 0, "not an actor");
        let many: Vec<ActorRef> = (0..80).map(named).collect();
        assert_eq!(prefer_target(&main, &many), PREFER_MAX, "at most PREFER_MAX");
        assert_eq!(prefer_target(&main, &[]), 0, "none: the table taken back");
        assert_eq!(pick(), None);
    }

    /// Navi's attention is the actor her part's link names, with the kind while she attends (her mode otherwise); none
    /// while the link is empty, the part is not of her class, the table is too short, Link is absent, or the build
    /// does not name her.
    #[test]
    fn navis_attention_is_her_parts_link_and_kind() {
        const VAR: u64 = 0x8060_0000;
        const OWNER: u64 = 0x8061_0000;
        const PARTS: u64 = 0x8062_0000;
        const ARRAY: u64 = 0x8063_0000;
        const PART: u64 = 0x8064_0000;
        const VTABLE: u64 = 0x8065_0000;
        const HANDLE: u64 = 0x8066_0000;
        const NPC: u64 = 0x8067_0000;
        const CLASS: u64 = 0x8068_0000;
        link();
        for a in [VAR, OWNER, PARTS, ARRAY, PART, VTABLE, HANDLE, NPC] {
            fake::map(a, 0x2000);
        }
        fake::write_u64(VAR, OWNER);
        fake::write_u64(OWNER + layout::NAVI_OWNER_PARTS.offset(), PARTS);
        fake::write_u32(PARTS + layout::NAVI_PARTS_COUNT.offset(), 41);
        fake::write_u64(PARTS + layout::NAVI_PARTS.offset(), ARRAY);
        fake::write_u64(ARRAY + 8 * layout::NAVI_PART, PART);
        fake::write_u64(PART, VTABLE);
        fake::write_u64(VTABLE, CLASS);
        let at = PART + layout::NAVI_ATTENTION;
        fake::write_u64(at + 8, HANDLE);
        fake::write_u32(at + 0x10, 7);
        fake::write_u32(HANDLE + 0x48, 7);
        fake::write_u64(HANDLE + 0x40, NPC);
        fake::write_u32(NPC + 0x2c, 4);
        fake::write_u32(NPC + 0x458, 99);
        fake::write_u32(PART + layout::NAVI_MODE.offset(), layout::NAVI_MODE_ATTEND);
        fake::write_u32(PART + layout::NAVI_KIND.offset(), 2);
        fake::set_now(1_000);
        seen(LINK);
        assert_eq!(attention(), None, "the build does not name her");
        assert_eq!(features() & field::ATTENTION, 0);
        locations::set(Location::player_naviOwner, VAR);
        assert_eq!(features() & field::ATTENTION, 0, "her class not named");
        locations::set(Location::player_naviClass, CLASS);
        assert_ne!(features() & field::ATTENTION, 0);
        let npc = crate::actors::ActorRef { address: NPC, serial: 99 };
        assert_eq!(attention(), Some(Attention { target: npc, kind: 2 }));
        fake::write_u32(PART + layout::NAVI_MODE.offset(), 6);
        assert_eq!(attention(), Some(Attention { target: npc, kind: 6 }), "not attending: her mode");
        fake::write_u32(PART + layout::NAVI_MODE.offset(), layout::NAVI_MODE_ATTEND);
        fake::write_u32(at + 0x10, u32::MAX);
        assert_eq!(attention(), None, "attending to nothing");
        fake::write_u32(at + 0x10, 7);
        fake::write_u64(VTABLE, CLASS + 8);
        assert_eq!(attention(), None, "not her class");
        fake::write_u64(VTABLE, CLASS);
        fake::write_u32(PARTS + layout::NAVI_PARTS_COUNT.offset(), 34);
        assert_eq!(attention(), None, "a table without her index");
        fake::write_u32(PARTS + layout::NAVI_PARTS_COUNT.offset(), 41);
        assert!(attention().is_some());
        fake::write_u64(MOVEMENT + 24, LINK + 8);
        assert_eq!(attention(), None, "no Link");
    }

    #[test]
    fn attention_candidates_reads_live_nodes_in_order() {
        link();
        const COMPONENT: u64 = 0x8090_0000;
        const CLASS: u64 = COMPONENT + 0x200;
        const NODES: u64 = COMPONENT + 0x1000;
        fake::map(COMPONENT, 0x4000);
        locations::set(Location::player_attentionClass, CLASS);
        fake::write_u64(COMPONENTS + layout::COMPONENTS_ATTENTION.offset(), COMPONENT);
        fake::write_u64(COMPONENT, CLASS);
        fake::write_u64(COMPONENT + layout::ATTENTION_ACTOR.offset(), LINK);

        let a1 = COMPONENT + 0x2000;
        let a2 = COMPONENT + 0x2400;
        let _ = crate::layout::actors::SERIAL.write(a1, 101);
        let _ = crate::layout::actors::SERIAL.write(a2, 202);

        assert!(attention_candidates().is_empty());

        fake::set_now(1_000);
        seen(LINK);
        assert!(attention_candidates().is_empty());

        let entries = [a1, a2, a1];
        for (i, &act) in entries.iter().enumerate() {
            let nd = NODES + 0x100 + 8 * i as u64;
            let rec = NODES + 0x800 + 0x10 * i as u64;
            fake::write_u64(NODES + 8 * i as u64, nd);
            fake::write_u64(nd + layout::NODE_RECORD.offset(), rec);
            fake::write_u64(rec + layout::CANDIDATE_ACTOR.offset(), act);
        }
        fake::write_u64(COMPONENT + layout::ATTENTION_NODES.offset(), NODES);
        fake::write_u32(COMPONENT + layout::ATTENTION_CANDIDATES.offset(), 3);
        let got = attention_candidates();
        assert_eq!(
            got,
            vec![
                crate::actors::ActorRef { address: a1, serial: 101 },
                crate::actors::ActorRef { address: a2, serial: 202 },
            ]
        );
    }

    #[test]
    fn site_pick_promotes_winning_node_to_slot_zero() {
        const COMPONENT: u64 = 0x80a0_0000;
        const NODES: u64 = COMPONENT + 0x4000;
        static COUNTS: PickSiteCounts = PickSiteCounts::new();
        fake::map(COMPONENT, 0x8000);
        let a0 = COMPONENT + 0x1000;
        let a1 = COMPONENT + 0x2000;
        let n0 = NODES + 0x100;
        let n1 = NODES + 0x108;
        let r0 = NODES + 0x200;
        let r1 = NODES + 0x220;
        let _ = crate::layout::actors::SERIAL.write(a0, 11);
        let _ = crate::layout::actors::SERIAL.write(a1, 22);
        fake::write_u64(NODES, n0);
        fake::write_u64(NODES + 8, n1);
        fake::write_u64(n0 + layout::NODE_RECORD.offset(), r0);
        fake::write_u64(n1 + layout::NODE_RECORD.offset(), r1);
        fake::write_u64(r0 + layout::CANDIDATE_ACTOR.offset(), a0);
        fake::write_u64(r1 + layout::CANDIDATE_ACTOR.offset(), a1);
        fake::write_u64(COMPONENT + layout::ATTENTION_NODES.offset(), NODES);
        fake::write_u32(COMPONENT + layout::ATTENTION_CANDIDATES.offset(), 2);
        let mut e = [PickEntry::default(); PREFER_MAX];
        e[0] = PickEntry { actor: a1, serial: 22, pad: 0 };
        let t = PickTable { n: 1, pad: 0, e, counts: &COUNTS };
        assert_eq!(site_pick(&t, COMPONENT, n0), n1);
        assert_eq!(mem::read_ptr(NODES, 0), Some(n1), "winning node promoted to slot 0");
        assert_eq!(mem::read_ptr(NODES, 8), Some(n0), "old slot 0 swapped cleanly to idx 1");
    }
}
