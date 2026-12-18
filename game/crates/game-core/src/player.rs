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

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering, fence};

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
    /// All of them.
    pub const ALL: u32 = (1 << 13) - 1;
}

/// The fields this build can provide, as [`field`] bits (`game_player_features`): every one, on this game; his air
/// peak where the build names the life components' class, which tells his life component; what he is locked on to
/// where it names the attention system's variable; what Navi attends to where it names her owner and her class.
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

/// The last update's actor and when it was (both written by it, read by anyone: each whole).
struct LastSeen {
    actor: AtomicU64,
    ns: AtomicI64,
}

impl LastSeen {
    const fn new() -> Self {
        Self { actor: AtomicU64::new(0), ns: AtomicI64::new(0) }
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

/// Link's update, after its checks (`game_player_seen`): his actor, his air peak as his own thread has it, and now.
pub fn seen(actor: u64) {
    with_seen(|l| l.actor.store(actor, Ordering::Relaxed));
    sample_air_peak(actor);
    with_seen(|l| l.ns.store(host_sys::time::now_ns(), Ordering::Release));
}

/// His air peak as his last update's site sampled it, with the actor it is his for: written by [`sample_air_peak`]
/// alone (his update's site, on the one thread updating him), read by anyone as a pair (`seq` odd while it is
/// written). `peak` is the float's bits, with bit 32 set when it was read.
struct PeakSample {
    seq: AtomicU32,
    actor: AtomicU64,
    peak: AtomicU64,
}

impl PeakSample {
    const fn new() -> Self {
        Self { seq: AtomicU32::new(0), actor: AtomicU64::new(0), peak: AtomicU64::new(0) }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static PEAK_SAMPLE: PeakSample = PeakSample::new();

// (a fake game's memory is its thread's, and so is its sample: the tests run fake games side by side)
#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static PEAK_SAMPLE: PeakSample = const { PeakSample::new() };
}

fn with_sample<R>(f: impl FnOnce(&PeakSample) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&PEAK_SAMPLE)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        PEAK_SAMPLE.with(f)
    }
}

/// His air peak sampled on his own thread, at his update's site (`player.update`, in his movement update): the life
/// component's update that keeps it runs on that thread in his frame, so the value is one a whole update left, never
/// half of a store in progress. Published with `actor` as one pair for [`air_peak`].
fn sample_air_peak(actor: u64) {
    let v = air_peak_now(actor).map_or(0, |y| (1 << 32) | u64::from(y.to_bits()));
    with_sample(|p| {
        let s = p.seq.load(Ordering::Relaxed);
        p.seq.store(s.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        p.actor.store(actor, Ordering::Relaxed);
        p.peak.store(v, Ordering::Relaxed);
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
    with_sample(|p| {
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
fn now_actor_copied() -> Option<u64> {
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
    // Promote winning node into ATTENTION_NODES[0] under the list mutex so Block 2/3 (Navi, (A) Talk,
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

/// The most mods that may set an attention direction at once.
pub const ATTENTION_DIR_MAX: usize = 64;

/// Active horizontal attention direction override (`player.setAttentionDirection`), shared lock-free between the main
/// thread (`set_attention_direction`) and worker-thread attention hooks (`on_attention_basis`, `on_attention_score`).
struct AttentionDirState {
    on: AtomicBool,
    /// Packed `fx: f32` (low 32 bits) and `fz: f32` (high 32 bits).
    xz: AtomicU64,
}

impl AttentionDirState {
    const fn new() -> Self {
        Self { on: AtomicBool::new(false), xz: AtomicU64::new(0) }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static ATTENTION_DIR: AttentionDirState = AttentionDirState::new();

#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static ATTENTION_DIR: AttentionDirState = const { AttentionDirState::new() };
}

fn with_attention_dir<R>(f: impl FnOnce(&AttentionDirState) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&ATTENTION_DIR)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        ATTENTION_DIR.with(f)
    }
}

fn pack_xz(fx: f32, fz: f32) -> u64 {
    u64::from(fx.to_bits()) | (u64::from(fz.to_bits()) << 32)
}

fn unpack_xz(bits: u64) -> [f32; 2] {
    [f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32)]
}

/// Whether this build places all attention direction sites (`player.attentionBasis`, `player.attentionBasisOther`, `player.attentionScore`).
#[must_use]
pub fn attention_direction_available() -> bool {
    game_sites::placed("player.attentionBasis")
        && game_sites::placed("player.attentionBasisOther")
        && game_sites::placed("player.attentionScore")
}

/// Publishes the mods' winning horizontal attention direction (`yaw_deg`: 0 toward +z, 90 toward +x) or clears it.
pub fn set_attention_direction(_main: &game_sites::MainThread, yaw_deg: Option<f64>) {
    with_attention_dir(|s| match yaw_deg {
        Some(yaw) if yaw.is_finite() => {
            let (sy, cy) = yaw.to_radians().sin_cos();
            s.xz.store(pack_xz(sy as f32, cy as f32), Ordering::Relaxed);
            s.on.store(true, Ordering::Release);
        }
        _ => s.on.store(false, Ordering::Release),
    });
}

/// Resets the fake game's attention direction state at world start.
#[cfg(feature = "fake")]
pub fn fake_reset_attention_direction() {
    with_attention_dir(|s| {
        s.on.store(false, Ordering::Relaxed);
        s.xz.store(0, Ordering::Relaxed);
    });
}

/// Current active horizontal forward unit vector `[fx, fz]`, if any mod sets it. Lock-free, any thread.
#[must_use]
pub fn attention_direction() -> Option<[f32; 2]> {
    with_attention_dir(|s| {
        if !s.on.load(Ordering::Acquire) {
            return None;
        }
        let [fx, fz] = unpack_xz(s.xz.load(Ordering::Relaxed));
        if !fx.is_finite() || !fz.is_finite() {
            return None;
        }
        let len2 = fx * fx + fz * fz;
        ((len2 - 1.0).abs() <= 1e-3).then_some([fx, fz])
    })
}

/// Replaces `v0..v2` rotation columns with horizontal basis for `[fx, fz]`, preserving lane 3 (`link.pos`).
pub fn apply_attention_basis(g: &mut guest::GuestCtx<'_>, dir: Option<[f32; 2]>, receiver_is_link: bool) {
    if !receiver_is_link {
        return;
    }
    let Some([fx, fz]) = dir else { return };
    // (row 0 = [fz, 0, fx, px], row 1 = [0, 1, 0, py], row 2 = [-fx, 0, fz, pz], matching ROT layout)
    let replace = |g: &mut guest::GuestCtx<'_>, reg: usize, x: f32, y: f32, z: f32| {
        let [_, hi] = g.vreg(reg);
        let lo = u64::from(x.to_bits()) | (u64::from(y.to_bits()) << 32);
        let hi = u64::from(z.to_bits()) | (hi & 0xffff_ffff_0000_0000);
        g.set_vreg(reg, [lo, hi]);
    };
    replace(g, 0, fz, 0.0, fx);
    replace(g, 1, 0.0, 1.0, 0.0);
    replace(g, 2, -fx, 0.0, fz);
}

/// Replaces `s0` (`fx`) and `s2` (`fz`) in the candidate priority scorer for Link.
pub fn apply_attention_score(g: &mut guest::GuestCtx<'_>, dir: Option<[f32; 2]>, receiver_is_link: bool) {
    if !receiver_is_link {
        return;
    }
    let Some([fx, fz]) = dir else { return };
    g.set_vreg_f32(0, fx);
    g.set_vreg_f32(2, fz);
}

/// Engine callback for `player.attentionBasis` (worker thread).
pub fn on_attention_basis(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(dir) = attention_direction() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_BASIS_RECEIVER_REG);
    let is_link = actor() == Some(receiver);
    apply_attention_basis(cx.guest(), Some(dir), is_link);
    0
}

/// Engine callback for `player.attentionScore` (worker thread).
pub fn on_attention_score(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(dir) = attention_direction() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_SCORE_RECEIVER_REG);
    let is_link = actor() == Some(receiver);
    apply_attention_score(cx.guest(), Some(dir), is_link);
    0
}

/// The most mods that may set attention scoring weights at once.
pub const ATTENTION_SCORING_MAX: usize = 64;

/// How `player.setAttentionScoring` treats actor-owned attention zones (`exp=False` / `receiver_owned == 0`),
/// such as Ganon's 145 deg lock-on cone, shopkeepers, signs, and tombstones.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReceiverOwnedMode {
    /// Leave native actor-owned ranges and cones untouched (progression-safe default).
    #[default]
    Keep = 0,
    /// Allow gentle up to 1.5x range expansion without altering actor-owned cones or shrinking below native radius.
    ExpandRange = 1,
    /// Apply `range_scale` and widened `max_angle` to actor-owned zones too, never shrinking below native cone or radius when enlarging.
    Full = 2,
}

impl ReceiverOwnedMode {
    /// Decodes a byte stored in [`AttentionScoringState`], falling back to [`Self::Keep`].
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ExpandRange,
            2 => Self::Full,
            _ => Self::Keep,
        }
    }
}

/// Custom candidate priority scoring weights, range multiplier/ceiling, cone override, and priority-band controls (`player.setAttentionScoring`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttentionScoring {
    /// Exponent on normalized angle alignment `(0.5 * (1 + cos(theta))).powf(angle_weight)` (0..=32).
    pub angle_weight: f32,
    /// Exponent on native distance decay `dist_factor.powf(distance_weight)` (0..=8).
    pub distance_weight: f32,
    /// Half-angle cone limit in degrees (5..=180); overrides native cone & sets out-of-cone score to 0.
    pub max_angle: f32,
    /// Exponential decay per metre of perpendicular distance from the forward center aim ray (`2^(-line_weight * d_ray)`, 0..=4).
    pub line_weight: f32,
    /// Multiplier on native client detection radius in `f_807a9600` (0.25..=4.0, default 1.0).
    pub range_scale: f32,
    /// Hard maximum distance ceiling in metres (0 = disabled, otherwise capped to `<= max_distance` up to 60 m; when `range_scale >= 1.0`, bosses with larger native radii keep at least their native radius).
    pub max_distance: f32,
    /// Blend weight for native actor `[s1, s2]` priority bands on LockOn candidates (`0.0` = pure Multiply gradient, `1.0` = vanilla bands).
    pub native_priority_weight: f32,
    /// Scale factor for native `s15` lock-on/Navi stability hysteresis bonus on LockOn candidates (`0.0` = none, `1.0` = vanilla).
    pub hysteresis_scale: f32,
    /// How to handle actor-owned zones (`receiver_owned == 0`).
    pub receiver_owned_mode: ReceiverOwnedMode,
}

impl Default for AttentionScoring {
    fn default() -> Self {
        Self {
            angle_weight: 1.0,
            distance_weight: 1.0,
            max_angle: 180.0,
            line_weight: 0.0,
            range_scale: 1.0,
            max_distance: 0.0,
            native_priority_weight: 1.0,
            hysteresis_scale: 1.0,
            receiver_owned_mode: ReceiverOwnedMode::Keep,
        }
    }
}

/// Active attention scoring override, shared lock-free between the main thread and `player.attention*` sites.
struct AttentionScoringState {
    on: AtomicBool,
    angle_bits: AtomicU32,
    dist_bits: AtomicU32,
    max_angle_bits: AtomicU32,
    line_weight_bits: AtomicU32,
    range_scale_bits: AtomicU32,
    max_dist_bits: AtomicU32,
    native_priority_bits: AtomicU32,
    hysteresis_bits: AtomicU32,
    receiver_owned_mode: AtomicU8,
}

impl AttentionScoringState {
    const fn new() -> Self {
        Self {
            on: AtomicBool::new(false),
            angle_bits: AtomicU32::new(1.0f32.to_bits()),
            dist_bits: AtomicU32::new(1.0f32.to_bits()),
            max_angle_bits: AtomicU32::new(180.0f32.to_bits()),
            line_weight_bits: AtomicU32::new(0.0f32.to_bits()),
            range_scale_bits: AtomicU32::new(1.0f32.to_bits()),
            max_dist_bits: AtomicU32::new(0.0f32.to_bits()),
            native_priority_bits: AtomicU32::new(1.0f32.to_bits()),
            hysteresis_bits: AtomicU32::new(1.0f32.to_bits()),
            receiver_owned_mode: AtomicU8::new(ReceiverOwnedMode::Keep as u8),
        }
    }
}

#[cfg(not(any(test, feature = "fake")))]
static ATTENTION_SCORING: AttentionScoringState = AttentionScoringState::new();

#[cfg(any(test, feature = "fake"))]
std::thread_local! {
    static ATTENTION_SCORING: AttentionScoringState = const { AttentionScoringState::new() };
}

fn with_attention_scoring<R>(f: impl FnOnce(&AttentionScoringState) -> R) -> R {
    #[cfg(not(any(test, feature = "fake")))]
    {
        f(&ATTENTION_SCORING)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        ATTENTION_SCORING.with(f)
    }
}

/// Whether this build places `player.attentionScoreWeight`.
#[must_use]
pub fn attention_scoring_available() -> bool {
    game_sites::placed("player.attentionScoreWeight")
}

fn attention_scoring_valid(c: AttentionScoring) -> bool {
    c.angle_weight.is_finite()
        && c.distance_weight.is_finite()
        && c.max_angle.is_finite()
        && c.line_weight.is_finite()
        && c.range_scale.is_finite()
        && c.max_distance.is_finite()
        && c.native_priority_weight.is_finite()
        && c.hysteresis_scale.is_finite()
        && (0.0..=32.0).contains(&c.angle_weight)
        && (0.0..=8.0).contains(&c.distance_weight)
        && (5.0..=180.0).contains(&c.max_angle)
        && (0.0..=4.0).contains(&c.line_weight)
        && (0.25..=4.0).contains(&c.range_scale)
        && (0.0..=60.0).contains(&c.max_distance)
        && (0.0..=1.0).contains(&c.native_priority_weight)
        && (0.0..=1.0).contains(&c.hysteresis_scale)
}

/// Publishes the mods' winning attention scoring parameters or clears them.
pub fn set_attention_scoring(_main: &game_sites::MainThread, cfg: Option<AttentionScoring>) {
    with_attention_scoring(|s| match cfg {
        Some(c) if attention_scoring_valid(c) => {
            s.angle_bits.store(c.angle_weight.to_bits(), Ordering::Relaxed);
            s.dist_bits.store(c.distance_weight.to_bits(), Ordering::Relaxed);
            s.max_angle_bits.store(c.max_angle.to_bits(), Ordering::Relaxed);
            s.line_weight_bits.store(c.line_weight.to_bits(), Ordering::Relaxed);
            s.range_scale_bits.store(c.range_scale.to_bits(), Ordering::Relaxed);
            s.max_dist_bits.store(c.max_distance.to_bits(), Ordering::Relaxed);
            s.native_priority_bits.store(c.native_priority_weight.to_bits(), Ordering::Relaxed);
            s.hysteresis_bits.store(c.hysteresis_scale.to_bits(), Ordering::Relaxed);
            s.receiver_owned_mode.store(c.receiver_owned_mode as u8, Ordering::Relaxed);
            s.on.store(true, Ordering::Release);
        }
        _ => s.on.store(false, Ordering::Release),
    });
}

/// Resets the fake game's attention scoring state at world start.
#[cfg(feature = "fake")]
pub fn fake_reset_attention_scoring() {
    with_attention_scoring(|s| {
        s.on.store(false, Ordering::Relaxed);
        s.angle_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.dist_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.max_angle_bits.store(180.0f32.to_bits(), Ordering::Relaxed);
        s.line_weight_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        s.range_scale_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.max_dist_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        s.native_priority_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.hysteresis_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        s.receiver_owned_mode.store(ReceiverOwnedMode::Keep as u8, Ordering::Relaxed);
    });
}

/// Current active attention scoring parameters, if any mod sets them. Lock-free, any thread.
#[must_use]
pub fn attention_scoring() -> Option<AttentionScoring> {
    with_attention_scoring(|s| {
        if !s.on.load(Ordering::Acquire) {
            return None;
        }
        let cfg = AttentionScoring {
            angle_weight: f32::from_bits(s.angle_bits.load(Ordering::Relaxed)),
            distance_weight: f32::from_bits(s.dist_bits.load(Ordering::Relaxed)),
            max_angle: f32::from_bits(s.max_angle_bits.load(Ordering::Relaxed)),
            line_weight: f32::from_bits(s.line_weight_bits.load(Ordering::Relaxed)),
            range_scale: f32::from_bits(s.range_scale_bits.load(Ordering::Relaxed)),
            max_distance: f32::from_bits(s.max_dist_bits.load(Ordering::Relaxed)),
            native_priority_weight: f32::from_bits(s.native_priority_bits.load(Ordering::Relaxed)),
            hysteresis_scale: f32::from_bits(s.hysteresis_bits.load(Ordering::Relaxed)),
            receiver_owned_mode: ReceiverOwnedMode::from_u8(s.receiver_owned_mode.load(Ordering::Relaxed)),
        };
        attention_scoring_valid(cfg).then_some(cfg)
    })
}

/// Computes the combined priority factor replacing `native_angle * native_dist` in `f_807a9200`.
#[must_use]
pub fn compute_attention_score_factor(native_angle: f32, native_dist: f32, dist_2d: f32, cfg: AttentionScoring) -> f32 {
    if !native_angle.is_finite() || !native_dist.is_finite() {
        return 0.0;
    }
    // f_807a9200 computes angle_factor = (0.45 * cos(theta) + 0.55) ^ 0.1.
    let cos_theta = ((f64::from(native_angle).clamp(0.0, 1.0).powi(10) - 0.55) / 0.45).clamp(-1.0, 1.0);
    let theta_deg = cos_theta.acos().to_degrees();
    if theta_deg > f64::from(cfg.max_angle) {
        return 0.0;
    }
    let d2 = if dist_2d.is_finite() && dist_2d >= 0.0 { f64::from(dist_2d) } else { 0.0 };
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    let d_ray = if cos_theta >= 0.0 { d2 * sin_theta } else { d2 };
    let line_term = 2.0f64.powf(-f64::from(cfg.line_weight) * d_ray);
    let angle_term = (0.5 * (1.0 + cos_theta)).clamp(0.0, 1.0).powf(f64::from(cfg.angle_weight));
    let dist_term = f64::from(native_dist).clamp(0.0, 1.0).powf(f64::from(cfg.distance_weight));
    (dist_term * line_term * angle_term).clamp(0.0, 1.0) as f32
}

/// Applies custom scoring weights to `s0` (combined factor) and `s8` (1.0), and optionally blends native `[s1, s2]`
/// priority bands + `s15` hysteresis for LockOn candidates (`is_lock_on == true`), leaving `(A)` Talk/Check/Ocarina intact.
pub fn apply_attention_score_weight(
    g: &mut guest::GuestCtx<'_>,
    cfg: Option<AttentionScoring>,
    receiver_is_link: bool,
    is_lock_on: bool,
) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    let native_angle = g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG);
    let native_dist = g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG);
    let dx = g.vreg_f32(layout::ATTENTION_SCORE_DX_VREG);
    let dz = g.vreg_f32(layout::ATTENTION_SCORE_DZ_VREG);
    let dist_2d = if dx.is_finite() && dz.is_finite() { dx.hypot(dz) } else { 0.0 };
    let combined = compute_attention_score_factor(native_angle, native_dist, dist_2d, c);
    g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, combined);
    g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, 1.0);

    if is_lock_on && (c.native_priority_weight < 1.0 - 1e-4 || c.hysteresis_scale < 1.0 - 1e-4) {
        let s1 = g.vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG);
        let s2 = g.vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG);
        let s15 = g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG);
        if s1.is_finite() && s2.is_finite() {
            if combined <= 0.0 {
                // Keep out-of-cone candidates at 0.0 so higher-tier targets outside maxAngle cannot steal lock-on.
                g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, 0.0);
                g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, 0.0);
                g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.0);
                g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 0.0);
                g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.0);
            } else {
                let alpha = c.native_priority_weight.clamp(0.0, 1.0);
                let beta = c.hysteresis_scale.clamp(0.0, 1.0);
                let native_span = (s2 - s1).max(0.0);
                let new_s1 = alpha * s1;
                let new_s2 = new_s1 + (1.0 - alpha) + alpha * native_span;
                let new_s15 = if s15.is_finite() { beta * s15 } else { 0.0 };
                g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, new_s1);
                g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, new_s2);
                g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, new_s15);
            }
        }
    }
}

/// Returns the preferred target's table index (`0..`) when `candidate_actor` matches an entry in `player.lockOnPick`.
fn preferred_target_rank(candidate_actor: u64) -> Option<usize> {
    if candidate_actor == 0 {
        return None;
    }
    let id = game_sites::TableId::by_name(PICK_TABLE)?;
    let serial = crate::layout::actors::SERIAL.read(candidate_actor)?;
    game_sites::rules::with_live::<PickTable, _>(id, |t| {
        t.and_then(|table| table.entries().iter().position(|e| e.actor == candidate_actor && e.serial == serial))
    })
}

/// Boosts `s15` (`fadd s3, s1, s15` in `f_807a9200`) and sets `s0 = 1.0, s8 = 1.0` when scoring Link's preferred actor,
/// overcoming native per-actor priority bands `[s1, s2]` so `ATTENTION_NODES[0]`, Navi, `(A) Talk`, and camera agree.
pub fn apply_preferred_score_boost(
    g: &mut guest::GuestCtx<'_>,
    rank: Option<usize>,
    receiver_is_link: bool,
) -> bool {
    if !receiver_is_link {
        return false;
    }
    let Some(r) = rank else { return false };
    let boost = 10_000.0 - (r as f32) * 100.0;
    g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, 1.0);
    g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, 1.0);
    g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, boost);
    true
}

/// Engine callback for `player.attentionScoreWeight` (worker thread).
pub fn on_attention_score_weight(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let receiver = cx.guest().x(layout::ATTENTION_SCORE_RECEIVER_REG);
    if actor() != Some(receiver) {
        return 0;
    }
    let record = cx.guest().x(layout::ATTENTION_SCORE_RECORD_REG);
    let candidate = if record != 0 { ptr_at(record, layout::CANDIDATE_ACTOR).unwrap_or(0) } else { 0 };
    if apply_preferred_score_boost(cx.guest(), preferred_target_rank(candidate), true) {
        return 0;
    }
    let Some(cfg) = attention_scoring() else { return 0 };
    let is_lock_on =
        record != 0 && layout::NODE_RECORD_ATTENTION_TYPE.read(record) == Some(layout::ATTENTION_TYPE_LOCK_ON);
    apply_attention_score_weight(cx.guest(), Some(cfg), true, is_lock_on);
    0
}

/// Scales/caps the candidate detection radius `s0` in `f_807a9600` with boss-safe ceiling and `ReceiverOwnedMode`.
pub fn apply_attention_range(
    g: &mut guest::GuestCtx<'_>,
    cfg: Option<AttentionScoring>,
    receiver_is_link: bool,
    receiver_owned: bool,
) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    let r = g.vreg_f32(layout::ATTENTION_RANGE_VREG);
    if !r.is_finite() || r <= 0.0 {
        return;
    }
    let mut scaled = if receiver_owned {
        if (c.range_scale - 1.0).abs() < 1e-4 && c.max_distance <= 0.0 {
            return;
        }
        let s = r * c.range_scale;
        if c.max_distance > 0.0 {
            // Never shrink bosses with huge native radii (e.g., Bongo Bongo 40m, Twinrova 36m) below `r` when enlarging.
            let ceiling = if c.range_scale >= 1.0 { c.max_distance.max(r) } else { c.max_distance };
            s.min(ceiling)
        } else {
            s
        }
    } else {
        match c.receiver_owned_mode {
            ReceiverOwnedMode::Keep => return,
            ReceiverOwnedMode::ExpandRange => {
                let eff_scale = c.range_scale.clamp(1.0, 1.5);
                if (eff_scale - 1.0).abs() < 1e-4 {
                    return;
                }
                let s = r * eff_scale;
                if c.max_distance > 0.0 { s.min(c.max_distance.max(r)) } else { s }
            }
            ReceiverOwnedMode::Full => {
                if (c.range_scale - 1.0).abs() < 1e-4 && c.max_distance <= 0.0 {
                    return;
                }
                let s = r * c.range_scale;
                if c.max_distance > 0.0 {
                    let ceiling = if c.range_scale >= 1.0 { c.max_distance.max(r) } else { c.max_distance };
                    s.min(ceiling)
                } else {
                    s
                }
            }
        }
    };
    if scaled.is_finite() && scaled > 0.1 {
        scaled = scaled.max(0.1);
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, scaled);
    }
}

/// Engine callback for `player.attentionRange` / `player.attentionRangeOther` (worker thread).
pub fn on_attention_range(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(cfg) = attention_scoring() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_RANGE_RECEIVER_REG);
    if actor() != Some(receiver) {
        return 0;
    }
    let client = cx.guest().x(layout::ATTENTION_RANGE_CLIENT_REG);
    let owned = client != 0 && layout::ATTENTION_CLIENT_RECEIVER_OWNED.read(client) == Some(1);
    apply_attention_range(cx.guest(), Some(cfg), true, owned);
    0
}

/// Expands/scales the broad-phase squared distance gate `s1` in `f_807a9600` when raising detection range.
pub fn apply_attention_broad_range(
    g: &mut guest::GuestCtx<'_>,
    cfg: Option<AttentionScoring>,
    receiver_is_link: bool,
) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    if c.range_scale <= 1.0 + 1e-4 && c.max_distance <= 0.0 {
        return;
    }
    let range_sq = g.vreg_f32(layout::ATTENTION_BROAD_RANGE_SQ_VREG);
    if !range_sq.is_finite() || range_sq <= 0.0 {
        return;
    }
    let scale = c.range_scale.max(1.0);
    let next = (range_sq * scale * scale).max(c.max_distance * c.max_distance);
    if next.is_finite() && next > range_sq {
        g.set_vreg_f32(layout::ATTENTION_BROAD_RANGE_SQ_VREG, next);
    }
}

/// Engine callback for `player.attentionBroadRange` (worker thread).
pub fn on_attention_broad_range(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(cfg) = attention_scoring() else { return 0 };
    let component = cx.guest().x(layout::ATTENTION_BROAD_RANGE_COMPONENT_REG);
    let receiver = layout::ATTENTION_ACTOR.read(component);
    let is_link = receiver.is_some() && receiver == actor();
    apply_attention_broad_range(cx.guest(), Some(cfg), is_link);
    0
}

/// Overrides the half-angle cone limit `s10` (degrees) for Link's receiver-owned cones, and optionally widens
/// actor-owned cones when `receiver_owned_mode == ReceiverOwnedMode::Full` (never shrinking below native cone).
pub fn apply_attention_cone(
    g: &mut guest::GuestCtx<'_>,
    cfg: Option<AttentionScoring>,
    receiver_is_link: bool,
    receiver_owned: bool,
) {
    if !receiver_is_link {
        return;
    }
    let Some(c) = cfg else { return };
    let angle = c.max_angle.clamp(5.0, 180.0);
    if receiver_owned {
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, angle);
    } else if matches!(c.receiver_owned_mode, ReceiverOwnedMode::Full) {
        let cur = g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG);
        let next = if cur.is_finite() && cur > 0.0 { cur.max(angle) } else { angle };
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, next);
    }
}

/// Engine callback for `player.attentionCone` / `player.attentionConeOther` (worker thread).
pub fn on_attention_cone(cx: &mut game_sites::SiteCx<'_, '_>) -> i32 {
    let Some(cfg) = attention_scoring() else { return 0 };
    let receiver = cx.guest().x(layout::ATTENTION_CONE_RECEIVER_REG);
    if actor() != Some(receiver) {
        return 0;
    }
    let client = cx.guest().x(layout::ATTENTION_CONE_CLIENT_REG);
    let owned = client != 0 && layout::ATTENTION_CLIENT_RECEIVER_OWNED.read(client) == Some(1);
    apply_attention_cone(cx.guest(), Some(cfg), true, owned);
    0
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

/// Whether this build can read Link's live Z-targeting candidates (`player.attentionCandidates`):
/// it names Link's attention component class (`Location::player_attentionClass`).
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
    fn attention_direction_updates_basis_and_score_for_link_only() {
        fn lanes(v: [u64; 2]) -> [f32; 4] {
            [
                f32::from_bits(v[0] as u32),
                f32::from_bits((v[0] >> 32) as u32),
                f32::from_bits(v[1] as u32),
                f32::from_bits((v[1] >> 32) as u32),
            ]
        }
        fn pack_vreg(l: [f32; 4]) -> [u64; 2] {
            let b = l.map(f32::to_bits);
            [u64::from(b[0]) | (u64::from(b[1]) << 32), u64::from(b[2]) | (u64::from(b[3]) << 32)]
        }

        let main = game_sites::MainThread::for_tests();
        set_attention_direction(&main, None);
        assert_eq!(attention_direction(), None);

        set_attention_direction(&main, Some(f64::NAN));
        assert_eq!(attention_direction(), None, "non-finite yaw ignored");

        set_attention_direction(&main, Some(90.0));
        let dir = attention_direction().expect("90 deg set");
        assert!((dir[0] - 1.0).abs() < 1e-6 && dir[1].abs() < 1e-6);

        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        g.set_vreg(0, pack_vreg([1.0, 0.0, 0.0, 12.5]));
        g.set_vreg(1, pack_vreg([0.0, 1.0, 0.0, -3.25]));
        g.set_vreg(2, pack_vreg([0.0, 0.0, 1.0, 44.0]));
        g.set_vreg_f32(2, 0.25);

        apply_attention_basis(&mut g, Some(dir), false);
        assert_eq!(lanes(g.vreg(1)), [0.0, 1.0, 0.0, -3.25], "non-Link receiver untouched");

        // Re-set v2 since set_vreg_f32(2, ...) overwrote v2 above; separate ctx checks score.
        g.set_vreg(2, pack_vreg([0.0, 0.0, 1.0, 44.0]));
        apply_attention_basis(&mut g, Some(dir), true);
        let v0 = lanes(g.vreg(0));
        let v1 = lanes(g.vreg(1));
        let v2 = lanes(g.vreg(2));
        assert!((v0[0] - 0.0).abs() < 1e-6 && v0[1] == 0.0 && (v0[2] - 1.0).abs() < 1e-6);
        assert_eq!(v0[3], 12.5, "link.x preserved");
        assert_eq!(v1, [0.0, 1.0, 0.0, -3.25], "up and link.y preserved");
        assert!((v2[0] + 1.0).abs() < 1e-6 && v2[1] == 0.0 && v2[2].abs() < 1e-6);
        assert_eq!(v2[3], 44.0, "link.z preserved");

        let mut score_raw = guest::Ctx::zeroed();
        let mut sg = guest::GuestCtx::new(&mut score_raw);
        sg.set_vreg_f32(0, 0.25);
        sg.set_vreg_f32(2, -0.75);
        apply_attention_score(&mut sg, Some(dir), false);
        assert_eq!((sg.vreg_f32(0), sg.vreg_f32(2)), (0.25, -0.75));
        apply_attention_score(&mut sg, Some(dir), true);
        assert!((sg.vreg_f32(0) - 1.0).abs() < 1e-6 && sg.vreg_f32(2).abs() < 1e-6);

        // Verify dot-product transformation matches f_807a9600 (delta = target - link = (+5, 0, 0) at yaw = 90 -> localZ = +5, localX = 0).
        let (dx, dy, dz) = (5.0f32, 0.0f32, 0.0f32);
        let local_x = dx * v0[0] + dy * v1[0] + dz * v2[0];
        let local_y = dx * v0[1] + dy * v1[1] + dz * v2[1];
        let local_z = dx * v0[2] + dy * v1[2] + dz * v2[2];
        assert!(local_x.abs() < 1e-6 && local_y == 0.0 && (local_z - 5.0).abs() < 1e-6);

        // Also cover 0, 180, -90 degrees and dir = None leaving registers untouched.
        for (yaw, exp_fx, exp_fz) in [(0.0f64, 0.0f32, 1.0f32), (180.0, 0.0, -1.0), (-90.0, -1.0, 0.0)] {
            set_attention_direction(&main, Some(yaw));
            let d = attention_direction().expect("finite yaw");
            assert!((d[0] - exp_fx).abs() < 1e-6 && (d[1] - exp_fz).abs() < 1e-6, "yaw {yaw}");
            g.set_vreg(0, pack_vreg([9.0, 9.0, 9.0, 1.0]));
            g.set_vreg(1, pack_vreg([9.0, 9.0, 9.0, 2.0]));
            g.set_vreg(2, pack_vreg([9.0, 9.0, 9.0, 3.0]));
            apply_attention_basis(&mut g, Some(d), true);
            let b0 = lanes(g.vreg(0));
            let b2 = lanes(g.vreg(2));
            assert!((b0[0] - exp_fz).abs() < 1e-6 && (b0[2] - exp_fx).abs() < 1e-6 && b0[3] == 1.0);
            assert!((b2[0] + exp_fx).abs() < 1e-6 && (b2[2] - exp_fz).abs() < 1e-6 && b2[3] == 3.0);
        }
        apply_attention_basis(&mut g, None, true);
        assert_eq!(lanes(g.vreg(0))[3], 1.0);

        set_attention_direction(&main, None);
        assert_eq!(attention_direction(), None);
    }

    #[test]
    fn attention_scoring_prioritizes_center_target_over_closer_side_target() {
        let main = game_sites::MainThread::for_tests();
        set_attention_scoring(&main, None);
        assert_eq!(attention_scoring(), None);

        let cfg = AttentionScoring {
            angle_weight: 0.25,
            distance_weight: 0.75,
            max_angle: 65.0,
            line_weight: 0.45,
            range_scale: 2.0,
            max_distance: 22.0,
            ..AttentionScoring::default()
        };
        set_attention_scoring(&main, Some(cfg));
        assert_eq!(attention_scoring(), Some(cfg));

        // Exact native factor formula from f_807a9200:
        let native_angle = |deg: f64| -> f32 { ((0.45 * deg.to_radians().cos() + 0.55).powf(0.1)) as f32 };
        let native_dist = |dist_m: f64| -> f32 { 2.0f64.powf(-0.1 * (dist_m - 2.0).max(0.0)) as f32 };

        // Middle target at 0 deg, 12m vs closer side target at 35 deg, 4m
        let a_mid = native_angle(0.0);
        let d_mid = native_dist(12.0);
        let a_side = native_angle(35.0);
        let d_side = native_dist(4.0);

        // Confirm native game loses to the side target:
        assert!(a_side * d_side > a_mid * d_mid, "native formula favors closer side target");

        // With tuned Multiply (Radial * CenterLine * Angle), middle target beats closer off-line side target:
        let mid_score = compute_attention_score_factor(a_mid, d_mid, 12.0, cfg);
        let side_score = compute_attention_score_factor(a_side, d_side, 4.0, cfg);
        assert!(mid_score > side_score, "mid {mid_score} must beat side {side_score}");

        // Pure radial x center-line mode (angle_weight=0, max_angle=180) keeps radial symmetry behind Link (cos < 0):
        let sym_cfg = AttentionScoring { angle_weight: 0.0, max_angle: 180.0, ..cfg };
        let back_left = compute_attention_score_factor(native_angle(120.0), native_dist(5.0), 5.0, sym_cfg);
        let straight_back = compute_attention_score_factor(native_angle(180.0), native_dist(5.0), 5.0, sym_cfg);
        assert!((back_left - straight_back).abs() < 1e-5, "behind Link depends purely on radial distance");

        // Outside maxAngle (70 > 65) scores 0:
        let out_score = compute_attention_score_factor(native_angle(70.0), d_side, 4.0, cfg);
        assert_eq!(out_score, 0.0);

        let eval_native = |g: &guest::GuestCtx<'_>| -> f32 {
            let s0 = g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG);
            let s8 = g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG);
            let s1 = g.vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG);
            let s2 = g.vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG);
            let s15 = g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG);
            (s0 * s8) * (s2 - s1) + (s1 + s15)
        };

        // Non-Link receiver and None cfg leave s0/s8/s1/s2/s15 untouched:
        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, a_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, d_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DX_VREG, 0.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DZ_VREG, 12.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.1);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 0.6);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.2);
        apply_attention_score_weight(&mut g, Some(cfg), false, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG), a_mid);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG), d_mid);

        apply_attention_score_weight(&mut g, None, true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG), a_mid);

        // NativePriorityWeight = 1.0 leaves s1/s2/s15 untouched:
        apply_attention_score_weight(&mut g, Some(cfg), true, true);
        assert!((g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG) - mid_score).abs() < 1e-6);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG), 1.0);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG), 0.1);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG), 0.6);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 0.2);

        // Pure Multiply (alpha=0, beta=0) ignores [s1, s2] and s15 for LockOn, and zeros out-of-cone:
        let pure_cfg = AttentionScoring { native_priority_weight: 0.0, hysteresis_scale: 0.0, ..cfg };
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, a_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, d_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.6);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 1.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.25);
        apply_attention_score_weight(&mut g, Some(pure_cfg), true, true);
        assert!((eval_native(&g) - mid_score).abs() < 1e-5, "pure score matches Multiply factor");

        // Non-LockOn (e.g. (A) Talk / Ocarina trigger) preserves [s1, s2, s15] even in Pure mode:
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, a_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, d_mid);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.6);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 1.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.25);
        apply_attention_score_weight(&mut g, Some(pure_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG), 0.6);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 0.25);

        // Out-of-cone LockOn (70 > 65) zeros s1/s2/s15 so high-tier actors behind/side cannot steal:
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, native_angle(70.0));
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, native_dist(4.0));
        g.set_vreg_f32(layout::ATTENTION_SCORE_DX_VREG, 4.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DZ_VREG, 0.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, 0.7);
        g.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, 1.0);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.2);
        apply_attention_score_weight(&mut g, Some(pure_cfg), true, true);
        assert_eq!(eval_native(&g), 0.0);

        // Balanced hybrid (alpha=0.25, beta=0.35): dead-center lower-tier beats off-center higher-tier,
        // while same-angle higher-tier wins tie:
        let bal_cfg = AttentionScoring { native_priority_weight: 0.25, hysteresis_scale: 0.35, ..cfg };
        let score_cand = |angle_deg: f64, dist_m: f64, s1: f32, s2: f32, s15: f32| -> f32 {
            let mut r = guest::Ctx::zeroed();
            let mut ctx = guest::GuestCtx::new(&mut r);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, native_angle(angle_deg));
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, native_dist(dist_m));
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_DX_VREG, 0.0);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_DZ_VREG, dist_m as f32);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_MIN_PRIO_VREG, s1);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_MAX_PRIO_VREG, s2);
            ctx.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, s15);
            apply_attention_score_weight(&mut ctx, Some(bal_cfg), true, true);
            eval_native(&ctx)
        };
        let center_scarecrow = score_cand(0.0, 7.0, 0.0, 0.5, 0.0);
        let side_npc = score_cand(30.0, 6.0, 0.5, 1.0, 0.0);
        assert!(center_scarecrow > side_npc, "center {center_scarecrow} > side {side_npc}");
        let center_enemy = score_cand(0.0, 7.0, 0.5, 1.0, 0.0);
        assert!(center_enemy > center_scarecrow, "same-aim enemy {center_enemy} > scarecrow {center_scarecrow}");

        // Boss-safe range ceiling: Bongo Bongo (40m) keeps 40m even with max_distance=22,
        // while 8m scales to 16m and 15m caps at 22m:
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 40.0);
        apply_attention_range(&mut g, Some(cfg), true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 40.0);

        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 8.0);
        apply_attention_range(&mut g, Some(cfg), true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 16.0);

        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 15.0);
        apply_attention_range(&mut g, Some(cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 15.0, "Keep ignores receiver_owned=false");
        apply_attention_range(&mut g, Some(cfg), true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 22.0); // min(15*2, 22)

        // ReceiverOwnedMode::ExpandRange expands up to 1.5x without changing cone:
        let expand_cfg = AttentionScoring { receiver_owned_mode: ReceiverOwnedMode::ExpandRange, ..cfg };
        g.set_vreg_f32(layout::ATTENTION_RANGE_VREG, 4.0);
        apply_attention_range(&mut g, Some(expand_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_RANGE_VREG), 6.0);
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, 45.0);
        apply_attention_cone(&mut g, Some(expand_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 45.0);

        // ReceiverOwnedMode::Full widens actor-owned cone, NEVER shrinking Ganon's 145 deg cone:
        let full_cfg = AttentionScoring { receiver_owned_mode: ReceiverOwnedMode::Full, ..cfg };
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, 45.0);
        apply_attention_cone(&mut g, Some(full_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 65.0);
        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, 145.0);
        apply_attention_cone(&mut g, Some(full_cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 145.0);

        g.set_vreg_f32(layout::ATTENTION_BROAD_RANGE_SQ_VREG, 225.0);
        apply_attention_broad_range(&mut g, Some(cfg), true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_BROAD_RANGE_SQ_VREG), 900.0);

        g.set_vreg_f32(layout::ATTENTION_CONE_DEG_VREG, 40.0);
        apply_attention_cone(&mut g, Some(cfg), true, false);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 40.0);
        apply_attention_cone(&mut g, Some(cfg), true, true);
        assert_eq!(g.vreg_f32(layout::ATTENTION_CONE_DEG_VREG), 65.0);

        set_attention_scoring(&main, None);
        assert_eq!(attention_scoring(), None);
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

        // Before Link is seen in play -> empty
        assert!(attention_candidates().is_empty());

        fake::set_now(1_000);
        seen(LINK);
        assert!(attention_candidates().is_empty());

        // Populate two candidates + one duplicate entry of a1
        let entries = [a1, a2, a1];
        for (i, &act) in entries.iter().enumerate() {
            let nd = NODES + 0x100 + 8 * i as u64;
            let rec = NODES + 0x800 + 0x10 * i as u64;
            fake::write_u64(NODES + 8 * i as u64, nd);
            fake::write_u64(nd + layout::NODE_RECORD.offset(), rec);
            fake::write_u64(rec + layout::CANDIDATE_ACTOR.offset(), act);
        }
        fake::write_u64(COMPONENT + layout::ATTENTION_NODES.offset(), NODES);
        fake::write_u32(COMPONENT + layout::ATTENTION_CANDIDATES.offset(), entries.len() as u32);

        assert_eq!(
            attention_candidates(),
            vec![
                crate::actors::ActorRef { address: a1, serial: 101 },
                crate::actors::ActorRef { address: a2, serial: 202 },
            ]
        );
    }

    #[test]
    fn site_pick_promotes_winning_node_to_slot_zero_and_boosts_score() {
        const COMPONENT: u64 = 0x80a0_0000;
        const NODES: u64 = COMPONENT + 0x4000;
        static COUNTS: PickSiteCounts = PickSiteCounts::new();
        fake::map(COMPONENT, 0x8000);
        let a0 = COMPONENT + 0x1000;
        let a1 = COMPONENT + 0x2000;
        let n0 = NODES + 0x100;
        let n1 = NODES + 0x108;
        let r0 = NODES + 0x1000;
        let r1 = NODES + 0x1010;
        let _ = crate::layout::actors::SERIAL.write(a0, 10);
        let _ = crate::layout::actors::SERIAL.write(a1, 11);
        fake::write_u64(NODES, n0);
        fake::write_u64(NODES + 8, n1);
        fake::write_u64(n0 + layout::NODE_RECORD.offset(), r0);
        fake::write_u64(n1 + layout::NODE_RECORD.offset(), r1);
        fake::write_u64(r0 + layout::CANDIDATE_ACTOR.offset(), a0);
        fake::write_u64(r1 + layout::CANDIDATE_ACTOR.offset(), a1);
        fake::write_u64(COMPONENT + layout::ATTENTION_NODES.offset(), NODES);
        fake::write_u32(COMPONENT + layout::ATTENTION_CANDIDATES.offset(), 2);

        let t = PickTable {
            n: 1,
            pad: 0,
            e: {
                let mut arr = [PickEntry::default(); PREFER_MAX];
                arr[0] = PickEntry { actor: a1, serial: 11, pad: 0 };
                arr
            },
            counts: &COUNTS,
        };
        assert_eq!(site_pick(&t, COMPONENT, n0), n1);
        assert_eq!(mem::read_ptr(NODES, 0), Some(n1), "winning node promoted to slot 0");
        assert_eq!(mem::read_ptr(NODES, 8), Some(n0), "old slot 0 swapped cleanly to idx 1");

        let mut raw = guest::Ctx::zeroed();
        let mut g = guest::GuestCtx::new(&mut raw);
        g.set_vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG, 0.2);
        g.set_vreg_f32(layout::ATTENTION_SCORE_DIST_VREG, 0.3);
        g.set_vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG, 0.0);
        assert!(!apply_preferred_score_boost(&mut g, Some(0), false));
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 0.0);
        assert!(!apply_preferred_score_boost(&mut g, None, true));
        assert!(apply_preferred_score_boost(&mut g, Some(0), true));
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_ANGLE_VREG), 1.0);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_DIST_VREG), 1.0);
        assert_eq!(g.vreg_f32(layout::ATTENTION_SCORE_BONUS_VREG), 10_000.0);
    }
}
