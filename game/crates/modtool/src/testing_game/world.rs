//! The fake game's world: the game's own records in the stand-in host's guest memory, laid out as `game-core` reads them
//! (`game_core::layout`), so the API's services read the game through the same code they do in the game.
//!
//! What is there: GameDataMgr's flag containers (Bool, Int, Float, Enum, String64, UInt and the four arrays, hashed as
//! the game hashes a flag's name), which hold the map, Link's age, a map's load, Link's life, rupees and facing and
//! every flag a test sets; Link's actor (his class, his movement pointing back at him, his position), updated each
//! frame of play as his own update tells `game_core::player::seen`; the world's clock (the time of day); the event
//! manager (a cutscene). The host's clock moves on a frame at a time.
//!
//! Every address here is the fake game's own; nothing comes from the game.

use std::collections::HashMap;

use host_sys::call::CallResult;
use std::sync::atomic::{AtomicI64, Ordering};

use game_core::flags::{ArrayKind, FlagKind, hash};
use game_core::layout::{actors as la, flags as lf, player as lp, state as ls};
use game_core::locations::{Location, fake as locations};
use serde_json::{Value as J, json};

mod native_hud;

/// The first address the fake game maps (above the guest's null page).
const BASE: u64 = 0x10_0000_0000;
/// The address of the fake Enum setter: a function only, out of the world's
/// allocations. (One more allocation moves every later record, and the engine's actor list comes out by the actors'
/// addresses: a test that lists Link twice, as the statues example does, reaches one or the other by them.)
const SET_ENUM_FN: u64 = 0x32_0000_0100;
/// The fake text box class's address, its own memory: made by the world's allocations it would move every later record.
const TEXT_BOX_VTABLE: u64 = 0x32_0001_0000;
/// Flags of one kind a fake game holds.
pub const FLAGS: u32 = 1024;
/// A container's table's slots (twice the flags: a probe ends soon).
const SLOTS: u32 = 2 * FLAGS;
/// The places a fake game can have checked.
const BOOL64: u32 = 256;
/// A String64 flag's text: 63 bytes and its NUL.
const TEXT: u64 = 64;
/// The values an array flag of the fake game holds at most.
pub const ARRAY_VALUES: usize = 64;
/// Nanoseconds of one frame of the fake game (60 a second).
pub const FRAME_NS: i64 = 16_666_667;
/// A fake vtable's methods, at most (a method the services compare is one of its slots).
const VTABLE: u64 = 0x200;
/// An actor's file name's bytes, its NUL included.
const NAME: u64 = 64;

/// A name as the game keeps it: its bytes and a NUL, [`NAME`] at most.
fn name_bytes(name: &str) -> Vec<u8> {
    let mut b: Vec<u8> = name.bytes().take(NAME as usize - 1).collect();
    b.push(0);
    b
}

/// Floats as the game keeps them, little-endian.
fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// What the game is doing, as a test sets it (`setState`'s `mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The title screen: no map, no Link.
    Title,
    /// A map loads.
    Loading,
    /// Link plays.
    Play,
    /// The game is paused: Link is there, his update stopped.
    Paused,
    /// A cutscene plays.
    Movie,
}

impl Mode {
    /// The mode of a `GameState`'s name.
    pub fn by_name(s: &str) -> Option<Self> {
        Some(match s {
            "title" => Mode::Title,
            "loading" => Mode::Loading,
            "play" => Mode::Play,
            "paused" => Mode::Paused,
            "movie" => Mode::Movie,
            _ => return None,
        })
    }
}

/// A flag's value as a test sets it.
#[derive(Debug, Clone, PartialEq)]
pub enum FlagValue {
    /// A Bool flag.
    Bool(bool),
    /// An Int flag.
    Int(i32),
    /// A Float flag.
    Float(f32),
    /// A String64 flag (63 bytes at most are kept).
    Text(String),
    /// An enum's value.
    Enum(u32),
    /// An unsigned 32-bit number.
    UInt(u32),
}

/// A spawn request the game took: its record, the actor file asked for, and its place.
#[derive(Debug, Clone)]
struct SpawnAsk {
    request: u64,
    name: String,
    pos: [f32; 3],
    rot: [f32; 9],
}

/// Spawn requests a fake game keeps at once.
const REQUESTS: u64 = 64;

thread_local! {
    /// The spawner's create requests since the game's last update, and the actors its delete was asked for.
    static SPAWN_ASKS: std::cell::RefCell<Vec<SpawnAsk>> = const { std::cell::RefCell::new(Vec::new()) };
    static SPAWN_DELETES: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The actor files whose create requests the game refuses (`game.refuseSpawn`), and the next request's number.
    static SPAWN_REFUSE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static SPAWN_NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The game's Bool setter's calls (`flags.setBool`, which queues the value for the game's next update): each flag's
    /// hash and value, made at the end of the frame.
    static BOOL_SETS: std::cell::RefCell<Vec<(u32, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The game's Enum setter's calls (`flags.setEnum`), as the Bool setter's.
    static ENUM_SETS: std::cell::RefCell<Vec<(u32, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The game's Int adder's calls (`flags.addInt`, `(GameDataMgr, delta, hash)`: a counter's write, queued as the
    /// Bool setter's): each flag's hash and the difference added, made at the end of the frame in their order.
    static INT_ADDS: std::cell::RefCell<Vec<(u32, i32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Which of GameDataMgr's containers: a single value's or an array's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Flag(FlagKind),
    Array(ArrayKind),
}

impl Kind {
    fn layout(self) -> lf::Container {
        match self {
            Kind::Flag(k) => k.container(),
            Kind::Array(k) => k.container(),
        }
    }
}

/// One of GameDataMgr's containers, as the fake game made it.
#[derive(Debug, Clone)]
struct Container {
    kind: Kind,
    head: u64,
    entries: u64,
    table: u64,
    /// A String64's texts: [`TEXT`] bytes each, by entry.
    texts: u64,
    /// An array's values: [`ARRAY_VALUES`] words each, by entry.
    values: u64,
    count: u32,
    /// Each flag's entry, by its hash.
    index: HashMap<u32, u32>,
}

/// A save slot's copy of the game's flags (what the game's save file holds of them): their memory, and the fake
/// game's own records of them.
#[derive(Debug, Clone)]
struct Saved {
    mem: Vec<(u64, Vec<u8>)>,
    containers: Vec<Container>,
    bool64_used: u32,
}

/// The fake game's records.
#[derive(Debug)]
pub struct World {
    next: u64,
    containers: Vec<Container>,
    link: u64,
    clock_record: u64,
    events: u64,
    /// What the game is doing.
    pub mode: Mode,
    /// Link is in the game (play, paused, a cutscene).
    pub link_here: bool,
    /// Link's position, metres.
    pub position: [f32; 3],
    /// The frames stepped.
    pub frame: u64,
    /// The game's nanoseconds since its start: each frame's dt added, as the host's clock is (`game.time`).
    pub ns: i64,
    /// GameDataMgr's Bool64bitKey entries (the places checked, by their placement's id), and how many are used.
    bool64: u64,
    bool64_used: u32,
    /// The actors a test placed, by its key, in the order placed.
    actors: Vec<(String, Actor)>,
    /// The next actor's serial (the game's own number for an actor, never reused).
    serial: u32,
    /// The writes the game made to the actors (`game.actorWrites`): each its key and the fields written.
    pub actor_writes: Vec<serde_json::Value>,
    /// The damage rules' table last seen, and how many tables the game was given (`game.rulesPublished`).
    life_table: usize,
    pub rules_published: u32,
    /// Link's life component.
    link_life: u64,
    /// His most life as the frame began, which the game's copy into `PlayerStatus.MaxLife` takes (see
    /// `link_life_update`).
    hearts_seen: Option<i32>,
    /// Link's player object (his components +0x358).
    link_player: u64,
    /// Link's skeleton, and whether his last update was skipped.
    link_skeleton: u64,
    link_held: bool,
    /// Link's animation controller.
    link_controller: u64,
    /// Where his components name his action (his BSA component): none until a test makes him roll.
    link_bsa: u64,
    /// His roll under way: the way it goes, radians, `None` the player's own.
    link_roll: Option<Option<f32>>,
    /// The game would let him roll now (`game.allowRoll`).
    pub can_roll: bool,
    /// The actor links' ids handed out.
    link_ids: u32,
    /// The attention system (`player.attention`'s object): its lock-on link names what Link is locked on to.
    attention: u64,
    /// Navi's part (`player.attention`'s): her attention link names what she attends to.
    navi: u64,
    /// The hit record a fake block is handed in, made once and used again (the guard site reads it at once).
    guard_hit: u64,
    /// The actors' ids handed out (the engine's, in their handles).
    actor_ids: u32,
    /// The ModelBind component's class (`attach.modelBindVtable`).
    model_bind_class: u64,
    /// The class of the models' units: its material setter at +0x1c8 (`actors.setMaterialVisible`).
    unit_class: u64,
    /// The next unit's block in [`MATERIALS_BASE`]'s region (a page each, a page apart, as [`World::alloc`] leaves).
    unit_next: u64,
    /// What the spawner made (`game.spawned`): each its actor's key of the test's, its file, and why it ended
    /// (`None`: live).
    pub spawns: Vec<(String, String, Option<&'static str>)>,
    /// The texts a test showed, waiting for the game's update; opened, waiting for their set-text; and shown.
    texts_waiting: Vec<String>,
    texts_opened: Vec<(String, u64)>,
    pub texts: Vec<serde_json::Value>,
    /// The pause manager's entries and the HUD's layer.
    pause_entries: u64,
    hud_layer: u64,
    /// The stack Link's update calls the game on.
    link_sp: u64,
    /// The time played, as the play clock counts it.
    play_ns: i64,
    /// Scratch for the pouch's site calls (the name's pointer, a name).
    cell: u64,
    /// Each save slot's flags, as the game saved them.
    saves: HashMap<i32, Saved>,
    /// The slot the playthrough is in.
    pub slot: Option<i32>,
    /// The map played before the title screen.
    title_from: String,
    /// The pickups a test made, added at the game's next update: each its item, count and reason.
    pickups: Vec<(String, i32, game_core::items::Reason)>,
}

/// An actor a test placed, in the game's memory.
#[derive(Debug, Clone)]
pub struct Actor {
    /// The GameActor.
    pub address: u64,
    components: u64,
    /// Its life component's parameters (0: none).
    life: u64,
    max: u64,
    /// In the map: updated each frame of play.
    pub here: bool,
    /// Its model's skeleton (three bones: Root, Spine_2, Head), whose local transforms the pose site writes.
    skeleton: u64,
    /// Its last update was skipped: a mod held it (`actors.freeze`).
    held: bool,
    /// Its animation controller.
    controller: u64,
}

/// What a test gives of an actor (`setActor`'s spec): each field left out is kept (or its default, for a new one).
#[derive(Debug, Clone, Default)]
pub struct ActorSpec {
    /// Its life parameters' name ("Enemy_Octorok"): the life component's resource.
    pub type_name: Option<String>,
    /// Its actor file's name.
    pub file: Option<String>,
    /// Its life (`Some(None)`: none).
    pub life: Option<Option<i32>>,
    /// Its most life (`Some(None)`: none).
    pub max_life: Option<Option<i32>>,
    /// Its position, metres.
    pub position: Option<[f32; 3]>,
    /// Its rotation: yaw, pitch and roll, degrees.
    pub rotation: Option<[f64; 3]>,
    /// Its scale.
    pub scale: Option<[f32; 3]>,
    /// Shown (`Some(None)`: it has no model).
    pub visible: Option<Option<bool>>,
    /// It has a character controller (moved, turned and pushed by the game's methods); a new actor has one unless
    /// `Some(false)`.
    pub movable: Option<bool>,
    /// It has a main rigid body (an actor without a character controller is moved through it).
    pub body: Option<bool>,
    /// Its main rigid body's linear velocity, metres a second.
    pub velocity: Option<[f32; 3]>,
    /// What it is doing as a liftable (`"free"`, `"carried"`...: the schema's LiftState); a liftable from then on.
    pub lift: Option<game_core::actors::Lift>,
    /// The velocity it was last thrown with.
    pub thrown_velocity: Option<[f32; 3]>,
    /// The game's own number for it: another number puts another actor in its memory, as when the game makes one where
    /// one was deleted (its fields as they were; the list keeps its entry and handle, and reads the new serial at the
    /// next poll); 0 one whose number cannot be read.
    pub serial: Option<u32>,
}

/// Link's id among the engine's actors.
const LINK_ACTOR_ID: u32 = 1;

/// A bind the game made: the bone, the bind type and the offset's translation.
type Bind = (String, u32, [f32; 3]);

thread_local! {
    /// The model binds the game made (`attach.modelBindSet`), by the ModelBind component: the bone, the bind type and
    /// the offset's translation, as the request named them; and the components a clear emptied, in order.
    static BINDS: std::cell::RefCell<HashMap<u64, Bind>> = std::cell::RefCell::new(HashMap::new());
    static UNBOUND: std::cell::RefCell<Vec<(u64, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The animation controllers' time in each slot (the sum of its speeds over the updates that played it), by
    /// controller and slot; the variables the game was asked to set, by controller; and the pool of names' texts.
    static PHASE: std::cell::RefCell<HashMap<(u64, u32), f32>> = std::cell::RefCell::new(HashMap::new());
    static VARS: std::cell::RefCell<HashMap<u64, Vec<(String, serde_json::Value)>>> = std::cell::RefCell::new(HashMap::new());
    static ANIM_POOL: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
    /// The pouch's counts by item name (this thread's fake game).
    static POUCH: std::cell::RefCell<HashMap<String, i32>> = std::cell::RefCell::new(HashMap::new());
    /// The pickup window: its screen (0 none), the item a request asked for, and the windows shown (item, frame).
    static PICKUP: std::cell::RefCell<PickUp> = std::cell::RefCell::new(PickUp::default());
    /// Rupees added since the last frame, put into the wallet at the next (the pouch's add has no world at hand).
    static WALLET_ADDS: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    /// The items whose add is never reached (`game.setNoRoom`): the action finishes having added none.
    static NO_ROOM: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
    /// What the pouch's add reads the game's pouch contents from: the test's PouchActorInfo, as content.read reads it
    /// (`game.contentData`, the mods' content items with it), the session's reader ([`World::set_pouch_rows`]).
    static POUCH_ROWS: std::cell::RefCell<Option<std::sync::Arc<dyn api::services::host::ContentReader>>> =
        const { std::cell::RefCell::new(None) };
    /// The most Link holds of an item (`game.setMost`): an add past it is taken and adds what fits, and the pouch's
    /// most (items.pouchMax) answers it.
    static MOST: std::cell::RefCell<HashMap<String, i32>> = std::cell::RefCell::new(HashMap::new());
}

/// Whether the pouch's add takes the item, as the game's: none of an item whose add is never reached
/// (`game.setNoRoom`), nor of a name its PouchActorInfo has no row of, when the test gave the table
/// (`game.contentData`; without it every name is pouch content, as the fake game's pouch always took). Either way the
/// game's action finishes, its add never reached.
fn pouch_takes(name: &str) -> bool {
    if NO_ROOM.with_borrow(|r| r.contains(name)) {
        return false;
    }
    let reader = POUCH_ROWS.with_borrow(Clone::clone);
    reader.and_then(|r| r.has_row("PouchActorInfo", name)) != Some(false)
}

/// A rupee's worth, for the fake wallet (a test's choice of values: green 1, blue 5, red 20, any other 50).
fn rupee_worth(name: &str) -> i64 {
    match name {
        "Obj_Rupee_Green" => 1,
        "Obj_Rupee_Blue" => 5,
        "Obj_Rupee_Red" => 20,
        _ => 50,
    }
}

/// The fake pickup window, run as the game's: a request waits [`PICKUP_WAIT`] frames, is then shown (its timers set to
/// [`PICKUP_SHOWN`], then run down a frame at a time to [`PICKUP_END`]), and one the window takes while the timers are
/// above 0 is dropped. Left in a map change while it shows
/// an item or a request waits, it stops, its fields as they were, until the next request runs it again.
#[derive(Default)]
struct PickUp {
    screen: u64,
    asked: String,
    shown: Vec<(String, u64)>,
    stopped: bool,
}

/// A map change, for the fake pickup window: one that shows an item or has a request waiting stops.
fn pick_up_window_map_change() {
    use game_core::layout::items as li;
    let screen = PICKUP.with_borrow(|p| p.screen);
    if screen == 0 {
        return;
    }
    let f32_at = |f: game_core::mem::Field<f32>| {
        f32::from_le_bytes(host_sys::fake::read(screen + f.offset(), 4).try_into().unwrap_or_default())
    };
    let busy =
        host_sys::fake::read(screen + li::PICKUP_PENDING.offset(), 1)[0] != 0 || f32_at(li::PICKUP_SHOWING[0]) > 0.0;
    PICKUP.with_borrow_mut(|p| p.stopped |= busy);
}

/// Frames the fake window waits before it shows a request. A test's own value, as are the two below: only their order
/// matters (a request's wait longer than what is left of the timers, the timers running past 0 to an end below it).
pub(crate) const PICKUP_WAIT: f32 = 12.0;
/// The fake window's show timers when it shows an item.
pub(crate) const PICKUP_SHOWN: f32 = 10.0;
/// Where the fake window's show timers stop running down.
const PICKUP_END: f32 = -40.0;

/// One frame of the fake pickup window, over its screen's fields (`game_core::layout::items`' `PICKUP_*`).
fn pick_up_window_frame(frame: u64) {
    use game_core::layout::items as li;
    let (screen, stopped) = PICKUP.with_borrow(|p| (p.screen, p.stopped));
    if screen == 0 || stopped {
        return;
    }
    let f32_at = |f: game_core::mem::Field<f32>| {
        f32::from_le_bytes(host_sys::fake::read(screen + f.offset(), 4).try_into().unwrap_or_default())
    };
    let set = |f: game_core::mem::Field<f32>, v: f32| host_sys::fake::write(screen + f.offset(), &v.to_le_bytes());
    let showing = f32_at(li::PICKUP_SHOWING[0]);
    if showing > PICKUP_END {
        for f in li::PICKUP_SHOWING {
            set(f, (showing - 1.0).max(PICKUP_END));
        }
    }
    if host_sys::fake::read(screen + li::PICKUP_PENDING.offset(), 1)[0] == 0 {
        return;
    }
    let delay = f32_at(li::PICKUP_DELAY);
    if delay > 0.0 {
        set(li::PICKUP_DELAY, delay - 1.0);
        return;
    }
    host_sys::fake::write(screen + li::PICKUP_PENDING.offset(), &[0]);
    // (taken while it shows one: dropped, as the game's window does)
    if showing > 0.0 {
        return;
    }
    for f in li::PICKUP_SHOWING {
        set(f, PICKUP_SHOWN);
    }
    PICKUP.with_borrow_mut(|p| {
        let item = core::mem::take(&mut p.asked);
        p.shown.push((item, frame));
    });
}

/// The pickup windows the fake game showed: the item and the frame, oldest first.
pub(crate) fn pick_up_windows() -> Vec<(String, u64)> {
    PICKUP.with_borrow(|p| p.shown.clone())
}

pub(super) fn held(name: &str) -> i32 {
    POUCH.with_borrow(|p| p.get(name).copied().unwrap_or(0))
}

fn read_u64(at: u64) -> u64 {
    let b = host_sys::fake::read(at, 8);
    u64::from_le_bytes(b.try_into().unwrap_or_default())
}

/// A spawn's actor file name, from its text.
fn spawn_text(at: u64) -> String {
    text_upto(at, 64)
}

/// A NUL-ended text in the fake game's memory, read at most `max` bytes.
fn text_upto(at: u64, max: usize) -> String {
    let b = host_sys::fake::read(at, max);
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).into_owned()
}

/// A NUL-ended text in the fake game's memory.
fn mem_text(at: u64) -> String {
    text_upto(at, game_core::layout::items::POUCH_NAME_MAX)
}

/// The two gift sites inside the fake action, before the pouch's add. Use the rest of the cell's page for
/// the action's node, its count and the frame's own name buffer.
#[cfg(test)]
fn gift_action(cell: u64, text: u64, delta: i32) -> (u64, i32) {
    use game_core::{layout::rewards as layout, rewards};
    use game_sites::rules::{TableId, with_published};
    use host_sys::fake;

    let Some(id) = TableId::by_name("rewards.gift") else { return (text, delta) };
    with_published::<rewards::GiftTable, _>(id, |table| {
        let Some(table) = table else { return (text, delta) };
        let (node, count, frame) = (cell + 0x100, cell + 0x200, cell + 0x400);
        let buffer = frame - layout::ITEM_CAP as u64;
        fake::write_u64(node + layout::NODE_COUNT.offset(), count | 1);
        fake::write_u32(count, delta as u32);
        fake::write_u64(frame - layout::GIFT_NAME_BELOW, buffer);
        fake::write_u32(frame - layout::GIFT_CAP_BELOW, layout::ITEM_CAP as u32);
        fake::write(buffer, &fake::read(text, layout::ITEM_CAP));
        rewards::gift(table, frame, node);
        let n = rewards::gift_count_with(&mut game_core::call::OwnThread, frame, delta as u32);
        (buffer, n as i32)
    })
}

/// The pouch's add (`delta` > 0, its sites hit: x1 the cell holding the name's pointer, w3 the count, w4 the game's
/// reason) or remove (down to none). An add past the most Link holds of the item (`game.setMost`) adds what fits, and
/// is reported added all the same, as the game's add of ammunition past its bag.
fn pouch_add(cell: u64, text: u64, name: &str, delta: i32, reason: game_core::items::Reason) {
    let n = held(name);
    // (a rupee goes to the wallet, as the game's: its pouch count stays 0, while the add is reported)
    if name.starts_with("Obj_Rupee_") {
        WALLET_ADDS.set(WALLET_ADDS.get() + i64::from(delta.max(0)) * rupee_worth(name));
    } else {
        let mut to = (n + delta).clamp(0, game_core::layout::items::COUNT_MAX);
        if delta > 0
            && let Some(most) = MOST.with_borrow(|m| m.get(name).copied())
        {
            to = to.min(most.max(n));
        }
        POUCH.with_borrow_mut(|p| p.insert(name.to_owned(), to));
    }
    if delta <= 0 {
        return;
    }
    host_sys::fake::write_u64(cell, text);
    let mut c = host_sys::Ctx::zeroed();
    c.x[1] = cell;
    c.x[3] = u64::from(delta as u32);
    c.x[4] = u64::from(reason.game_value().unwrap_or(0));
    if let Some(s) = game_sites::SiteId::by_name("items.pouchAdd") {
        game_sites::chain::fake_hit(s, &mut c);
    }
    let mut c = host_sys::Ctx::zeroed();
    c.x[0] = 1;
    if let Some(s) = game_sites::SiteId::by_name("items.pouchAdded") {
        game_sites::chain::fake_hit(s, &mut c);
    }
}

/// Each new world's clock starts here, a day later than the one before in this process: game-core keeps Link's last update
/// in a global, which must never read as recent in a new world.
static CLOCK: AtomicI64 = AtomicI64::new(1_000_000_000_000);

/// The materials of every made-up actor's model, in its order (`actors.materials`).
pub const MATERIALS: [&str; 3] = ["Mt_Body", "Mt_Hair", "Mt_Face"];

impl World {
    /// A new world on this thread's stand-in host (emptied first): the title screen, the game's flags made.
    pub fn new() -> Self {
        host_sys::fake::reset();
        locations::reset();
        BOOL_SETS.with_borrow_mut(Vec::clear);
        ENUM_SETS.with_borrow_mut(Vec::clear);
        INT_ADDS.with_borrow_mut(Vec::clear);
        SPAWN_ASKS.with_borrow_mut(Vec::clear);
        SPAWN_DELETES.with_borrow_mut(Vec::clear);
        SPAWN_REFUSE.with_borrow_mut(Vec::clear);
        SPAWN_NEXT.set(0);
        game_core::spawn::fake_reset();
        game_core::songbook::fake_reset();
        game_core::grapple::fake_reset();
        // (game-core keeps Link's tokens and pieces of heart in globals: none counted yet in a new world)
        game_core::player::progress(None, None);
        game_core::texts::fake_reset();
        // (the replacement names are kept in the memory just emptied)
        game_core::particles::fake_reset(&game_sites::MainThread::for_tests());
        // (and Link's lock-on block, his thread's: none held or made in a new world)
        game_core::player::fake_reset_lock_on_block();
        game_core::player::fake_reset_attention_direction();
        // (nor a roll asked of him)
        game_core::roll::fake_reset();
        let start = CLOCK.fetch_add(86_400_000_000_000, Ordering::Relaxed);
        host_sys::fake::set_now(start);
        // (each read of the clock moves it on a microsecond: a script that never returns reaches its deadline, as the
        // CPU time it spends would take it there in the game)
        host_sys::fake::set_tick(1_000);
        // (the game's start, as longshot/time's gameStarted() gives it: a fixed one, as the fake game has always had)
        api::services::time::set_game_started(1_700_000_000);
        let mut w = World {
            next: BASE,
            containers: Vec::new(),
            link: 0,
            clock_record: 0,
            events: 0,
            mode: Mode::Title,
            link_here: false,
            position: [0.0; 3],
            frame: 0,
            ns: 0,
            actors: Vec::new(),
            serial: 1,
            actor_writes: Vec::new(),
            bool64: 0,
            bool64_used: 0,
            cell: 0,
            link_life: 0,
            link_player: 0,
            link_skeleton: 0,
            link_controller: 0,
            link_bsa: 0,
            link_roll: None,
            can_roll: true,
            link_held: false,
            link_ids: 0,
            attention: 0,
            navi: 0,
            guard_hit: 0,
            actor_ids: 1000,
            model_bind_class: 0,
            unit_class: 0,
            unit_next: 0,
            link_sp: 0,
            pause_entries: 0,
            texts_waiting: Vec::new(),
            texts_opened: Vec::new(),
            texts: Vec::new(),
            hud_layer: 0,
            spawns: Vec::new(),
            play_ns: 0,
            life_table: 0,
            hearts_seen: None,
            rules_published: 0,
            pickups: Vec::new(),
            saves: HashMap::new(),
            slot: None,
            title_from: String::new(),
        };
        // (every hook site of the game's build placed, so a feature is here when the fake game has what it reads)
        host_sys::fake::set_build("fake", game_core::layout::queries::BUILD);
        // (and the fields the core's table gives that build: what a feature reads of the game's structs by its rows)
        locations::set_fields(game_core::layout::queries::BUILD);
        game_core::action_prompt::lack_for_tests(false);
        game_core::hud::lock_on::lack_for_tests(false);
        game_core::hud::lock_on::hide(false);
        // (what picks the screen effects' programs: gfx.setPost)
        w.function(Location::postfx_programs);
        game_core::postfx::set(game_core::postfx::Factors::OWN);
        w.make_flags();
        w.make_link();
        w.make_attention();
        w.make_navi();
        w.make_clock();
        w.make_events();
        w.make_items();
        // (the text box's class a mod's title entry needs, game_core::title_menu::entry: here, as in the game; the
        // title screen's is the build's own, layout::TITLE_SCREEN_VTABLE)
        host_sys::fake::map(TEXT_BOX_VTABLE, 0x1000);
        locations::set(Location::ui_textBoxVtable, TEXT_BOX_VTABLE);
        super::net::Net::start();
        w.set_mode(Mode::Title);
        w
    }

    /// `len` bytes of zeroed guest memory at an address of the fake game's own (page aligned, a page apart).
    fn alloc(&mut self, len: u64) -> u64 {
        let at = self.next;
        let len = len.max(8).next_multiple_of(0x1000);
        host_sys::fake::map(at, usize::try_from(len).unwrap_or(usize::MAX));
        self.next = at + len + 0x1000;
        at
    }

    /// A pointer-sized global of the game's, named by `loc`, holding `value`.
    fn global(&mut self, loc: Location, value: u64) {
        let at = self.alloc(8);
        host_sys::fake::write_u64(at, value);
        locations::set(loc, at);
    }

    /// A fake function's address for `loc` (a method a service compares, never called).
    fn method(&mut self, loc: Location) -> u64 {
        let at = self.alloc(8);
        locations::set(loc, at);
        at
    }

    fn make_flags(&mut self) {
        let mgr = self.alloc(lf::BOOL64_AT + 16);
        // (the global holds a holder, the holder the manager: game_core::flags::GameData::current)
        let holder = self.alloc(8);
        host_sys::fake::write_u64(holder, mgr);
        self.global(Location::flags_manager, holder);
        self.make_bool64(mgr);
        let kinds = FlagKind::ALL.map(Kind::Flag).into_iter().chain(ArrayKind::ALL.map(Kind::Array));
        for kind in kinds {
            let c = kind.layout();
            let entries = self.alloc(u64::from(FLAGS) * c.stride);
            let table = self.alloc(u64::from(SLOTS) * lf::SLOT_SIZE);
            let texts = if kind == Kind::Flag(FlagKind::Text) { self.alloc(u64::from(FLAGS) * TEXT) } else { 0 };
            let values =
                if let Kind::Array(_) = kind { self.alloc(u64::from(FLAGS) * ARRAY_VALUES as u64 * 4) } else { 0 };
            let head = mgr + c.at;
            host_sys::fake::write_u64(head + lf::HEADER_ENTRIES.offset(), entries);
            host_sys::fake::write_u64(head + lf::HEADER_TABLE.offset(), table);
            host_sys::fake::write_u32(head + lf::HEADER_SIZE.offset(), SLOTS);
            host_sys::fake::write_u32(head + lf::HEADER_COUNT.offset(), 0);
            let index = HashMap::new();
            self.containers.push(Container { kind, head, entries, table, texts, values, count: 0, index });
        }
    }

    /// A function of the game's for `loc` that does nothing: what tells a feature the game has it.
    fn function(&mut self, loc: Location) {
        let at = self.alloc(8);
        host_sys::fake::add_function(at, |_| host_sys::call::CallResult::default());
        locations::set(loc, at);
    }

    /// The Bool64bitKey container: a fixed number of entries (a size that changes reads as a save loaded), unused
    /// ones with no id.
    fn make_bool64(&mut self, mgr: u64) {
        let entries = self.alloc(u64::from(BOOL64) * lf::BOOL64_STRIDE);
        host_sys::fake::write_u32(mgr + lf::BOOL64_AT, BOOL64);
        host_sys::fake::write_u64(mgr + lf::BOOL64_AT + 8, entries);
        self.bool64 = entries;
    }

    /// A place checked (a chest opened, a heart taken): its placement's Bool64bitKey flag set, as the game sets it;
    /// `resets` a flag the game clears by itself. `false` when the container is full.
    pub fn check_place(&mut self, id: u64, resets: bool) -> bool {
        let stride = lf::BOOL64_STRIDE;
        let mut at = None;
        for i in 0..self.bool64_used {
            let e = self.bool64 + u64::from(i) * stride;
            let b = host_sys::fake::read(e + lf::BOOL64_ID, 8);
            if u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) == id {
                at = Some(e);
            }
        }
        let e = match at {
            Some(e) => e,
            None if self.bool64_used < BOOL64 => {
                let e = self.bool64 + u64::from(self.bool64_used) * stride;
                self.bool64_used += 1;
                host_sys::fake::write_u64(e + lf::BOOL64_ID, id);
                e
            }
            None => return false,
        };
        host_sys::fake::write(e + game_core::layout::items::BOOL64_RESETS as u64, &[u8::from(resets)]);
        host_sys::fake::write(e + lf::BOOL64_VALUE, &[1]);
        true
    }

    fn make_link(&mut self) {
        // (the animations' memory: a region of its own, mapped with the world's first record)
        host_sys::fake::map(ANIM_BASE, 0x40_0000);
        ANIM_MEM.set(ANIM_BASE);
        // (his class's vtable, his components, his movement pointing back at him: game_core::player::is_link; GameActor's
        // update, which the actors' list is made from, and the life apply, by which an actor's life is read)
        let vtable = self.alloc(VTABLE);
        locations::set(Location::actors_vtable, vtable);
        self.function(Location::actors_update);
        self.function(Location::rules_lifeApply);
        // (a character controller's methods: what moves, turns and pushes an actor, compared at its vtable's slots)
        self.function(Location::actors_cctChangePosition);
        self.function(Location::actors_cctChangeRotation);
        self.function(Location::actors_cctSetVelocity);
        self.function(Location::actors_bodySetVelocity);
        // (the play by name: an actor's sound event, a write the fake game records as made)
        self.function(Location::actors_soundPlay);
        // (the placements' drop reader, after which the rewards' sites write a reward's item)
        self.function(Location::rewards_dropRead);
        // (the behaviour trees' queries the mods may answer: their sites read the answers' tables)
        for q in game_core::queries::Query::ALL {
            self.function(q.location());
        }
        // (the game's Bool setter: the value queued for its next update, made at the frame's end)
        let set_bool = self.alloc(8);
        host_sys::fake::add_function(set_bool, |a| {
            if let Ok(hash) = u32::try_from(a[2]) {
                BOOL_SETS.with_borrow_mut(|q| q.push((hash, a[1] & 1 != 0)));
            }
            host_sys::call::CallResult::default()
        });
        locations::set(Location::flags_setBool, set_bool);
        // (the game's Enum setter, `(GameDataMgr, value, hash)`: queued as the Bool setter's)
        host_sys::fake::add_function(SET_ENUM_FN, |a| {
            if let (Ok(hash), Ok(value)) = (u32::try_from(a[2]), u32::try_from(a[1] & 0xffff_ffff)) {
                ENUM_SETS.with_borrow_mut(|q| q.push((hash, value)));
            }
            host_sys::call::CallResult::default()
        });
        locations::set(Location::flags_setEnum, SET_ENUM_FN);
        // (the game's Int adder, `(GameDataMgr, delta, hash)`, through which every counter is written: queued as the
        //  Bool setter's, the delta's low 32 bits as the game takes them)
        let add_int = self.alloc(8);
        host_sys::fake::add_function(add_int, |a| {
            if let Ok(hash) = u32::try_from(a[2]) {
                #[allow(clippy::cast_possible_truncation, reason = "the adder takes the delta's low 32 bits")]
                INT_ADDS.with_borrow_mut(|q| q.push((hash, a[1] as u32 as i32)));
            }
            host_sys::call::CallResult::default()
        });
        locations::set(Location::flags_addInt, add_int);
        let link = self.alloc(0x1000);
        let components = self.alloc(0x400);
        let movement = self.alloc(0x100);
        host_sys::fake::write_u64(link + lp::COMPONENTS.offset(), components);
        host_sys::fake::write_u64(components + lp::COMPONENTS_MOVEMENT.offset(), movement);
        host_sys::fake::write_u64(movement + lp::MOVEMENT_ACTOR.offset(), link);
        self.link = link;
        // (a live GameActor as the engine's handles name him, as any actor: his id, his state, his handle object)
        {
            use game_core::layout::attach as lt;
            let handle = self.alloc(0x100);
            host_sys::fake::write_u32(link + lt::ACTOR_ID.offset(), LINK_ACTOR_ID);
            host_sys::fake::write_u32(link + lt::ACTOR_STATE.offset(), 4);
            host_sys::fake::write_u64(link + lt::ACTOR_HANDLE.offset(), handle);
            host_sys::fake::write_u64(handle + lt::HANDLE_ACTOR.offset(), link);
            host_sys::fake::write_u32(handle + lt::HANDLE_ID.offset(), LINK_ACTOR_ID);
        }
        // (his life component: the life components' class, its resource named "Player", its life and maximum
        // parameters, which the game keeps in step with his save's flags)
        let lc = self.alloc(la::LIFE_MAX.offset() + 8);
        let resource = self.alloc(la::RESOURCE_NAME + la::RESOURCE_NAME_SIZE as u64);
        let class = self.method(Location::rules_lifeVtable);
        host_sys::fake::write_u64(lc, class);
        host_sys::fake::write(resource + la::RESOURCE_NAME, b"Player\0");
        host_sys::fake::write_u64(lc + la::LIFE_RESOURCE.offset(), resource);
        let (life, max) = (self.alloc(0x10), self.alloc(0x10));
        host_sys::fake::write_u64(lc + la::LIFE_CURRENT.offset(), life);
        host_sys::fake::write_u64(lc + la::LIFE_MAX.offset(), max);
        host_sys::fake::write_u64(lc + game_core::layout::rules::LIFE_ACTOR.offset(), link);
        // (his internal damage calculator's actor, him: where his air peak is told his; the peak his y, as he stands)
        host_sys::fake::write_u64(lc + lp::AIR_PEAK_ACTOR.offset(), link);
        self.link_life = lc;
        // (his player object, its actor him: where the game keeps the point his fall is measured from)
        let player = self.alloc(lp::FALL_START_Y2.offset() + 8);
        host_sys::fake::write_u64(player + lp::PLAYER_ACTOR.offset(), link);
        host_sys::fake::write_u64(components + lp::COMPONENTS_PLAYER.offset(), player);
        self.link_player = player;
        // (his body's layers in the first slots of his animation controller; his action, none yet; the way he faces)
        for (layer, slot) in lp::BODY_LAYERS.iter().zip(0..) {
            host_sys::fake::write_u32(player + layer.offset(), slot);
        }
        // (his roll's action in a region of its own, as the UI's: no other fake address moves)
        host_sys::fake::map(ACTION_BASE, 0x1000);
        let action = ACTION_BASE + 0x800;
        host_sys::fake::write_u64(ACTION_BASE + la::BSA_SLOT.offset(), action);
        host_sys::fake::write_u32(action + la::BSA_VERB.offset(), la::BSA_VERB_ROLLING);
        self.link_bsa = components + la::BSA.offset();
        host_sys::fake::write(link + game_core::layout::debug::ACTOR_FACING_Z.offset(), &1.0f32.to_le_bytes());
        self.link_skeleton = self.make_skeleton(components);
        let components = read_u64(link + lp::COMPONENTS.offset());
        host_sys::fake::write_u64(components + la::LIFE_COMPONENT.offset(), lc);
        self.link_controller = self.make_controller(components);
    }

    /// A hit as the game deals it where it writes a life (the site rules.lifeHit, played): the hit the game would
    /// make, through the rules the game was given (the table "rules.life", when one is published), the life written at
    /// most the maximum and at least 0. `component` is the life component. The life written.
    fn hit_life(component: u64, old: i32, max: Option<i32>, hit: i32) -> i32 {
        use game_core::layout::rules as lr;
        // (a blow or a shot: the external damage's part of the hit, the internal one none)
        host_sys::fake::write_u32(component + lr::EXTERNAL_HIT.offset(), u32::try_from(hit.max(0)).unwrap_or(0));
        host_sys::fake::write_u32(component + lr::INTERNAL_HIT.offset(), 0);
        let next = (old - hit).max(0);
        let at = read_u64(component + lr::LIFE_CURRENT.offset()) + lr::PARAM_VALUE_AT;
        let to_u = |n: i32| u32::try_from(n.max(0)).unwrap_or(0);
        let ruled = game_sites::rules::TableId::by_name("rules.life").and_then(|id| {
            game_sites::rules::with_published::<game_core::rules::LifeTable, _>(id, |t| {
                t.map(|t| game_core::rules::life(t, component, at, to_u(old), to_u(next), to_u(hit)))
            })
        });
        let life = ruled.map_or(next, |l| i32::try_from(l).unwrap_or(i32::MAX));
        max.map_or(life, |m| life.min(m)).max(0)
    }

    /// Who dealt the next hit, as the game's life component records it: its last attacker link names `source` (the
    /// key of what hit, `None` nothing), and that actor's creator link names `owner` (who threw it; `None`: none, a
    /// blow by the source itself). Each an actor link to the actor's handle, as the game's links are.
    pub fn hit_by(&mut self, component: u64, source: Option<&str>, owner: Option<&str>) {
        use game_core::layout::rules as lr;
        let src = source.and_then(|k| self.actor(k)).map(|a| a.address);
        let own = owner.and_then(|k| self.actor(k)).map(|a| a.address);
        self.link_to(component + lr::LIFE_ATTACKER_AT, src);
        if let Some(s) = src {
            self.link_to(s + lr::ACTOR_CREATOR_AT, own.filter(|o| *o != s));
        }
    }

    /// A blocked hit handed to the life component of the actor that blocked, as the game's guard function takes it: a hit
    /// with its guard type and flags and its link to what dealt it (`source`, the key of what hit, `None` none: an
    /// empty link), that actor's creator link naming `owner` (who threw or wielded it; `None` none: the source owns
    /// itself), through the core's site (`actors.guard`). The links name the actors' own handles and ids, and the hit
    /// record is one kept for these calls (the site reads it before this returns).
    pub fn guard(
        &mut self,
        component: u64,
        guard_type: u32,
        nayrus_love: bool,
        source: Option<&str>,
        owner: Option<&str>,
    ) {
        use game_core::layout::guard as gl;
        use game_core::layout::rules as lr;
        if self.guard_hit == 0 {
            self.guard_hit = self.alloc(0x100);
        }
        let hit = self.guard_hit;
        host_sys::fake::write_u32(hit + gl::HIT_GUARD_TYPE.offset(), guard_type);
        host_sys::fake::write_u32(hit + gl::HIT_GUARDED.offset(), 2);
        host_sys::fake::write(hit + gl::HIT_GUARD_FLAGS.offset(), &[if nayrus_love { gl::NAYRUS_LOVE } else { 0 }]);
        let src = source.and_then(|k| self.actor_address(k));
        let own = owner.and_then(|k| self.actor_address(k));
        Self::link_to_own(hit + gl::HIT_SOURCE_AT, src);
        if let Some(s) = src {
            Self::link_to_own(s + lr::ACTOR_CREATOR_AT, own.filter(|o| *o != s));
        }
        game_core::guard::site(component + gl::RECORD_IN_LIFE, hit);
    }

    /// The attention system, held by the variable `player.attention` names: locked on to nothing. And Link's attention
    /// component (his components' `COMPONENTS_ATTENTION`, of the class `player.attentionClass` names, him its actor)
    /// with the game's clear of its candidates (`player.attentionClear`), in a region of their own so that no other
    /// fake address moves: what `player.blockLockOn` holds invalid ([`World::lock_on_frame`]).
    fn make_attention(&mut self) {
        let system = self.alloc(lp::ATTENTION_LOCK_ON + 0x20);
        Self::link_to_own(system + lp::ATTENTION_LOCK_ON, None);
        self.attention = system;
        self.global(Location::player_attention, system);
        host_sys::fake::map(LOCK_ON_BASE, 0x4000);
        let (class, clear, component) = (LOCK_ON_BASE, LOCK_ON_BASE + 0x10, LOCK_ON_BASE + 0x1000);
        locations::set(Location::player_attentionClass, class);
        host_sys::fake::add_function(clear, |a| {
            host_sys::fake::write_u32(a[0] + lp::ATTENTION_CANDIDATES.offset(), 0);
            host_sys::call::CallResult::default()
        });
        locations::set(Location::player_attentionClear, clear);
        // (the attention system's update, named so that the build has player.lockOnPick: `World::lock_on` is its pick)
        let update = LOCK_ON_BASE + 0x20;
        host_sys::fake::add_function(update, |_| host_sys::call::CallResult::default());
        locations::set(Location::player_attentionUpdate, update);
        host_sys::fake::write_u64(component, class);
        host_sys::fake::write_u64(component + lp::ATTENTION_ACTOR.offset(), self.link);
        let components = read_u64(self.link + lp::COMPONENTS.offset());
        host_sys::fake::write_u64(components + lp::COMPONENTS_ATTENTION.offset(), component);
    }

    /// Whether Link's lock-on is invalid now, as the game reads it (`game.lockOnBlocked`): his attention component's
    /// timer above the game's threshold, which `player.blockLockOn` holds there.
    pub fn lock_on_blocked(&self) -> bool {
        let component = read_u64(read_u64(self.link + lp::COMPONENTS.offset()) + lp::COMPONENTS_ATTENTION.offset());
        lp::ATTENTION_INVALID.read(component).is_some_and(|t| t > LOCK_ON_INVALID_ABOVE)
    }

    /// The game's attention system at a frame's start, `dt` seconds after the last: while Link's lock-on is invalid,
    /// his component is no active receiver, so a lock-on that stood ends (the target button locks on to nothing) and
    /// Navi attends to nothing (a run's: `player.attention()` read null throughout a block); and the timer counted down
    /// by the frame, as the game counts it, so a block not set again in his next updates runs out.
    fn lock_on_frame(&mut self, dt: f64) {
        if self.lock_on_blocked() {
            Self::link_to_own(self.attention + lp::ATTENTION_LOCK_ON, None);
            Self::link_to_own(self.navi + lp::NAVI_ATTENTION, None);
            host_sys::fake::write_u32(self.navi + lp::NAVI_KIND.offset(), 0);
        }
        let component = read_u64(read_u64(self.link + lp::COMPONENTS.offset()) + lp::COMPONENTS_ATTENTION.offset());
        if let Some(t) = lp::ATTENTION_INVALID.read(component).filter(|&t| t > 0.0) {
            let _ = lp::ATTENTION_INVALID.write(component, (f64::from(t) - dt).max(0.0) as f32);
        }
    }

    /// Navi, found as the game finds her: the variable `player.naviOwner` names holds an object whose parts table
    /// holds her part, of the class `player.naviClass` names, at her index: attending to nothing.
    fn make_navi(&mut self) {
        let count = lp::NAVI_PART + 1;
        let array = self.alloc(8 * count);
        let class = self.method(Location::player_naviClass);
        let vtable = self.alloc(8);
        host_sys::fake::write_u64(vtable, class);
        let part = self.alloc(lp::NAVI_MODE.offset() + 0x10);
        host_sys::fake::write_u64(part, vtable);
        Self::link_to_own(part + lp::NAVI_ATTENTION, None);
        host_sys::fake::write_u32(part + lp::NAVI_MODE.offset(), lp::NAVI_MODE_ATTEND);
        host_sys::fake::write_u64(array + 8 * lp::NAVI_PART, part);
        let parts = self.alloc(lp::NAVI_PARTS.offset() + 8);
        host_sys::fake::write_u32(parts + lp::NAVI_PARTS_COUNT.offset(), count as u32);
        host_sys::fake::write_u64(parts + lp::NAVI_PARTS.offset(), array);
        let owner = self.alloc(lp::NAVI_OWNER_PARTS.offset() + 8);
        host_sys::fake::write_u64(owner + lp::NAVI_OWNER_PARTS.offset(), parts);
        self.navi = part;
        self.global(Location::player_naviOwner, owner);
    }

    /// What Navi attends to (`game.setAttention`): the actor of `key` ("Player" too) with the game's `kind`, or none.
    /// False when there is no actor of that key.
    pub fn set_attention(&mut self, key: Option<&str>, kind: u32) -> bool {
        let actor = match key {
            Some(k) => match self.actor_address(k) {
                Some(a) => Some(a),
                None => return false,
            },
            None => None,
        };
        Self::link_to_own(self.navi + lp::NAVI_ATTENTION, actor);
        host_sys::fake::write_u32(self.navi + lp::NAVI_KIND.offset(), if actor.is_some() { kind } else { 0 });
        true
    }

    /// What Link is locked on to (`game.setTarget`): the actor of `key` ("Player" too), or none. False when there is
    /// no actor of that key.
    pub fn set_target(&mut self, key: Option<&str>) -> bool {
        let actor = match key {
            Some(k) => match self.actor_address(k) {
                Some(a) => Some(a),
                None => return false,
            },
            None => None,
        };
        Self::link_to_own(self.attention + lp::ATTENTION_LOCK_ON, actor);
        true
    }

    /// The game locking Link on at a press of the target button, its candidates the actors of `keys` in its own order
    /// (`game.lockOn`): his attention component's list holds them, and the lock-on takes the first, through the site
    /// player.lockOnPick's rule as the game's update reaches it (the mods' preferred target, when one is a candidate).
    /// While a block stands, the list is empty and nothing is locked on to. While Link is absent or the game is paused,
    /// the attention system does not run: nothing is picked and the lock-on is left as it is. The key locked on to,
    /// `None` none; `Err` a key with no actor.
    pub fn lock_on(&mut self, keys: &[String]) -> Result<Option<String>, String> {
        use game_sites::rules::{TableId, with_published};
        let mut actors = Vec::new();
        for k in keys.iter().take(lp::CANDIDATES_MAX.unsigned_abs() as usize) {
            actors.push(self.actor_address(k).ok_or_else(|| format!("lockOn: no actor {k:?} (setActor first)"))?);
        }
        if !self.link_here || self.mode == Mode::Paused {
            return Ok(None);
        }
        let component = LOCK_ON_BASE + 0x1000;
        let (nodes, records) = (LOCK_ON_BASE + 0x2000, LOCK_ON_BASE + 0x3000);
        let blocked = self.lock_on_blocked();
        let n = if blocked { 0 } else { actors.len() };
        for (i, &a) in actors.iter().enumerate().take(n) {
            let (node, record) = (nodes + 0x200 + 8 * i as u64, records + 0x10 * i as u64);
            host_sys::fake::write_u64(nodes + 8 * i as u64, node);
            host_sys::fake::write_u64(node + lp::NODE_RECORD.offset(), record);
            host_sys::fake::write_u64(record + lp::CANDIDATE_ACTOR.offset(), a);
        }
        host_sys::fake::write_u64(component + lp::ATTENTION_NODES.offset(), nodes);
        host_sys::fake::write_u32(component + lp::ATTENTION_CANDIDATES.offset(), n as u32);
        let picked = if n == 0 {
            None
        } else {
            let first = read_u64(nodes);
            let node = TableId::by_name("player.lockOnPick")
                .and_then(|id| {
                    with_published::<game_core::player::PickTable, _>(id, |t| {
                        t.map(|t| game_core::player::site_pick(t, component, first))
                    })
                })
                .unwrap_or(first);
            let record = read_u64(node + lp::NODE_RECORD.offset());
            Some(read_u64(record + lp::CANDIDATE_ACTOR.offset()))
        };
        Self::link_to_own(self.attention + lp::ATTENTION_LOCK_ON, picked);
        Ok(picked.and_then(|p| keys.iter().find(|k| self.actor_address(k) == Some(p)).cloned()))
    }

    /// An actor's address in the fake game's memory, by its key ("Player" is Link, while he is here), `None` for no
    /// such actor.
    pub fn actor_address(&self, key: &str) -> Option<u64> {
        if key == "Player" {
            return self.link_here.then_some(self.link);
        }
        self.actor(key).map(|a| a.address)
    }

    /// An actor link at `at` naming the actor at `actor` (`None`: empty) by the actor's own handle and id, as the game's
    /// links do: no handle is made.
    fn link_to_own(at: u64, actor: Option<u64>) {
        use game_core::layout::attach as lt;
        use game_core::layout::rules as lr;
        let named = actor.and_then(|a| Some((lt::ACTOR_HANDLE.read(a)?, lt::ACTOR_ID.read(a)?)));
        let Some((handle, id)) = named else {
            host_sys::fake::write_u32(at + lr::LINK_ID.offset(), u32::MAX);
            return;
        };
        host_sys::fake::write_u64(at + lr::LINK_HANDLE.offset(), handle);
        host_sys::fake::write_u32(at + lr::LINK_ID.offset(), id);
    }

    /// What the next hit is dealt with, as the game's external damage records it: its kinds of damage, a bit each
    /// (game_core::rules::DAMAGE_TYPES; 0 none).
    pub fn hit_with(&mut self, component: u64, damage_types: u32) {
        use game_core::layout::rules as lr;
        host_sys::fake::write_u32(component + lr::EXTERNAL_DAMAGE_TYPES.offset(), damage_types);
    }

    /// A hit Link dealt with nothing named as its source: his blow, so the component's last attacker is Link, as the
    /// game records a blow of his (a source already named is kept).
    fn link_attacks(&mut self, component: u64, from_player: bool) {
        use game_core::layout::rules as lr;
        if from_player && game_core::rules::link_actor(component + lr::LIFE_ATTACKER_AT).is_none() {
            let link = self.link;
            self.link_to(component + lr::LIFE_ATTACKER_AT, Some(link));
        }
    }

    /// An actor link at `at` naming `actor` (`None`: empty): a handle of its own, id and actor, as the game's.
    fn link_to(&mut self, at: u64, actor: Option<u64>) {
        use game_core::layout::rules as lr;
        let Some(actor) = actor else {
            host_sys::fake::write_u32(at + lr::LINK_ID.offset(), u32::MAX);
            return;
        };
        self.link_ids += 1;
        let id = self.link_ids;
        let handle = self.alloc(lr::HANDLE_ID.offset() + 8);
        host_sys::fake::write_u64(handle + lr::HANDLE_ACTOR.offset(), actor);
        host_sys::fake::write_u32(handle + lr::HANDLE_ID.offset(), id);
        host_sys::fake::write_u64(at + lr::LINK_HANDLE.offset(), handle);
        host_sys::fake::write_u32(at + lr::LINK_ID.offset(), id);
    }

    /// Link's life component.
    pub fn link_life(&self) -> u64 {
        self.link_life
    }

    /// An actor's life component, `None` when it has none.
    pub fn life_component_of(&self, key: &str) -> Option<u64> {
        let a = self.actor(key)?.clone();
        Some(self.life_of(&a))
    }

    /// Link hit (`game.damage`): his life lowered as the game lowers it, through the rules. His life before and
    /// after, `None` when he has none.
    pub fn damage_link(&mut self, hit: i32, from_player: bool) -> Option<(i32, i32)> {
        let old = i32::try_from(self.number(Self::LIFE)?).ok()?;
        // (his hearts from his component, where they are: the flag is a frame late after a write of them)
        let held = self.link_life_param(Self::MAX_LIFE).and_then(Self::param).filter(|&m| m >= 1);
        let max = held.or_else(|| self.number(Self::MAX_LIFE).and_then(|m| i32::try_from(m).ok()));
        let lc = self.link_life;
        // (the component's parameters as his flags have them, his hearts as his component has them)
        host_sys::fake::write(read_u64(lc + la::LIFE_CURRENT.offset()) + 8, &old.to_le_bytes());
        host_sys::fake::write(read_u64(lc + la::LIFE_MAX.offset()) + 8, &max.unwrap_or(old).to_le_bytes());
        self.link_attacks(lc, from_player);
        let life = Self::hit_life(lc, old, max, hit);
        self.set_number(Self::LIFE, i64::from(life));
        Some((old, life))
    }

    /// An actor hit (`game.damage({ target })`), as [`World::damage_link`]. `None` when it has no life.
    pub fn damage_actor(&mut self, key: &str, hit: i32, from_player: bool) -> Option<(i32, i32)> {
        let old = self.actor_life(key)?;
        let a = self.actor(key)?.clone();
        let lc = self.life_of(&a);
        let mp = read_u64(lc + la::LIFE_MAX.offset());
        let max = (mp != 0).then(|| {
            let b = host_sys::fake::read(mp + 8, 4);
            i32::from_le_bytes([b[0], b[1], b[2], b[3]])
        });
        self.link_attacks(lc, from_player);
        let life = Self::hit_life(lc, old, max, hit);
        self.set_actor(key, &ActorSpec { life: Some(Some(life)), ..ActorSpec::default() });
        Some((old, life))
    }

    fn make_clock(&mut self) {
        // (the world's clock, as QueryWorldGetCurrentTime reads it: game_core::state::hours)
        let world = self.alloc(ls::WORLD_CLOCK.offset() + 8);
        let holder = self.alloc(8);
        host_sys::fake::write_u64(holder, world);
        self.global(Location::state_world, holder);
        let clock = self.alloc(ls::CLOCK_RECORD.offset() + 8);
        let vtable = self.alloc(VTABLE);
        let time = self.method(Location::state_worldClockTime);
        host_sys::fake::write_u64(world + ls::WORLD_CLOCK.offset(), clock);
        host_sys::fake::write_u64(clock + ls::CLOCK_VTABLE.offset(), vtable);
        host_sys::fake::write_u64(vtable + ls::CLOCK_TIME_METHOD.offset(), time);
        let record = self.alloc(0x100);
        host_sys::fake::write_u64(clock + ls::CLOCK_RECORD.offset(), record);
        self.clock_record = record;
    }

    fn make_events(&mut self) {
        let events = self.alloc(ls::EVENTMGR_EVENT.offset() + 8);
        let holder = self.alloc(8);
        host_sys::fake::write_u64(holder, events);
        self.global(Location::state_eventMgr, holder);
        self.events = events;
    }

    /// The pouch: its slots (non-null singletons, as `game_core::items::pouch_change` checks them), the pouch's count and the
    /// event action that adds or removes a content as fake functions over `POUCH`, and a guest stack for the calls.
    /// An add hits the items.pouchAdd and items.pouchAdded sites, as the game's add does. (The pouch is recorded at
    /// game-core's game-call boundary: its counts by name, not the game's pouch in memory.)
    fn make_items(&mut self) {
        POUCH.with_borrow_mut(HashMap::clear);
        NO_ROOM.with_borrow_mut(std::collections::HashSet::clear);
        MOST.with_borrow_mut(HashMap::clear);
        // (a test that ended before its rupees reached the wallet leaves none for the next world)
        WALLET_ADDS.set(0);
        let pouch = self.alloc(0x4000);
        let state = self.alloc(0x1000);
        for (loc, inner) in [(Location::items_pouch, pouch), (Location::items_pouchState, state)] {
            host_sys::fake::write_u64(inner, inner);
            self.global(loc, inner);
        }
        for loc in [Location::items_actorDb, Location::items_actorInfo] {
            let thing = self.alloc(8);
            self.global(loc, thing);
        }
        let manager = self.alloc(0x4000);
        self.global(Location::items_pouchManager, manager);
        self.make_native_hud(pouch, state, manager);
        let script = self.alloc(8);
        host_sys::fake::write(script, b"Script\0");
        locations::set(Location::items_reasonScript, script);
        self.function(Location::items_pouchAdd);
        let cell = self.alloc(0x1000);
        let count = self.alloc(8);
        host_sys::fake::add_function(count, |a| {
            let name = mem_text(read_u64(a[1]));
            host_sys::call::CallResult { x0: u64::from(held(&name) as u32), ..Default::default() }
        });
        locations::set(Location::items_pouchCount, count);
        // (the most of an item: `game.setMost`'s, else a count no add reaches. In the count's page: a page of its own
        // would move every later fake address)
        let most = count + 8;
        host_sys::fake::add_function(most, |a| {
            let name = mem_text(read_u64(a[1]));
            let most = MOST.with_borrow(|m| m.get(&name).copied()).unwrap_or(game_core::layout::items::COUNT_MAX);
            host_sys::call::CallResult { x0: u64::from(most as u32), ..Default::default() }
        });
        locations::set(Location::items_pouchMax, most);
        let change = self.alloc(8);
        host_sys::fake::add_function(change, move |a| {
            use game_core::layout::items as li;
            let event = a[0];
            let text = event + li::EVENT_NAME;
            let delta = read_u64(event + li::EVENT_DELTA.offset()) as u32 as i32;
            #[cfg(test)]
            let (text, delta) = gift_action(cell, text, delta);
            let name = mem_text(text);
            // (an add the pouch has no room for, or of no pouch content, finishes having added nothing, as the game's)
            if delta <= 0 || pouch_takes(&name) {
                pouch_add(cell, text, &name, delta, game_core::items::Reason::Script);
            }
            let s = event + li::EVENT_STATUS.offset();
            host_sys::fake::write_u32(s, (li::STATUS_DONE as u32) << li::EVENT_STATUS_SHIFT);
            host_sys::call::CallResult::default()
        });
        locations::set(Location::items_addOrRemove, change);
        // The UI's screen manager, the pickup window and the pause footer's guide methods.
        // (in a region of their own, as the animations' are: allocated with the world's, they moved every later fake
        // address, and the expressions and statues examples' animation and pose tests failed on main from #3615)
        PICKUP.with_borrow_mut(|p| *p = PickUp::default());
        host_sys::fake::map(UI_BASE, 0x2000);
        let (screen, manager, holder, global, look, window, guides, guide) = (
            UI_BASE,
            UI_BASE + 0x1000,
            UI_BASE + 0x1010,
            UI_BASE + 0x1020,
            UI_BASE + 0x1030,
            UI_BASE + 0x1040,
            UI_BASE + 0x1050,
            UI_BASE + 0x1060,
        );
        // The footer checks that both native guide calls exist. The fake screen never draws them.
        locations::set(Location::saves_pauseGuides, guides);
        locations::set(Location::saves_pauseGuide, guide);
        host_sys::fake::write_u64(holder, manager);
        host_sys::fake::write_u64(global, holder);
        locations::set(Location::saves_screenMgrRef, global);
        host_sys::fake::add_function(look, move |a| {
            use game_core::layout::items as li;
            let found = a[0] == manager && a[1] == li::PICKUP_SCREEN_KEY;
            host_sys::call::CallResult { x0: if found { screen } else { 0 }, ..Default::default() }
        });
        locations::set(Location::items_uiScreen, look);
        host_sys::fake::add_function(window, move |a| {
            use game_core::layout::items as li;
            let event = a[0];
            // (the name through the event's pointers, as the game's action reads it)
            let name = mem_text(read_u64(read_u64(event + 0x20)));
            PICKUP.with_borrow_mut(|p| {
                p.asked = name;
                p.stopped = false;
            });
            host_sys::fake::write(screen + li::PICKUP_PENDING.offset(), &[1]);
            host_sys::fake::write(screen + li::PICKUP_DELAY.offset(), &PICKUP_WAIT.to_le_bytes());
            let s = event + li::EVENT_STATUS.offset();
            host_sys::fake::write_u32(s, (li::STATUS_DONE as u32) << li::EVENT_STATUS_SHIFT);
            host_sys::call::CallResult::default()
        });
        locations::set(Location::items_pickUpWindow, window);
        PICKUP.with_borrow_mut(|p| p.screen = screen);
        self.cell = cell;
        let stack = self.alloc(0x10000);
        host_sys::fake::set_own_sp(Some(stack + 0x10000 - 0x100));
        // (Link's update calls the game on a stack of its own)
        let link_stack = self.alloc(0x10000);
        self.link_sp = link_stack + 0x10000 - 0x100;
        self.make_spawn();
        self.make_pause();
        self.make_attach();
        self.make_anim();
        // (the internal damage registrar: a hit written for an actor, Link's own defeat (`player.kill`) too, which the
        // fake game takes from the life at the actor's update; in a region of its own, as the animation controllers and
        // the pickup window are: the animation tests read the other fake addresses, and one more allocation among them
        // moves those)
        host_sys::fake::map(DAMAGE_BASE, 0x1000);
        host_sys::fake::add_function(DAMAGE_BASE, |_| host_sys::call::CallResult::default());
        locations::set(Location::actors_registerDamage, DAMAGE_BASE);
    }

    /// The models' units' material setter (`actors.setMaterialVisible`): a class whose slot +0x1c8 holds it, in
    /// [`MATERIALS_BASE`]'s region. The fake game's site sets the bit itself, as the setter does ([`MATERIALS`]).
    fn make_materials(&mut self) {
        use game_core::layout::materials as lm;
        if self.unit_class != 0 {
            return;
        }
        host_sys::fake::map(MATERIALS_BASE, 0x1000);
        let setter = MATERIALS_BASE;
        host_sys::fake::add_function(setter, |_| host_sys::call::CallResult::default());
        locations::set(Location::actors_materialSetVisible, setter);
        self.unit_class = MATERIALS_BASE + 0x100;
        host_sys::fake::write_u64(self.unit_class + lm::VTABLE_MATERIAL_SET.offset(), setter);
        self.unit_next = MATERIALS_BASE + 0x2000;
    }

    /// The model's one unit, with the materials of [`MATERIALS`], all shown (the model at `model`).
    fn make_unit(&mut self, model: u64) {
        use game_core::layout::materials as lm;
        self.make_materials();
        let block = self.unit_next;
        host_sys::fake::map(block, 0x1000);
        self.unit_next += 0x2000;
        let (entries, entry, unit, bits) = (block, block + 0x20, block + 0x40, block + 0x180);
        let (owner, holder, res, records, names) =
            (block + 0x1a0, block + 0x220, block + 0x2a0, block + 0x400, block + 0xc00);
        host_sys::fake::write_u32(model + lm::MODEL_UNIT_COUNT.offset(), 1);
        host_sys::fake::write_u64(model + lm::MODEL_UNITS.offset(), entries);
        host_sys::fake::write_u64(entries, entry);
        host_sys::fake::write_u64(entry + lm::ENTRY_UNIT.offset(), unit);
        host_sys::fake::write_u64(unit + lm::UNIT_VTABLE.offset(), self.unit_class);
        host_sys::fake::write_u64(unit + lm::UNIT_MATERIAL_BITS.offset(), bits);
        host_sys::fake::write_u32(bits, u32::MAX);
        host_sys::fake::write_u64(unit + lm::UNIT_OWNER.offset(), owner);
        host_sys::fake::write_u64(owner + lm::OWNER_RESOURCE.offset(), holder);
        host_sys::fake::write_u64(holder + lm::RESOURCE_MODEL.offset(), res);
        host_sys::fake::write(res, b"FMDL");
        host_sys::fake::write_u64(res + lm::FMDL_MATERIALS.offset(), records);
        host_sys::fake::write(res + lm::FMDL_MATERIAL_COUNT.offset(), &(MATERIALS.len() as u16).to_le_bytes());
        for (i, name) in MATERIALS.iter().enumerate() {
            let (record, text) = (records + lm::MATERIAL_SIZE * i as u64, names + 0x40 * i as u64);
            host_sys::fake::write(record, b"FMAT");
            host_sys::fake::write_u64(record + lm::MATERIAL_NAME.offset(), text);
            host_sys::fake::write(text, &(name.len() as u16).to_le_bytes());
            host_sys::fake::write(text + 2, name.as_bytes());
        }
    }

    /// The site `actors.material` at the actor's update: the materials published for it hidden or shown, each bit set
    /// as the game's setter sets it.
    fn materials_update(actor: u64) {
        use game_core::layout::materials as lm;
        game_core::materials::fake_site(actor, &mut |unit, index, shown| {
            let bits = read_u64(unit + lm::UNIT_MATERIAL_BITS.offset());
            let at = bits + 4 * u64::from(index / 32);
            let word = u32::from_le_bytes(host_sys::fake::read(at, 4).try_into().unwrap_or_default());
            let bit = 1u32 << (index % 32);
            host_sys::fake::write_u32(at, if shown { word | bit } else { word & !bit });
            true
        });
    }

    /// The game's model bind (`actors.attach`): the ModelBind class, the link setter, the bind's set and clear, as
    /// fake functions recorded at game-core's call boundary (the request's link copied into the component, as the game's set
    /// does; the bone, the type and the offset kept for `game.attached`).
    fn make_attach(&mut self) {
        use game_core::layout::attach as lt;
        BINDS.with_borrow_mut(HashMap::clear);
        UNBOUND.with_borrow_mut(Vec::clear);
        self.model_bind_class = self.method(Location::attach_modelBindVtable);
        let link_set = self.alloc(8);
        host_sys::fake::add_function(link_set, |a| {
            let (link, actor) = (a[0], a[1]);
            host_sys::fake::write_u64(link + lt::LINK_HANDLE as u64, read_u64(actor + lt::ACTOR_HANDLE.offset()));
            host_sys::fake::write(link + lt::LINK_ID.offset(), &host_sys::fake::read(actor + lt::ACTOR_ID.offset(), 4));
            host_sys::call::CallResult { x0: 1, ..Default::default() }
        });
        locations::set(Location::attach_linkSet, link_set);
        let set = self.alloc(8);
        host_sys::fake::add_function(set, |a| {
            let (mb, req) = (a[0], a[1]);
            let link = read_u64(req + lt::REQ_LINK as u64);
            host_sys::fake::write(
                mb + lt::MODELBIND_HANDLE.offset(),
                &host_sys::fake::read(link + lt::LINK_HANDLE as u64, 8),
            );
            host_sys::fake::write(
                mb + lt::MODELBIND_ID.offset(),
                &host_sys::fake::read(link + lt::LINK_ID.offset(), 4),
            );
            // (the bone's room only: the last slot's block ends with it)
            let bone = text_upto(read_u64(req + lt::REQ_BONE as u64), game_core::attach::BONE_MAX);
            let ty =
                u32::from_le_bytes(host_sys::fake::read(req + lt::REQ_TYPE as u64, 4).try_into().unwrap_or_default());
            let f = |i: u64| {
                f32::from_le_bytes(
                    host_sys::fake::read(req + lt::REQ_OFFSET as u64 + 4 * i, 4).try_into().unwrap_or_default(),
                )
            };
            BINDS.with_borrow_mut(|b| b.insert(mb, (bone, ty, [f(3), f(7), f(11)])));
            host_sys::call::CallResult::default()
        });
        locations::set(Location::attach_modelBindSet, set);
        let clear = self.alloc(8);
        host_sys::fake::add_function(clear, |a| {
            let mb = a[0];
            let parent = u32::from_le_bytes(
                host_sys::fake::read(mb + lt::MODELBIND_ID.offset(), 4).try_into().unwrap_or_default(),
            );
            host_sys::fake::write_u32(mb + lt::MODELBIND_ID.offset(), u32::MAX);
            UNBOUND.with_borrow_mut(|u| u.push((mb, parent)));
            host_sys::call::CallResult::default()
        });
        locations::set(Location::attach_modelBindClear, clear);
    }

    /// An actor's ModelBind component.
    fn model_bind_of(a: &Actor) -> u64 {
        read_u64(a.components + game_core::layout::attach::MODELBIND.offset())
    }

    /// The game holds the actor bound itself (`game.holdActor`): its ModelBind names a parent of the game's (not
    /// Link, whom a mod's attach names: a bind already made of his would read as unchanged).
    pub fn hold_actor(&mut self, key: &str) -> bool {
        let Some(a) = self.actor(key) else { return false };
        let parent = LINK_ACTOR_ID + 1;
        host_sys::fake::write_u32(Self::model_bind_of(a) + game_core::layout::attach::MODELBIND_ID.offset(), parent);
        true
    }

    /// `game.attached`: the binds the game has now, and those cleared, by the test's actor keys.
    pub fn attached(&self) -> J {
        use game_core::layout::attach as lt;
        const MODES: [&str; 6] = ["follow", "upright", "position", "modelTurn", "scaled", "positionScaled"];
        // (Link himself is named by the test's actor of type Player, the one it gave for him, else "Player")
        let player_key = || {
            self.actors
                .iter()
                .find(|(_, a)| {
                    let lc = self.life_of(a);
                    lc != 0 && mem_text(read_u64(lc + la::LIFE_RESOURCE.offset()) + la::RESOURCE_NAME) == "Player"
                })
                .map_or_else(|| "Player".to_owned(), |(k, _)| k.clone())
        };
        let key_of_id = |id: u32| {
            if id == LINK_ACTOR_ID {
                return Some(player_key());
            }
            self.actors
                .iter()
                .find(|(_, a)| host_sys::fake::read(a.address + lt::ACTOR_ID.offset(), 4) == id.to_le_bytes())
                .map(|(k, _)| k.clone())
        };
        let key_of_mb =
            |mb: u64| self.actors.iter().find(|(_, a)| Self::model_bind_of(a) == mb).map(|(k, _)| k.clone());
        let mode = |t: u32| {
            game_core::attach::AttachMode::ALL.iter().position(|m| m.game_value() == t).map_or("follow", |i| MODES[i])
        };
        let mut live = Vec::new();
        for (key, a) in &self.actors {
            let mb = Self::model_bind_of(a);
            let id = u32::from_le_bytes(
                host_sys::fake::read(mb + lt::MODELBIND_ID.offset(), 4).try_into().unwrap_or_default(),
            );
            let Some((bone, ty, off)) = BINDS.with_borrow(|b| b.get(&mb).cloned()) else { continue };
            if id == u32::MAX {
                continue;
            }
            live.push(json!({ "child": key, "parent": key_of_id(id), "bone": bone, "mode": mode(ty),
                "offset": { "x": off[0], "y": off[1], "z": off[2] }, "state": "made" }));
        }
        let ended: Vec<J> = UNBOUND.with_borrow(|u| {
            u.iter()
                .map(|(mb, parent)| {
                    let bone = BINDS.with_borrow(|b| b.get(mb).map(|x| x.0.clone()));
                    json!({ "child": key_of_mb(*mb), "parent": key_of_id(*parent), "bone": bone, "why": "detached" })
                })
                .collect()
        });
        json!({ "live": live, "ended": ended })
    }

    /// The game's pause manager (its entries, one a pause type, each with its count) and its 2D layer (`Layer2D`,
    /// found by name as the game's action finds it), with the pause's request and release and the layer's
    /// `OneShotSetLayerVisible` as fake functions: what `game.pause()` and `hideGameHud()` stand on.
    fn make_pause(&mut self) {
        use game_core::layout::pause as lp2;
        let types = game_core::pause::PauseType::ALL;
        let mgr = self.alloc(0x40);
        let entries = self.alloc(lp2::ENTRY_SIZE * types.len() as u64);
        for (i, t) in types.iter().enumerate() {
            let e = entries + lp2::ENTRY_SIZE * i as u64;
            host_sys::fake::write_u32(e + lp2::ENTRY_HASH.offset(), hash(t.name().as_bytes()));
        }
        host_sys::fake::write_u32(mgr + lp2::MGR_COUNT.offset(), types.len() as u32);
        host_sys::fake::write_u64(mgr + lp2::MGR_ENTRIES.offset(), entries);
        self.global(Location::pause_manager, mgr);
        self.pause_entries = entries;
        // (request and release: the type's count, by its hash)
        let count = move |a: &[u64], d: i32| {
            for i in 0..types.len() as u64 {
                let e = entries + lp2::ENTRY_SIZE * i;
                let h = u32::from_le_bytes(
                    host_sys::fake::read(e + lp2::ENTRY_HASH.offset(), 4).try_into().unwrap_or_default(),
                );
                if u64::from(h) == a[0] & 0xffff_ffff {
                    let at = e + lp2::ENTRY_COUNT.offset();
                    let n = u32::from_le_bytes(host_sys::fake::read(at, 4).try_into().unwrap_or_default()) as i32;
                    host_sys::fake::write_u32(at, (n + d).max(0) as u32);
                }
            }
        };
        let req = self.alloc(8);
        host_sys::fake::add_function(req, move |a| {
            count(a, 1);
            host_sys::call::CallResult::default()
        });
        locations::set(Location::pause_request, req);
        let rel = self.alloc(8);
        host_sys::fake::add_function(rel, move |a| {
            count(a, -1);
            host_sys::call::CallResult::default()
        });
        locations::set(Location::pause_release, rel);
        // (the 2D layer: one name list holding its hash at index 0, and the layer list's first layer, shown)
        let layer = self.alloc(0x100);
        host_sys::fake::write(layer + lp2::LAYER_FLAGS.offset(), &1u16.to_le_bytes());
        let hashes = self.alloc(8);
        host_sys::fake::write_u32(hashes, lp2::LAYER_2D);
        let list = self.alloc(0x40);
        host_sys::fake::write_u32(list + lp2::LIST_CAP.offset(), 1);
        host_sys::fake::write_u64(list + lp2::LIST_HASHES.offset(), hashes);
        host_sys::fake::write_u32(list + lp2::LIST_COUNT.offset(), 1);
        let names = self.alloc(0x110);
        host_sys::fake::write_u64(names + lp2::NAMES_LISTS_AT, list);
        host_sys::fake::write_u32(names + lp2::NAMES_LIVE.offset(), 1);
        let names_holder = self.alloc(0x40);
        host_sys::fake::write_u64(names_holder + lp2::NAMES.offset(), names);
        self.global(Location::pause_layerNames, names_holder);
        let array = self.alloc(8);
        host_sys::fake::write_u64(array, layer);
        let layers = self.alloc(0x40);
        host_sys::fake::write_u32(layers + lp2::LAYERS_COUNT.offset(), 1);
        host_sys::fake::write_u64(layers + lp2::LAYERS_ARRAY.offset(), array);
        self.global(Location::pause_layerList, layers);
        let set = self.alloc(8);
        host_sys::fake::add_function(set, move |a| {
            let shown = host_sys::fake::read(a[0] + lp2::EVENT_VISIBLE.offset(), 1)[0] & 1;
            host_sys::fake::write(layer + lp2::LAYER_FLAGS.offset(), &u16::from(shown).to_le_bytes());
            host_sys::call::CallResult::default()
        });
        locations::set(Location::pause_layerSetVisible, set);
        self.hud_layer = layer;
    }

    /// A message box opens a text (`game.showText`): the game takes it from its message file at its next update.
    pub fn show_text(&mut self, text: &str) {
        self.texts_waiting.push(text.to_owned());
    }

    /// The texts opened since: the site `text.opened` reached as the game reaches it, the text at the screen's
    /// fields, its file and label named.
    fn texts_open(&mut self) {
        use game_core::layout::texts as lt;
        for text in std::mem::take(&mut self.texts_waiting) {
            let at = self.alloc(text.len() as u64 + 1);
            host_sys::fake::write(at, text.as_bytes());
            let screen = self.alloc(0x400);
            host_sys::fake::write_u64(screen + lt::SCREEN_TEXT.offset(), at);
            host_sys::fake::write_u32(screen + lt::SCREEN_TEXT_LEN.offset(), text.len() as u32);
            let names = self.alloc(0x100);
            host_sys::fake::write(names + 0x20, b"Fake/Msg.msbt\0");
            host_sys::fake::write(names + 0x60, b"Fake_Label\0");
            host_sys::fake::write_u64(names, names + 0x20);
            host_sys::fake::write_u64(names + 8, names + 0x60);
            let mut c = host_sys::Ctx::zeroed();
            c.x[19] = screen;
            c.x[20] = names;
            c.x[21] = names + 8;
            if let Some(site) = game_sites::SiteId::by_name("text.opened") {
                game_sites::chain::fake_hit(site, &mut c);
            }
            self.texts_opened.push((text, at));
        }
    }

    /// The texts opened handed to their panes' letter animation (`text.set`, after the mods' phase): what each shows,
    /// a mod's text when one was swapped in.
    fn texts_set(&mut self) {
        for (text, at) in std::mem::take(&mut self.texts_opened) {
            let mut c = host_sys::Ctx::zeroed();
            c.x[0] = self.alloc(0x100);
            c.x[1] = at;
            c.x[2] = text.len() as u64;
            if let Some(site) = game_sites::SiteId::by_name("text.set") {
                game_sites::chain::fake_hit(site, &mut c);
            }
            let n = usize::try_from(c.x[2] & 0xffff_ffff).unwrap_or(0);
            let shown = String::from_utf8_lossy(&host_sys::fake::read(c.x[1], n)).into_owned();
            self.texts.push(serde_json::json!({ "text": text, "shown": shown, "frame": self.frame }));
        }
    }

    /// The game's own pause menu open or shut (`game.setGamePaused`): its pause types counted as the menu asks them.
    pub fn set_game_paused(&mut self, on: bool) {
        use game_core::layout::pause as lp2;
        for (i, t) in game_core::pause::PauseType::ALL.iter().enumerate() {
            if t.bit() & game_core::pause::MENU_TYPES != 0 {
                let at = self.pause_entries + lp2::ENTRY_SIZE * i as u64 + lp2::ENTRY_COUNT.offset();
                host_sys::fake::write_u32(at, u32::from(on));
            }
        }
    }

    /// The game shows or hides its own HUD (`game.setGameHudShown`: a cutscene hides it).
    pub fn set_hud_shown(&mut self, on: bool) {
        host_sys::fake::write(
            self.hud_layer + game_core::layout::pause::LAYER_FLAGS.offset(),
            &u16::from(on).to_le_bytes(),
        );
    }

    /// The HUD shown now (its layer's bit).
    pub fn hud_shown(&self) -> bool {
        host_sys::fake::read(self.hud_layer + game_core::layout::pause::LAYER_FLAGS.offset(), 1)[0] & 1 != 0
    }

    /// A build without the pause's request (`allowPause(false)`) or the HUD's action (`allowHideHud(false)`).
    pub fn lack(loc: Location) {
        locations::set(loc, 0);
    }

    /// The spawner's routines (`game_core::spawn`, #68's): a create request the game takes is made into an actor at the
    /// game's next update (the request then made, state 3), taken, placed by the transform setter, and deleted. Played
    /// at game-core's game-call boundary: the requests and actors are the fake game's own records.
    fn make_spawn(&mut self) {
        use game_core::layout::spawn as ls2;
        let mgr = self.alloc(8);
        self.global(Location::spawn_actorMgr, mgr);
        let sys = self.alloc(ls2::ACTOR_SYS_QUEUE.offset() + 8);
        let queue = self.alloc(8);
        host_sys::fake::write_u64(sys + ls2::ACTOR_SYS_QUEUE.offset(), queue);
        self.global(Location::spawn_actorSys, sys);
        let empty = self.alloc(8);
        locations::set(Location::spawn_emptyText, empty);
        self.method(Location::spawn_matchVtable);
        let requests = self.alloc(REQUESTS * ls2::REQUEST_SIZE);
        let f = |w: &mut World, loc: Location, run: fn(&[u64]) -> u64| {
            let at = w.alloc(8);
            host_sys::fake::add_function(at, move |a| host_sys::call::CallResult { x0: run(a), ..Default::default() });
            locations::set(loc, at);
        };
        // (create: manager, the name's pointer's cell, the place, where the request goes; x0 bit 0 taken)
        let create_at = self.alloc(8);
        host_sys::fake::add_function(create_at, move |a| {
            let name = spawn_text(read_u64(a[1]));
            if SPAWN_REFUSE.with_borrow(|r| r.contains(&name)) {
                return host_sys::call::CallResult::default();
            }
            let n = SPAWN_NEXT.get();
            SPAWN_NEXT.set((n + 1) % REQUESTS);
            let request = requests + n * ls2::REQUEST_SIZE;
            host_sys::fake::write(request, &[0; ls2::REQUEST_SIZE as usize]);
            host_sys::fake::write_u64(a[3], request);
            let fl = |at: u64, n: usize| -> Vec<f32> {
                let b = host_sys::fake::read(at, 4 * n);
                b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
            };
            let p = fl(a[2] + ls2::PLACE_POS, 3);
            let r = fl(a[2] + ls2::PLACE_ROT, 9);
            let ask = SpawnAsk {
                request,
                name,
                pos: [p[0], p[1], p[2]],
                rot: r.try_into().unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
            };
            SPAWN_ASKS.with_borrow_mut(|q| q.push(ask));
            host_sys::call::CallResult { x0: 1, ..Default::default() }
        });
        locations::set(Location::spawn_create, create_at);
        // (take: the made actor, the request's own)
        f(self, Location::spawn_take, |a| read_u64(a[0] + 0x20));
        f(self, Location::spawn_drop, |_| 0);
        f(self, Location::spawn_queueFind, |_| 0);
        f(self, Location::spawn_requestFree, |_| 0);
        f(self, Location::spawn_requestDelete, |_| 0);
        f(self, Location::spawn_actorDelete, |a| {
            SPAWN_DELETES.with_borrow_mut(|q| q.push(a[0]));
            0
        });
        // (the transform setter: 3 rows of 4, the rotation then the position)
        f(self, Location::spawn_setMatrix, |a| {
            let b = host_sys::fake::read(a[1], 48);
            let m: Vec<f32> = b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
            let pos = [m[3], m[7], m[11]];
            let bytes: Vec<u8> = pos.iter().flat_map(|v| v.to_le_bytes()).collect();
            host_sys::fake::write(a[0] + la::POS.offset(), &bytes);
            0
        });
    }

    /// The game's update of the spawner's work, each frame of play: the requests taken since made into actors, the
    /// play clock ticked, Link's update run (it asks, takes, places and removes), and the deletes it asked made.
    fn spawn_step(&mut self) {
        use game_core::layout::spawn as ls2;
        for ask in SPAWN_ASKS.with_borrow_mut(std::mem::take) {
            let key = format!("$spawned-{}", self.serial);
            let spec = ActorSpec {
                type_name: Some(ask.name.clone()),
                file: Some(ask.name.clone()),
                position: Some(ask.pos),
                ..ActorSpec::default()
            };
            self.set_actor(&key, &spec);
            let Some(a) = self.actor(&key).cloned() else { continue };
            let rot: Vec<u8> = ask.rot.iter().flat_map(|v| v.to_le_bytes()).collect();
            host_sys::fake::write(a.address + la::ROT.offset(), &rot);
            host_sys::fake::write_u32(a.address + ls2::ACTOR_STATE.offset(), ls2::STATE_IN_MAP);
            host_sys::fake::write_u32(a.address + ls2::ACTOR_ID.offset(), self.serial);
            // (its handle names it by the same id, as the game's handles do: a link to it is checked against both)
            if let Some(handle) = game_core::layout::attach::ACTOR_HANDLE.read(a.address) {
                host_sys::fake::write_u32(handle + game_core::layout::attach::HANDLE_ID.offset(), self.serial);
            }
            host_sys::fake::write_u64(ask.request + 0x20, a.address);
            host_sys::fake::write_u32(ask.request + ls2::REQUEST_STATE.offset(), ls2::REQUEST_MADE);
            self.spawns.push((key, ask.name.clone(), None));
        }
        // (the play clock, whole seconds of play, as the game's own counts them)
        self.play_ns += FRAME_NS;
        self.set_flag_hash(
            ls2::F_PLAY_CLOCK,
            &FlagValue::UInt(u32::try_from(self.play_ns / 1_000_000_000).unwrap_or(0)),
        );
        game_core::spawn::fake_link_update(self.link_sp);
        for actor in SPAWN_DELETES.with_borrow_mut(std::mem::take) {
            if let Some((key, _)) = self.actors.iter().find(|(_, a)| a.address == actor).cloned() {
                self.remove_actor(&key);
                self.spawn_ended(&key, "removed");
            }
        }
    }

    /// A spawned actor's end, noted once.
    pub fn spawn_ended(&mut self, key: &str, why: &'static str) {
        if let Some(s) = self.spawns.iter_mut().find(|(k, _, w)| k == key && w.is_none()) {
            s.2 = Some(why);
        }
    }

    /// What a placement whose own drop is `item` drops when the game sets it up now (`game.dropFor`): the site
    /// rewards.drop played after the drop reader, with the rewards the game was given. `id` is its placement id.
    pub fn drop_for(&mut self, id: u64, item: &str) -> String {
        use game_core::layout::{flags as lf2, rewards as lr};
        let actor = self.alloc(0x1000);
        let record = self.alloc(0x100);
        host_sys::fake::write_u64(actor + lf2::ACTOR_PLACEMENT.offset(), record);
        host_sys::fake::write_u32(record + lf2::PLACEMENT_FLAGS.offset(), lf2::PLACEMENT_SAVED);
        host_sys::fake::write_u64(record + lf2::PLACEMENT_ID.offset(), id);
        let info = self.alloc(0x100);
        host_sys::fake::write_u64(info + lr::DROP_INFO_ACTOR.offset(), actor);
        let (drop, name) = (self.alloc(0x100), self.alloc(0x100));
        let mut b = item.as_bytes().to_vec();
        b.push(0);
        host_sys::fake::write(name, &b);
        host_sys::fake::write_u64(drop + lr::DROP_NAME.offset(), name);
        host_sys::fake::write_u32(drop + lr::DROP_NAME_CAP.offset(), 0x100);
        if let Some(t) = game_sites::rules::TableId::by_name("rewards.drop") {
            game_sites::rules::with_published::<game_core::rewards::RewardTable, _>(t, |t| {
                if let Some(t) = t {
                    game_core::rewards::drop(t, drop, info);
                }
            });
        }
        spawn_text(name)
    }

    /// The effect that plays when the game's effect links play `name` now (`game.particleName`): the site
    /// particles.name played on the name's text, with the rules the game was given; the name itself when none takes
    /// it, `""` (an empty name: the links play nothing) when one hides it.
    pub fn particle_name(&mut self, name: &str) -> String {
        let mut b = name.as_bytes().to_vec();
        b.push(0);
        let at = self.alloc(b.len() as u64);
        host_sys::fake::write(at, &b);
        let mut looked_up = at;
        if let Some(t) = game_sites::rules::TableId::by_name("particles.name") {
            game_sites::rules::with_published::<game_core::particles::NameTable, _>(t, |t| {
                if let Some(t) = t {
                    looked_up = game_core::particles::site_name(t, at);
                }
            });
        }
        // (a replacement's name: its place among the kept ones, no byte past it, which may be the last)
        text_upto(looked_up, if looked_up == at { b.len() } else { game_core::particles::NAME_MAX + 1 })
    }

    /// The game refuses to make the actor file `name` from now on (`game.refuseSpawn`): its packs are not there.
    pub fn refuse_spawn(name: &str) {
        SPAWN_REFUSE.with_borrow_mut(|r| r.push(name.to_owned()));
    }

    /// Link picks up `count` of an item for `reason` (`game.takeItem`): the game's add at its next update, its sites
    /// hit.
    pub fn take_item(&mut self, name: &str, count: i32, reason: game_core::items::Reason) {
        self.pickups.push((name.to_owned(), count, reason));
    }

    /// The pickups waiting, added now.
    fn pick_up(&mut self) {
        for (name, count, reason) in std::mem::take(&mut self.pickups) {
            self.add_item(&name, count, reason);
        }
    }

    fn add_item(&mut self, name: &str, count: i32, reason: game_core::items::Reason) {
        let text = self.cell + 0x800;
        let mut b = name.as_bytes().to_vec();
        b.push(0);
        host_sys::fake::write(text, &b);
        pouch_add(self.cell, text, name, count, reason);
    }

    /// How many of an item Link holds, set without an event (`game.setHeld`).
    pub fn set_held(name: &str, count: i32) {
        POUCH.with_borrow_mut(|p| p.insert(name.to_owned(), count));
    }

    /// Whether the pouch's add of an item is never reached (`game.setNoRoom`): the action finishes having added none of
    /// it, as the game's for a name its add does not take. Ammunition with no room is `game.setMost`.
    pub fn set_no_room(name: &str, none: bool) {
        NO_ROOM.with_borrow_mut(|r| if none { r.insert(name.to_owned()) } else { r.remove(name) });
    }

    /// What the pouch's add reads the game's pouch contents from (this thread's fake game): the session's reader.
    pub fn set_pouch_rows(reader: Option<std::sync::Arc<dyn api::services::host::ContentReader>>) {
        POUCH_ROWS.with_borrow_mut(|r| *r = reader);
    }

    /// The most Link holds of an item (`game.setMost`; `None`: no most), as the game's bag holds its ammunition: the
    /// pouch's add past it is taken and adds what fits.
    pub fn set_most(name: &str, most: Option<i32>) {
        MOST.with_borrow_mut(|m| match most {
            Some(n) => m.insert(name.to_owned(), n),
            None => m.remove(name),
        });
    }

    fn container(&mut self, kind: Kind) -> Option<&mut Container> {
        self.containers.iter_mut().find(|c| c.kind == kind)
    }

    /// The entry of flag `hash` in its kind's container, made when it is not there: `None` when the container is full.
    fn entry(&mut self, kind: FlagKind, hash: u32) -> Option<(u64, &mut Container)> {
        self.entry_in(Kind::Flag(kind), hash)
    }

    fn entry_in(&mut self, kind: Kind, hash: u32) -> Option<(u64, &mut Container)> {
        let c = self.container(kind)?;
        let lay = kind.layout();
        let stride = lay.stride;
        if let Some(&i) = c.index.get(&hash) {
            return Some((c.entries + u64::from(i) * stride, c));
        }
        if c.count >= FLAGS || hash == 0 {
            return None;
        }
        let i = c.count;
        let mut slot = hash % SLOTS;
        loop {
            let at = c.table + u64::from(slot) * lf::SLOT_SIZE;
            let taken = host_sys::fake::read(at, 4);
            if taken == [0, 0, 0, 0] {
                host_sys::fake::write_u32(at, hash);
                host_sys::fake::write_u32(at + 4, i);
                break;
            }
            slot = (slot + 1) % SLOTS;
        }
        c.count += 1;
        c.index.insert(hash, i);
        host_sys::fake::write_u32(c.head + lf::HEADER_COUNT.offset(), c.count);
        let own = match kind {
            Kind::Flag(FlagKind::Text) => c.texts + u64::from(i) * TEXT,
            Kind::Array(_) => c.values + u64::from(i) * ARRAY_VALUES as u64 * 4,
            Kind::Flag(_) => 0,
        };
        if own != 0 {
            host_sys::fake::write_u64(c.entries + u64::from(i) * stride + lay.value, own);
        }
        Some((c.entries + u64::from(i) * stride, c))
    }

    /// An array flag set by its name (made when it is not there), each value as `flags.getArray` reads it: `false`
    /// when its kind's container is full or it has more than [`ARRAY_VALUES`] values.
    pub fn set_array(&mut self, name: &str, kind: ArrayKind, values: &[i64]) -> bool {
        if values.len() > ARRAY_VALUES {
            return false;
        }
        let Some((entry, _)) = self.entry_in(Kind::Array(kind), hash(name.as_bytes())) else { return false };
        let mut words = vec![0u32; if kind == ArrayKind::Bool { values.len().div_ceil(32) } else { values.len() }];
        for (i, &v) in values.iter().enumerate() {
            match kind {
                ArrayKind::Bool => words[i / 32] |= u32::from(v != 0) << (i % 32),
                _ => words[i] = v as u32,
            }
        }
        let at = host_sys::fake::read(entry + kind.container().value, 8);
        let at = u64::from_le_bytes(at.try_into().unwrap_or_default());
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        host_sys::fake::write(at, &bytes);
        host_sys::fake::write_u32(entry + lf::ARRAY_LENGTH.offset(), values.len() as u32);
        true
    }

    /// A flag set by its hash (made when it is not there): `false` when its kind's container is full.
    pub fn set_flag_hash(&mut self, hash: u32, value: &FlagValue) -> bool {
        let kind = match value {
            FlagValue::Bool(_) => FlagKind::Bool,
            FlagValue::Int(_) => FlagKind::Int,
            FlagValue::Float(_) => FlagKind::Float,
            FlagValue::Text(_) => FlagKind::Text,
            FlagValue::Enum(_) => FlagKind::Enum,
            FlagValue::UInt(_) => FlagKind::UInt,
        };
        let at = kind.container().value;
        let Some((entry, c)) = self.entry(kind, hash) else { return false };
        match value {
            FlagValue::Bool(b) => host_sys::fake::write(entry + at, &[u8::from(*b)]),
            FlagValue::Int(n) => host_sys::fake::write(entry + at, &n.to_le_bytes()),
            FlagValue::Float(f) => host_sys::fake::write(entry + at, &f.to_le_bytes()),
            FlagValue::Enum(n) | FlagValue::UInt(n) => host_sys::fake::write(entry + at, &n.to_le_bytes()),
            FlagValue::Text(t) => {
                let i = c.index.get(&hash).copied().unwrap_or(0);
                let text = c.texts + u64::from(i) * TEXT;
                let mut buf = [0u8; TEXT as usize];
                let mut n = t.len().min(TEXT as usize - 1);
                while !t.is_char_boundary(n) {
                    n -= 1;
                }
                buf[..n].copy_from_slice(&t.as_bytes()[..n]);
                host_sys::fake::write(text, &buf);
            }
        }
        // (Link's life and most life: his life component's too, which the game copies into these flags each frame)
        if let (FlagValue::Int(n), Some(at)) = (value, self.link_life_param(hash)) {
            host_sys::fake::write(at + la::LIFE_PARAM_VALUE.offset(), &n.to_le_bytes());
        }
        true
    }

    /// A flag set by its name.
    pub fn set_flag(&mut self, name: &str, value: &FlagValue) -> bool {
        self.set_flag_hash(hash(name.as_bytes()), value)
    }

    /// A flag's value by its hash (see [`World::flag`]).
    fn flag_hash(&self, h: u32) -> Option<FlagValue> {
        self.flag_of(h)
    }

    /// A flag's value by its name, as the game holds it now (a mod's write included): `None` when there is none.
    pub fn flag(&self, name: &str) -> Option<FlagValue> {
        self.flag_of(hash(name.as_bytes()))
    }

    fn flag_of(&self, h: u32) -> Option<FlagValue> {
        for c in &self.containers {
            let Kind::Flag(kind) = c.kind else { continue };
            let Some(&i) = c.index.get(&h) else { continue };
            let lay = kind.container();
            let at = c.entries + u64::from(i) * lay.stride + lay.value;
            return Some(match kind {
                FlagKind::Bool => FlagValue::Bool(host_sys::fake::read(at, 1)[0] & 1 != 0),
                FlagKind::Float => {
                    let b = host_sys::fake::read(at, 4);
                    FlagValue::Float(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                }
                FlagKind::Text => {
                    let b = host_sys::fake::read(c.texts + u64::from(i) * TEXT, TEXT as usize);
                    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
                    FlagValue::Text(String::from_utf8_lossy(&b[..end]).into_owned())
                }
                FlagKind::Enum | FlagKind::UInt => {
                    let b = host_sys::fake::read(at, 4);
                    let n = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                    if kind == FlagKind::Enum { FlagValue::Enum(n) } else { FlagValue::UInt(n) }
                }
                FlagKind::Int => {
                    let b = host_sys::fake::read(at, 4);
                    FlagValue::Int(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                }
            });
        }
        None
    }

    // ---- the state ----

    /// The map set (`""`: none).
    /// The game's flags now, as a save keeps them.
    fn saved(&self) -> Saved {
        let mut ranges = Vec::new();
        for c in &self.containers {
            let stride = c.kind.layout().stride;
            ranges.push((c.entries, u64::from(FLAGS) * stride));
            ranges.push((c.table, u64::from(SLOTS) * lf::SLOT_SIZE));
            ranges.push((c.head + lf::HEADER_COUNT.offset(), 4));
            if c.texts != 0 {
                ranges.push((c.texts, u64::from(FLAGS) * TEXT));
            }
            if c.values != 0 {
                ranges.push((c.values, u64::from(FLAGS) * ARRAY_VALUES as u64 * 4));
            }
        }
        ranges.push((self.bool64, u64::from(BOOL64) * lf::BOOL64_STRIDE));
        let mem = ranges.into_iter().map(|(at, n)| (at, host_sys::fake::read(at, n as usize))).collect();
        Saved { mem, containers: self.containers.clone(), bool64_used: self.bool64_used }
    }

    /// The game saved to `slot`: its flags as they are now are that slot's.
    pub fn save_slot(&mut self, slot: i32) {
        let s = self.saved();
        self.saves.insert(slot, s);
        self.slot = Some(slot);
    }

    /// The game loaded `slot`: its flags are the slot's save's (a slot never saved keeps them as they are, a new
    /// playthrough's). `false` when the slot has no save.
    pub fn load_slot(&mut self, slot: i32) -> bool {
        self.slot = Some(slot);
        let Some(s) = self.saves.get(&slot).cloned() else {
            // (a slot with no save: a new playthrough there, which begins in a map: the one played before the title
            // stands for the game's start)
            if self.title_from.is_empty() {
                return false;
            }
            let m = self.title_from.clone();
            self.set_map(&m);
            return false;
        };
        for (at, bytes) in &s.mem {
            host_sys::fake::write(*at, bytes);
        }
        self.containers = s.containers;
        self.bool64_used = s.bool64_used;
        true
    }

    /// A slot's save copied to another.
    pub fn copy_slot(&mut self, from: i32, to: i32) {
        match self.saves.get(&from).cloned() {
            Some(s) => self.saves.insert(to, s),
            None => self.saves.remove(&to),
        };
    }

    /// A slot's save deleted.
    pub fn delete_slot(&mut self, slot: i32) {
        self.saves.remove(&slot);
    }

    pub fn set_map(&mut self, map: &str) {
        self.set_flag_hash(ls::FLAG_CURRENT_BANC, &FlagValue::Text(map.to_owned()));
        pick_up_window_map_change();
    }

    /// Link's age: the child (`true`) or the adult.
    pub fn set_child(&mut self, child: bool) {
        self.set_flag_hash(ls::FLAG_CHILDHOOD, &FlagValue::Bool(child));
        let state = read_u64(Location::items_pouchState.addr());
        host_sys::fake::write(state + game_core::layout::items::SHORTCUT_AGE.offset(), &[u8::from(child)]);
    }

    /// The time of day, 0 up to 24.
    pub fn set_hours(&mut self, hours: f64) {
        let seconds = (hours.clamp(0.0, 24.0) * 3600.0) as i32;
        host_sys::fake::write(self.clock_record + ls::RECORD_FLAGS.offset(), &[0]);
        host_sys::fake::write_u32(self.clock_record + ls::RECORD_SECONDS.offset(), seconds as u32);
    }

    /// What the game does from now on: the load flag, the event, the map left on the title screen; a pause stops
    /// Link's update (it reads paused at once: his last update a second ago).
    pub fn set_mode(&mut self, mode: Mode) {
        // (a load begins: the pickup window left busy stops there, as at a map change)
        if mode == Mode::Loading && self.mode != Mode::Loading {
            pick_up_window_map_change();
        }
        self.mode = mode;
        self.set_flag_hash(ls::FLAG_LOADING_BANC, &FlagValue::Bool(mode == Mode::Loading));
        host_sys::fake::write_u64(self.events + ls::EVENTMGR_EVENT.offset(), u64::from(mode == Mode::Movie));
        if mode == Mode::Title {
            if let Some(FlagValue::Text(m)) = self.flag_hash(ls::FLAG_CURRENT_BANC)
                && !m.is_empty()
            {
                self.title_from = m;
            }
            self.set_map("");
        }
        self.seen();
    }

    /// The game's load flag alone (`GameState.loading`), the mode left as it is: a save's load from the title's file
    /// list sets it while there is no map yet.
    pub fn set_loading(&mut self, loading: bool) {
        self.set_flag_hash(ls::FLAG_LOADING_BANC, &FlagValue::Bool(loading));
    }

    /// Link in the game or not: his actor's class (gone, he reads absent at once), and his update.
    pub fn set_link(&mut self, here: bool) {
        self.link_here = here;
        let vtable = if here { Location::actors_vtable.addr() } else { 0 };
        host_sys::fake::write_u64(self.link + lp::ACTOR_VTABLE.offset(), vtable);
        self.write_position();
        self.seen();
    }

    /// Link's update as the mode has it: now while he plays, a second ago while paused.
    fn seen(&self) {
        if !self.link_here {
            return;
        }
        if self.mode == Mode::Paused {
            let now = host_sys::time::now_ns();
            host_sys::fake::set_now(now - 1_000_000_000);
            game_core::player::seen(self.link);
            host_sys::fake::set_now(now);
        } else {
            game_core::player::seen(self.link);
        }
    }

    /// Link's position set.
    pub fn set_position(&mut self, p: [f32; 3]) {
        self.position = p;
        self.write_position();
        // (he stands there: his air peak is his y, as the game keeps it while he stands)
        self.set_air_peak(p[1]);
    }

    /// Link rolls from now (`Some`: the way, `None` the player's own roll) or does so no more.
    pub fn set_roll(&mut self, roll: Option<Option<f32>>) {
        self.link_roll = roll;
        if self.link_bsa == 0 {
            return;
        }
        host_sys::fake::write_u64(self.link_bsa, if roll.is_some() { ACTION_BASE } else { 0 });
    }

    /// Link's roll under way ([`Self::set_roll`]).
    pub fn roll(&self) -> Option<Option<f32>> {
        self.link_roll
    }

    /// The highest y Link reached since he last stood on the ground, as his life component keeps it and his player
    /// object's fall start, from which the game makes it.
    pub fn set_air_peak(&mut self, y: f32) {
        if self.link_life != 0 {
            host_sys::fake::write(self.link_life + lp::AIR_PEAK_Y.offset(), &y.to_le_bytes());
        }
        if self.link_player != 0 {
            for f in [lp::FALL_START_Y, lp::FALL_START_Y2] {
                host_sys::fake::write(self.link_player + f.offset(), &y.to_le_bytes());
            }
        }
    }

    fn write_position(&self) {
        let mut b = [0u8; 12];
        for (i, v) in self.position.iter().enumerate() {
            b[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        host_sys::fake::write(self.link + lp::POS_AT, &b);
    }

    /// Link's position as the game holds it (a mod's write included).
    pub fn position(&self) -> [f32; 3] {
        let b = host_sys::fake::read(self.link + lp::POS_AT, 12);
        core::array::from_fn(|i| f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]))
    }

    /// One of Link's numbers (`life`, `maxLife`, `rupees`, `maxRupees`) set, quarter hearts for life.
    pub fn set_number(&mut self, flag: u32, value: i64) {
        let v = i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX });
        self.set_flag_hash(flag, &FlagValue::Int(v));
    }

    /// One of Link's numbers as the game holds it now.
    pub fn number(&self, flag: u32) -> Option<i64> {
        let c = self.containers.iter().find(|c| c.kind == Kind::Flag(FlagKind::Int))?;
        let &i = c.index.get(&flag)?;
        let lay = FlagKind::Int.container();
        let b = host_sys::fake::read(c.entries + u64::from(i) * lay.stride + lay.value, 4);
        Some(i64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    }

    /// The flags of Link's numbers.
    pub const LIFE: u32 = lp::FLAG_LIFE;
    /// His most life.
    pub const MAX_LIFE: u32 = lp::FLAG_MAX_LIFE;
    /// His rupees.
    pub const RUPEES: u32 = lp::FLAG_RUPEES;
    /// His wallet.
    pub const MAX_RUPEES: u32 = lp::FLAG_MAX_RUPEES;

    // ---- the actors ----

    /// The actor a test placed under `key`.
    pub fn actor(&self, key: &str) -> Option<&Actor> {
        self.actors.iter().find(|(k, _)| k == key).map(|(_, a)| a)
    }

    /// An actor placed, or changed: a new one is in the game from the next frame on (the list spawns it at its poll).
    pub fn set_actor(&mut self, key: &str, spec: &ActorSpec) {
        if self.actor(key).is_none() {
            let a = self.make_actor();
            self.actors.push((key.to_owned(), a));
        }
        let Some(a) = self.actor(key).cloned() else { return };
        if let Some(serial) = spec.serial {
            host_sys::fake::write_u32(a.address + la::SERIAL.offset(), serial);
        }
        if let Some(name) = &spec.file {
            let at = host_sys::fake::read(a.address + la::FILE.offset(), 8);
            let p = u64::from_le_bytes([at[0], at[1], at[2], at[3], at[4], at[5], at[6], at[7]]);
            host_sys::fake::write(p, &name_bytes(name));
        }
        if let Some(name) = &spec.type_name {
            let lc = self.life_component(&a);
            let resource = host_sys::fake::read(lc + la::LIFE_RESOURCE.offset(), 8);
            let r = u64::from_le_bytes([
                resource[0],
                resource[1],
                resource[2],
                resource[3],
                resource[4],
                resource[5],
                resource[6],
                resource[7],
            ]);
            host_sys::fake::write(r + la::RESOURCE_NAME, &name_bytes(name));
        }
        if let Some(life) = spec.life {
            self.life_component(&a);
            let p = if life.is_some() { a.life } else { 0 };
            let lc = self.life_of(&a);
            host_sys::fake::write_u64(lc + la::LIFE_CURRENT.offset(), p);
            if let Some(v) = life {
                host_sys::fake::write(a.life + la::LIFE_PARAM_VALUE.offset(), &v.to_le_bytes());
            }
        }
        if let Some(max) = spec.max_life {
            self.life_component(&a);
            let p = if max.is_some() { a.max } else { 0 };
            let lc = self.life_of(&a);
            host_sys::fake::write_u64(lc + la::LIFE_MAX.offset(), p);
            if let Some(v) = max {
                host_sys::fake::write(a.max + la::LIFE_PARAM_VALUE.offset(), &v.to_le_bytes());
            }
        }
        if let Some(p) = spec.position {
            host_sys::fake::write(a.address + la::POS.offset(), &floats(&p));
        }
        if let Some([yaw, pitch, roll]) = spec.rotation {
            host_sys::fake::write(
                a.address + la::ROT.offset(),
                &floats(&game_core::actors::rotation_from_angles(yaw, pitch, roll)),
            );
        }
        if let Some(s) = spec.scale {
            host_sys::fake::write(a.address + la::SCALE.offset(), &floats(&s));
        }
        if let Some(v) = spec.visible {
            let m = match v {
                Some(_) => self.alloc(la::MODEL_DIRTY.offset() + 8),
                None => 0,
            };
            host_sys::fake::write_u64(a.components + la::MODEL.offset(), m);
            if let Some(shown) = v {
                host_sys::fake::write(m + la::MODEL_SHOWN.offset(), &[u8::from(shown)]);
            }
        }
        if spec.movable == Some(false) {
            host_sys::fake::write_u64(a.components + la::CONTROLLER_CHAIN[0], 0);
        }
        if spec.body == Some(true) && game_core::actors::body(a.address).is_none() {
            // (its physics' rigid bodies, the main one among them; with no controller down the chain when it has none)
            let mut physics = read_u64(a.components + la::PHYSICS.offset());
            if physics == 0 {
                physics = self.alloc(0x100);
                host_sys::fake::write_u64(a.components + la::PHYSICS.offset(), physics);
            }
            let mut bodies = read_u64(physics + la::PHYSICS_BODIES.offset());
            if bodies == 0 {
                bodies = self.alloc(0x200);
                host_sys::fake::write_u64(physics + la::PHYSICS_BODIES.offset(), bodies);
            }
            let body = self.alloc(0x200);
            host_sys::fake::write_u64(bodies + la::BODIES_MAIN.offset(), body);
        }
        if let (Some(v), Some(body)) = (spec.velocity, game_core::actors::body(a.address)) {
            host_sys::fake::write(body + la::BODY_LINEAR_VELOCITY.offset(), &floats(&v));
        }
        if spec.lift.is_some() || spec.thrown_velocity.is_some() {
            let mut l = read_u64(a.components + la::LIFTABLE.offset());
            if l == 0 {
                l = self.alloc(0x200);
                host_sys::fake::write_u64(a.components + la::LIFTABLE.offset(), l);
            }
            if let Some(lift) = spec.lift {
                // (free: the state not valid, as the game's own when nothing holds it)
                let state = lift.game_value();
                host_sys::fake::write(l + la::LIFTABLE_ACTIVE.offset(), &[u8::from(state.is_some())]);
                host_sys::fake::write_u32(l + la::LIFTABLE_STATE.offset(), state.unwrap_or(0));
            }
            if let Some(v) = spec.thrown_velocity {
                host_sys::fake::write(l + la::LIFTABLE_THROWN.offset(), &floats(&v));
            }
        }
    }

    /// A new GameActor: its page, its components, its file's name (empty), no rotation, scale 1, its serial.
    fn make_actor(&mut self) -> Actor {
        let address = self.alloc(0x1000);
        let components = self.alloc(0x400);
        let file = self.alloc(NAME);
        let life = self.alloc(0x10);
        let max = self.alloc(0x10);
        host_sys::fake::write_u64(address + la::VTABLE.offset(), Location::actors_vtable.addr());
        host_sys::fake::write_u64(address + la::COMPONENTS.offset(), components);
        host_sys::fake::write_u64(address + la::FILE.offset(), file);
        // (a live GameActor as the engine's handles name it: its id, its state, its handle object; and a ModelBind
        // component, free, which the game's bind action fills)
        {
            use game_core::layout::attach as lt;
            self.actor_ids += 1;
            let id = self.actor_ids;
            let handle = self.alloc(0x100);
            host_sys::fake::write_u32(address + lt::ACTOR_ID.offset(), id);
            host_sys::fake::write_u32(address + lt::ACTOR_STATE.offset(), 4);
            host_sys::fake::write_u64(address + lt::ACTOR_HANDLE.offset(), handle);
            host_sys::fake::write_u64(handle + lt::HANDLE_ACTOR.offset(), address);
            host_sys::fake::write_u32(handle + lt::HANDLE_ID.offset(), id);
            let mb = self.alloc(0x200);
            host_sys::fake::write_u64(components + lt::MODELBIND.offset(), mb);
            host_sys::fake::write_u64(mb + lt::MODELBIND_VTABLE.offset(), self.model_bind_class);
            host_sys::fake::write_u32(mb + lt::MODELBIND_ID.offset(), u32::MAX);
            host_sys::fake::write(mb + lt::MODELBIND_BONE.offset(), &0xffffu16.to_le_bytes());
        }
        host_sys::fake::write(
            address + la::ROT.offset(),
            &floats(&game_core::actors::rotation_from_angles(0.0, 0.0, 0.0)),
        );
        host_sys::fake::write(address + la::SCALE.offset(), &floats(&[1.0, 1.0, 1.0]));
        host_sys::fake::write_u32(address + la::SERIAL.offset(), self.serial);
        self.serial += 1;
        // (its character controller, down the chain from its components, its vtable's slots the game's methods)
        let mut at = components;
        for off in la::CONTROLLER_CHAIN {
            let next = self.alloc(0x100);
            host_sys::fake::write_u64(at + off, next);
            at = next;
        }
        let vtable = self.alloc(VTABLE);
        host_sys::fake::write_u64(at, vtable);
        for (slot, loc) in [
            (la::CCT_CHANGE_POSITION_SLOT, Location::actors_cctChangePosition),
            (la::CCT_CHANGE_ROTATION_SLOT, Location::actors_cctChangeRotation),
            (la::CCT_SET_VELOCITY_SLOT, Location::actors_cctSetVelocity),
        ] {
            host_sys::fake::write_u64(vtable + slot, loc.addr());
        }
        let skeleton = self.make_skeleton(components);
        let controller = self.make_controller(components);
        Actor { address, components, life, max, here: true, skeleton, held: false, controller }
    }

    /// An actor's model and its skeleton, as the pose site finds them (game_core::layout::pose): the components'
    /// model component, its model naming the skeleton's world matrices, and the skeleton's resource with three bones
    /// (`Root`, `Spine_2` its child, `Head` the spine's), their local transforms none (the game's identity flags).
    fn make_skeleton(&mut self, components: u64) -> u64 {
        use game_core::layout::pose as lpose;
        const BONES: [(&str, u16); 3] = [("Root", lpose::NO_PARENT), ("Spine_2", 0), ("Head", 1)];
        let block = self.alloc(0x1000);
        let (part, model, world, local) = (block, block + 0x100, block + 0x500, block + 0x600);
        let (resource, records, skeleton, names) = (block + 0x780, block + 0x800, block + 0x940, block + 0xa00);
        host_sys::fake::write_u64(components + lpose::COMPONENTS_MODEL.offset(), part);
        host_sys::fake::write_u64(part + lpose::MODEL_OBJECT.offset(), model);
        host_sys::fake::write_u64(model + lpose::MODEL_WORLD.offset(), world);
        self.make_unit(model);
        host_sys::fake::write_u64(skeleton + lpose::SKELETON_RESOURCE.offset(), resource);
        host_sys::fake::write_u64(skeleton + lpose::SKELETON_LOCAL.offset(), local);
        host_sys::fake::write_u64(skeleton + lpose::SKELETON_WORLD.offset(), world);
        host_sys::fake::write_u64(resource + lpose::RESOURCE_BONES.offset(), records);
        host_sys::fake::write(resource + lpose::RESOURCE_COUNT.offset(), &(BONES.len() as u16).to_le_bytes());
        for (i, (name, parent)) in BONES.iter().enumerate() {
            let i = i as u64;
            let text = names + 0x20 * i;
            host_sys::fake::write(text, &(name.len() as u16).to_le_bytes());
            host_sys::fake::write(text + 2, name.as_bytes());
            let record = records + lpose::BONE_SIZE * i;
            host_sys::fake::write_u64(record + lpose::BONE_NAME.offset(), text);
            host_sys::fake::write(record + lpose::BONE_PARENT.offset(), &parent.to_le_bytes());
            let flags = lpose::FLAGS_IDENTITY | lpose::FLAGS_SCALE_ONE;
            host_sys::fake::write(local + lpose::LOCAL_SIZE as u64 * i, &flags.to_le_bytes());
        }
        skeleton
    }

    /// `game.bones(key)`: the actor's bones' local transforms as the game has them now, by name; and whether its last
    /// update was skipped (`held`). `None` for no such actor.
    pub fn bones(&self, key: &str) -> Option<J> {
        use game_core::layout::pose as lpose;
        // (Link himself is named by the test's actor of type Player, or "Player")
        let player = |a: &Actor| {
            let lc = self.life_of(a);
            lc != 0 && mem_text(read_u64(lc + la::LIFE_RESOURCE.offset()) + la::RESOURCE_NAME) == "Player"
        };
        let (skeleton, held) = match self.actor(key) {
            Some(a) if player(a) => (self.link_skeleton, self.link_held),
            Some(a) => (a.skeleton, a.held),
            None if key == "Player" => (self.link_skeleton, self.link_held),
            None => return None,
        };
        let local = read_u64(skeleton + lpose::SKELETON_LOCAL.offset());
        let mut out = serde_json::Map::new();
        for (i, name) in ["Root", "Spine_2", "Head"].iter().enumerate() {
            let b = host_sys::fake::read(local + (lpose::LOCAL_SIZE * i) as u64, lpose::LOCAL_SIZE);
            let l = game_core::pose::Local::read(&b.try_into().ok()?);
            let r = game_core::actors::rotation_to_angles(&l.rotation()).unwrap_or_default();
            let v3 = |v: [f32; 3]| serde_json::json!({ "x": v[0], "y": v[1], "z": v[2] });
            out.insert(
                (*name).to_owned(),
                serde_json::json!({
                    "rotation": { "yaw": r.yaw, "pitch": r.pitch, "roll": r.roll },
                    "translation": v3(l.translation),
                    "scale": v3(l.scale),
                }),
            );
        }
        Some(serde_json::json!({ "bones": out, "held": held }))
    }

    /// The actor's life component, made at its first use (a resource, named as its type, and no parameters yet).
    fn life_component(&mut self, a: &Actor) -> u64 {
        let lc = self.life_of(a);
        if lc != 0 {
            return lc;
        }
        let lc = self.alloc(la::LIFE_MAX.offset() + 8);
        let resource = self.alloc(la::RESOURCE_NAME + la::RESOURCE_NAME_SIZE as u64);
        host_sys::fake::write_u64(lc + la::LIFE_RESOURCE.offset(), resource);
        host_sys::fake::write_u64(a.components + la::LIFE_COMPONENT.offset(), lc);
        lc
    }

    fn life_of(&self, a: &Actor) -> u64 {
        let b = host_sys::fake::read(a.components + la::LIFE_COMPONENT.offset(), 8);
        u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
    }

    /// The actor's life now (a mod's write included), `None` when it has none.
    pub fn actor_life(&self, key: &str) -> Option<i32> {
        let a = self.actor(key)?;
        let lc = self.life_of(a);
        if lc == 0 {
            return None;
        }
        let p = host_sys::fake::read(lc + la::LIFE_CURRENT.offset(), 8);
        if p.iter().all(|&b| b == 0) {
            return None;
        }
        let v = host_sys::fake::read(a.life + la::LIFE_PARAM_VALUE.offset(), 4);
        Some(i32::from_le_bytes([v[0], v[1], v[2], v[3]]))
    }

    /// The test's key of the actor at `address`.
    pub fn actor_key(&self, address: u64) -> Option<String> {
        self.actors.iter().find(|(_, a)| a.address == address).map(|(k, _)| k.clone())
    }

    /// The actor gone from the game (deleted: its class is gone at once, the list removes it at its next poll).
    pub fn remove_actor(&mut self, key: &str) -> bool {
        let Some(i) = self.actors.iter().position(|(k, _)| k == key) else { return false };
        let (_, a) = self.actors.remove(i);
        host_sys::fake::write_u64(a.address + la::VTABLE.offset(), 0);
        true
    }

    /// One write made the game's way, as far as the fake game keeps the actor: its life, place, rotation and shown
    /// written, a hit taken from its life, a push recorded; and noted for `game.actorWrites`.
    fn make_write(&mut self, key: &str, a: &Actor, e: &game_core::actors::WriteEntry) {
        use game_core::actors::WriteKinds as K;
        let has = |k: K| e.what & k.bits() == k.bits();
        let mut rec = serde_json::Map::new();
        rec.insert("key".into(), key.into());
        let v3 = |v: &[f32; 3]| serde_json::json!({ "x": v[0], "y": v[1], "z": v[2] });
        if has(K::LIFE) {
            let max = Self::param(a.max).unwrap_or(i32::MAX).max(1);
            let life = e.value.clamp(1, max);
            host_sys::fake::write(a.life + la::LIFE_PARAM_VALUE.offset(), &life.to_le_bytes());
            rec.insert("life".into(), life.into());
        }
        if has(K::DAMAGE) {
            let now = Self::param(a.life).unwrap_or(0);
            let life = now.saturating_sub(e.damage).max(0);
            host_sys::fake::write(a.life + la::LIFE_PARAM_VALUE.offset(), &life.to_le_bytes());
            rec.insert("damage".into(), e.damage.into());
        }
        if has(K::POS) {
            host_sys::fake::write(a.address + la::POS.offset(), &floats(&e.pos));
            rec.insert("position".into(), v3(&e.pos));
        }
        if has(K::ROT) {
            host_sys::fake::write(a.address + la::ROT.offset(), &floats(&e.rot));
            if let Some(r) = game_core::actors::rotation_to_angles(&e.rot) {
                rec.insert("rotation".into(), serde_json::json!({ "yaw": r.yaw, "pitch": r.pitch, "roll": r.roll }));
            }
        }
        if has(K::VEL) {
            rec.insert("velocity".into(), v3(&e.vel));
        }
        if has(K::SHOWN) {
            let b = host_sys::fake::read(a.components + la::MODEL.offset(), 8);
            let m = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
            if m != 0 {
                host_sys::fake::write(m + la::MODEL_SHOWN.offset(), &[u8::from(e.shown != 0)]);
            }
            rec.insert("visible".into(), (e.shown != 0).into());
        }
        if has(K::SOUND) {
            // (the key's text the write carries, the table's own: read as the game's reads are, never past its end;
            // the write is made only while it is still the live table's event, as the site checks: `sound_live`)
            if let Some(text) = game_core::sounds::read_key(e.sound) {
                rec.insert("sound".into(), text.into());
            }
        }
        self.actor_writes.push(serde_json::Value::Object(rec));
    }

    /// The parameter of Link's life component that holds the flag `hash` (his life, his most life), `None` for any
    /// other flag or before he is made.
    fn link_life_param(&self, hash: u32) -> Option<u64> {
        let at = match hash {
            Self::LIFE => la::LIFE_CURRENT,
            Self::MAX_LIFE => la::LIFE_MAX,
            _ => return None,
        };
        (self.link_life != 0).then(|| read_u64(self.link_life + at.offset())).filter(|&p| p != 0)
    }

    /// Link's update as far as his life goes: the life and damage writes published for him made in his life component
    /// (a life held to 1 to his most, as the site makes it; a hit taken from his life, down to 0), then the component
    /// copied into his flags, as the game copies it each frame (a flag written alone goes back to it). His heart
    /// containers are copied as they were when the frame began, so a write of them in the mods' phase reaches the flag
    /// a frame late, as in the game (#3656's run, 2026-12-14: one frame after a write `PlayerStatus.MaxLife` read the
    /// old value and his life component the new one).
    fn link_life_update(&mut self) {
        use game_core::actors::WriteKinds as K;
        let (Some(life), Some(max)) = (self.link_life_param(Self::LIFE), self.link_life_param(Self::MAX_LIFE)) else {
            return;
        };
        for (kind, is_life) in [(K::LIFE, true), (K::DAMAGE, false)] {
            game_core::actors::fake_writes(self.link, Some(kind), &mut |e| {
                let now = Self::param(life).unwrap_or(0);
                let v = if is_life {
                    e.value.clamp(1, Self::param(max).unwrap_or(0).max(1))
                } else {
                    now.saturating_sub(e.damage).max(0)
                };
                host_sys::fake::write(life + la::LIFE_PARAM_VALUE.offset(), &v.to_le_bytes());
                true
            });
        }
        let Some(most) = Self::param(max).filter(|&m| m >= 1) else { return };
        let now = Self::param(life).unwrap_or(0);
        self.set_number(Self::LIFE, now.into());
        self.set_number(Self::MAX_LIFE, most.into());
        // (the flag alone: his component keeps the new value, which the next frame's copy takes)
        if let Some(seen) = self.hearts_seen.filter(|&m| m >= 1 && m != most)
            && let Some((entry, _)) = self.entry(FlagKind::Int, Self::MAX_LIFE)
        {
            host_sys::fake::write(entry + FlagKind::Int.container().value, &seen.to_le_bytes());
        }
    }

    fn param(p: u64) -> Option<i32> {
        let v = host_sys::fake::read(p + la::LIFE_PARAM_VALUE.offset(), 4);
        Some(i32::from_le_bytes([v[0], v[1], v[2], v[3]]))
    }

    /// The rest of the frame, after the mods' phase: each actor's update in play makes the writes published for it
    /// (the site actors.write, played here), seen at the next frame's poll.
    /// What the mods answer the game's query `name` ("isDead") for now, the table its site reads: each answered actor's
    /// key and answer. `None` for no such query.
    pub fn answers(&self, name: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
        let q = game_core::queries::Query::ALL.into_iter().find(|q| q.name() == name)?;
        let id = game_sites::rules::TableId::by_name(q.table_name())?;
        let entries: Vec<(u64, u32)> =
            game_sites::rules::with_published::<game_core::queries::AnswerTable, _>(id, |t| {
                t.map_or_else(Vec::new, |t| t.entries().iter().map(|e| (e.actor, e.value)).collect())
            });
        let mut out = serde_json::Map::new();
        for (actor, value) in entries {
            if let Some((key, _)) = self.actors.iter().find(|(_, a)| a.address == actor) {
                out.insert(key.clone(), serde_json::Value::Bool(value != 0));
            }
        }
        Some(out)
    }

    /// The damage rules the game was given now ("rules.life"), as text each, in their order.
    pub fn life_rules() -> Vec<String> {
        let Some(id) = game_sites::rules::TableId::by_name("rules.life") else { return Vec::new() };
        game_sites::rules::with_published::<game_core::rules::LifeTable, _>(id, |t| {
            t.map_or_else(Vec::new, |t| t.rules().iter().map(|r| format!("{r:?}")).collect())
        })
    }

    /// The tables the game was given at this frame's end that it had not before: counted (`game.rulesPublished`).
    fn count_published(&mut self) {
        let Some(id) = game_sites::rules::TableId::by_name("rules.life") else { return };
        let at = game_sites::rules::with_published::<game_core::rules::LifeTable, _>(id, |t| {
            t.map_or(0, |t| core::ptr::from_ref(t) as usize)
        });
        if at != 0 && at != self.life_table {
            self.rules_published += 1;
        }
        self.life_table = at;
    }

    pub fn after_phase(&mut self) {
        self.count_published();
        self.pick_up();
        self.texts_set();
        for (hash, v) in BOOL_SETS.with_borrow_mut(std::mem::take) {
            self.set_flag_hash(hash, &FlagValue::Bool(v));
        }
        for (hash, v) in ENUM_SETS.with_borrow_mut(std::mem::take) {
            self.set_flag_hash(hash, &FlagValue::Enum(v));
        }
        for (hash, d) in INT_ADDS.with_borrow_mut(std::mem::take) {
            if let Some(FlagValue::Int(now)) = self.flag_hash(hash) {
                self.set_flag_hash(hash, &FlagValue::Int(now.wrapping_add(d)));
            }
        }
        if matches!(self.mode, Mode::Play | Mode::Movie) {
            // (each actor's update makes the writes published for it: the site actors.write, played here)
            if self.link_here {
                // (his writes: an air peak reset (always a write of its own) made as the site makes it, his y into his
                //  life component and his fall start; his life and hits into his life component, which is then copied
                //  into his flags; the fake game takes no other write of his, which ages out, as one his update never
                //  took)
                let link = self.link;
                let reset = game_core::actors::WriteKinds::AIR_PEAK;
                game_core::actors::fake_writes(link, Some(reset), &mut |_| game_core::player::reset_air_peak_of(link));
                self.link_life_update();
                use game_core::layout::pose as lpose;
                host_sys::fake::write_u32(self.link + lpose::FRAME_FLAGS.offset(), 0);
                Self::materials_update(self.link);
                self.link_held = game_core::pose::fake_hold(self.link);
                if !self.link_held {
                    game_core::pose::fake_pose(self.link_skeleton);
                }
                self.anim_update(self.link, self.link_controller, true);
            }
            let actors: Vec<(String, Actor)> = self.actors.iter().filter(|(_, a)| a.here).cloned().collect();
            for (key, a) in actors {
                let mut made = Vec::new();
                game_core::actors::fake_writes(a.address, None, &mut |e| {
                    // (a sound whose event is no longer the live table's at its index is dropped, as at the site)
                    if !Self::sound_live(a.address, e) {
                        return false;
                    }
                    made.push(*e);
                    true
                });
                for e in made {
                    self.make_write(&key, &a, &e);
                }
                // (then the site actors.bind, at the entry of its frame: the binds and clears asked for it)
                game_core::attach::fake_binds(a.address, self.link_sp);
                // (and the site actors.material: the materials hidden or shown for it)
                Self::materials_update(a.address);
                // (its frame flags rebuilt, the site actors.hold right after: a held actor skips the rest of its
                // update, its skeleton too; else the site actors.pose as its skeleton makes its matrices)
                use game_core::layout::pose as lpose;
                let flags = lpose::FRAME_FLAGS.offset();
                host_sys::fake::write_u32(a.address + flags, 0);
                let held = game_core::pose::fake_hold(a.address);
                if !held {
                    game_core::pose::fake_pose(a.skeleton);
                }
                if !held {
                    self.anim_update(a.address, a.controller, false);
                }
                if let Some((_, x)) = self.actors.iter_mut().find(|(k, _)| *k == key) {
                    x.held = held;
                }
            }
        }
    }

    /// A frame of `dt` seconds, before the mods' phase: the clock moved on, and Link's update (while he plays).
    pub fn frame(&mut self, dt: f64) {
        self.frame += 1;
        // (at most an hour: a test's dt is checked by the caller's range)
        let ns = (dt.clamp(0.0, 3600.0) * 1e9).round();
        self.ns = self.ns.saturating_add(ns as i64);
        host_sys::fake::advance(ns as i64);
        if self.link_here && self.mode != Mode::Paused {
            game_core::player::seen(self.link);
            // (his update makes a block of his lock-on the mods hold, then the attention system's frame reads it)
            let components = read_u64(self.link + lp::COMPONENTS.offset());
            game_core::player::lock_on_link_update(&mut game_core::call::OwnThread, self.link, components);
            self.lock_on_frame(dt);
            // (and his action asks whether he rolls now, as each does that a roll may follow)
            game_core::roll::link_update(components);
            if self.link_roll.is_none()
                && let Some(yaw) = game_core::roll::fake_question(self.link, self.can_roll)
            {
                self.set_roll(Some(yaw));
            }
        }
        self.hearts_seen = self.link_life_param(Self::MAX_LIFE).and_then(Self::param);
        self.texts_open();
        // (a pickup made between frames is the game's update's: seen at this frame's poll once the items are watched;
        // before then, added after the mods' phase, as the watch starts at the first poll)
        if game_core::items::watching() {
            self.pick_up();
        }
        // (the rupees the pouch's add sent to the wallet since the last frame, up to the wallet's size when it has one)
        let adds = WALLET_ADDS.replace(0);
        if adds > 0 {
            let now = self.number(Self::RUPEES).unwrap_or(0);
            let max = self.number(Self::MAX_RUPEES).unwrap_or(i64::MAX);
            self.set_number(Self::RUPEES, now.saturating_add(adds).min(max));
        }
        // (the window runs while the game plays: in a load or an event (a map's arrival) it holds still, as the
        // game's does)
        if self.mode == Mode::Play {
            pick_up_window_frame(self.frame);
        }
        // (each actor's update, while the game plays: what the site `actors.update` records; Link is a GameActor too,
        // updated each frame he plays)
        if matches!(self.mode, Mode::Play | Mode::Movie) {
            if self.link_here {
                game_core::actors::fake_update(self.link);
                self.spawn_step();
            }
            for (_, a) in &self.actors {
                if a.here {
                    game_core::actors::fake_update(a.address);
                }
            }
        }
    }
}

// ---- animations: every actor has a controller of nine slots (the face the fifth) and a graph of states ----

/// The animation slots of a fake actor's controller.
const ANIM_SLOTS: u64 = 9;
/// The states every fake actor's graph has before a test gives it faces.
const BASE_STATES: [&str; 3] = ["Idle", "Walk", "Roll"];
/// A state the game plays on every fake actor though no record of its graph names it, as the `Wait` of some of the
/// game's characters.
const UNLISTED_STATE: &str = "Wait";

/// Where the animation controllers and their texts live: a region of their own, so that no other fake address moves.
const ANIM_BASE: u64 = 0x20_0000_0000;
/// The UI's screens, manager and methods (make_items), kept separate from the world's actor allocations.
const UI_BASE: u64 = 0x30_0000_0000;
/// Where the models' units, their class and its material setter live (make_materials): a region of their own too, so
/// the actors' addresses, and the order the actors' list first sees them in, are the same with them as without.
const MATERIALS_BASE: u64 = 0x40_0000_0000;
/// Where the damage registrar's fake function lives (`make_items`): a region of its own too.
const DAMAGE_BASE: u64 = 0x60_0000_0000;
/// Where Link's attention component, its class, the game's clear of its candidates and the candidates themselves
/// (`make_attention`, `World::lock_on`) live: a region of its own too.
const LOCK_ON_BASE: u64 = 0x70_0000_0000;
/// Where Link's action (his BSA component and its record, `World::set_roll`) lives: a region of its own too.
const ACTION_BASE: u64 = 0x80_0000_0000;
/// The lock-on invalid timer above which the game leaves Link's attention component out of its active receivers (its
/// threshold, about 1e-7).
const LOCK_ON_INVALID_ABOVE: f32 = 1.2e-7;

thread_local! {
    static ANIM_MEM: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `len` bytes of the animation region, 16 aligned, with a gap after.
fn anim_alloc(len: u64) -> u64 {
    let at = ANIM_MEM.get();
    ANIM_MEM.set(at + len.max(8).next_multiple_of(16) + 16);
    assert!(at + len < ANIM_BASE + 0x40_0000, "the fake game's animation region is used up");
    at
}

fn f32_at(at: u64) -> f32 {
    f32::from_le_bytes(host_sys::fake::read(at, 4).try_into().unwrap_or_default())
}

fn put_f32(at: u64, v: f32) {
    host_sys::fake::write(at, &v.to_le_bytes());
}

/// A text kept in the animation pool: its address.
fn anim_text(s: &str) -> u64 {
    let (at, end) = ANIM_POOL.get();
    let n = (s.len() as u64 + 8) & !7;
    assert!(at + n <= end, "the fake game's animation names are used up");
    host_sys::fake::write(at, s.as_bytes());
    host_sys::fake::write(at + s.len() as u64, &[0]);
    ANIM_POOL.set((at + n, end));
    at
}

/// The slot object of a controller's slot.
fn anim_slot(controller: u64, slot: u64) -> u64 {
    use game_core::layout::anim as la_;
    read_u64(read_u64(controller + la_::CONTROLLER_SLOTS.offset()) + slot * la_::SLOT_STRIDE)
}

/// The game's own play, as its central function runs it: the mods' rules and noting at the site, then the slot's state
/// (the name at the holder), its speed, its cross-fade. Whether it played.
fn central_play(actor: u64, controller: u64, holder: u64, slot: u32, blend: Option<f32>, rate: Option<f32>) -> bool {
    use game_core::layout::anim as la_;
    if u64::from(slot) >= ANIM_SLOTS {
        return false;
    }
    let Some((holder, blend)) = game_core::anim::fake_play(controller, holder, slot, blend, 0) else { return false };
    let text = read_u64(holder);
    let name = mem_text(text);
    let found = name == UNLISTED_STATE || game_core::anim::names(actor).is_some_and(|n| n.contains(&name));
    let object = anim_slot(controller, u64::from(slot));
    if !found {
        // (the direct path: the slot's state and name cleared)
        host_sys::fake::write_u64(object + la_::SLOT_NAME.offset(), 0);
        return false;
    }
    host_sys::fake::write_u64(object + la_::SLOT_NAME.offset(), text);
    if let Some(r) = rate {
        put_f32(object + la_::SLOT_RATE.offset(), r);
    }
    put_f32(object + la_::SLOT_BLEND.offset(), blend.unwrap_or(-1.0));
    PHASE.with_borrow_mut(|p| p.insert((controller, slot), 0.0));
    true
}

impl World {
    /// The game's animation functions, as fake functions at game-core's call boundary: the request that plays a state
    /// (as the game's own request record names it), the removal, and the variable setters (recorded).
    fn make_anim(&mut self) {
        use game_core::layout::anim as la_;
        PHASE.with_borrow_mut(HashMap::clear);
        VARS.with_borrow_mut(HashMap::clear);
        let pool = anim_alloc(0x1_0000);
        ANIM_POOL.set((pool, pool + 0x1_0000));
        for loc in [Location::anim_graph, Location::anim_graphParts] {
            locations::set(loc, anim_alloc(8));
        }
        let request = anim_alloc(8);
        host_sys::fake::add_function(request, |a| {
            let r = a[0];
            let (actor, text) = (read_u64(r), read_u64(r + 8));
            let slot = u32::from_le_bytes(host_sys::fake::read(r + 16, 4).try_into().unwrap_or_default());
            let (rate, blend) = (f32_at(r + 20), f32_at(r + 28));
            let skip = host_sys::fake::read(r + 32, 1)[0] != 0;
            let Some(controller) = game_core::anim::controller(actor) else { return CallResult::default() };
            let object = anim_slot(controller, u64::from(slot));
            if skip
                && read_u64(object + la_::SLOT_NAME.offset()) != 0
                && mem_text(read_u64(object + la_::SLOT_NAME.offset())) == mem_text(text)
            {
                return CallResult { x0: 1, ..Default::default() };
            }
            let ok = central_play(actor, controller, r + 8, slot, (blend >= 0.0).then_some(blend), Some(rate));
            CallResult { x0: u64::from(ok), ..Default::default() }
        });
        locations::set(Location::anim_request, request);
        let remove = anim_alloc(8);
        host_sys::fake::add_function(remove, |a| {
            let (controller, slot) = (a[0], a[1]);
            if slot >= ANIM_SLOTS {
                return CallResult::default();
            }
            host_sys::fake::write_u64(anim_slot(controller, slot) + la_::SLOT_NAME.offset(), 0);
            CallResult { x0: 1, ..Default::default() }
        });
        locations::set(Location::anim_remove, remove);
        for (loc, kind) in [(Location::anim_setInt, 0), (Location::anim_setFloat, 1), (Location::anim_setBool, 2)] {
            let at = anim_alloc(8);
            host_sys::fake::add_function(at, move |a| {
                // (the variables' record: x0 the variables, which hold their controller's address at +0)
                let (vars, name) = (a[0], mem_text(read_u64(a[1])));
                let controller = read_u64(vars);
                let value = match kind {
                    0 => serde_json::json!(a[2] as u32 as i32),
                    1 => serde_json::json!(0.0),
                    _ => serde_json::json!(a[2] & 1 != 0),
                };
                // (a variable the controller has: a name beginning "Var", of the kind the setter sets)
                let has = name.starts_with("Var")
                    && (kind != 1 || name.starts_with("VarF"))
                    && (kind != 0 || name.starts_with("VarI"));
                if has {
                    VARS.with_borrow_mut(|v| {
                        let list = v.entry(controller).or_default();
                        list.retain(|(n, _)| *n != name);
                        list.push((name, value));
                    });
                }
                CallResult { x0: u64::from(has), ..Default::default() }
            });
            locations::set(loc, at);
        }
    }

    /// A controller as the game keeps one (game_core::layout::anim): nine slots, a graph of the base states.
    fn make_controller(&mut self, components: u64) -> u64 {
        use game_core::layout::anim as la_;
        let (sequence, info, w) = (anim_alloc(0x100), anim_alloc(0x100), anim_alloc(0x400));
        let (records, list) = (anim_alloc(ANIM_SLOTS * la_::SLOT_STRIDE), anim_alloc(0x100));
        host_sys::fake::write_u64(components + la_::COMPONENTS_ANIMATION.offset(), sequence);
        host_sys::fake::write_u64(sequence + la_::COMPONENT_INFO.offset(), info);
        host_sys::fake::write_u64(info + la_::INFO_CONTROLLER.offset(), w);
        host_sys::fake::write_u32(info + la_::INFO_COUNT.offset(), 1);
        host_sys::fake::write_u64(info + la_::INFO_CONTROLLERS.offset(), list);
        host_sys::fake::write_u64(list, w);
        host_sys::fake::write_u32(w + la_::CONTROLLER_SLOT_COUNT.offset(), ANIM_SLOTS as u32);
        host_sys::fake::write_u64(w + la_::CONTROLLER_SLOTS.offset(), records);
        // (the variables record names its controller first: the fake setters read it)
        let vars = anim_alloc(0x100);
        host_sys::fake::write_u64(vars, w);
        host_sys::fake::write_u64(w + la_::CONTROLLER_VARIABLES.offset(), vars);
        for i in 0..ANIM_SLOTS {
            let object = anim_alloc(0x100);
            host_sys::fake::write_u64(records + i * la_::SLOT_STRIDE, object);
            put_f32(object + la_::SLOT_RATE.offset(), 1.0);
            put_f32(object + la_::SLOT_BLEND.offset(), -1.0);
        }
        self.anim_graph(w, &[]);
        w
    }

    /// A controller's graph: the base states and `more`, sorted as the game keeps them.
    fn anim_graph(&mut self, w: u64, more: &[String]) {
        use game_core::layout::anim as la_;
        let mut names: Vec<String> = BASE_STATES.iter().map(|s| (*s).to_owned()).chain(more.iter().cloned()).collect();
        names.sort();
        names.dedup();
        let (graph, blob, header, states) = (
            anim_alloc(0x100),
            anim_alloc(0x100),
            anim_alloc(0x100 + 0x40 * names.len() as u64),
            anim_alloc(192 * (names.len() as u64 + 1)),
        );
        host_sys::fake::write_u64(graph, Location::anim_graph.addr());
        host_sys::fake::write_u64(graph + la_::GRAPH_BLOB.offset(), blob);
        host_sys::fake::write_u64(blob + la_::BLOB_HEADER.offset(), header);
        host_sys::fake::write_u64(blob + la_::BLOB_STATES.offset(), states);
        host_sys::fake::write_u32(header + la_::HEADER_COUNT.offset(), names.len() as u32);
        host_sys::fake::write_u32(header + la_::HEADER_POOL.offset(), 0x100);
        let mut at = 0u32;
        for (i, n) in names.iter().enumerate() {
            host_sys::fake::write_u32(states + i as u64 * la_::STATE_STRIDE, at);
            host_sys::fake::write(header + 0x100 + u64::from(at), n.as_bytes());
            host_sys::fake::write(header + 0x100 + u64::from(at) + n.len() as u64, &[0]);
            at += n.len() as u32 + 1;
        }
        host_sys::fake::write_u64(w + la_::CONTROLLER_GRAPH.offset(), graph);
    }

    /// The controller of the actor of that key (Link's too: `Player` or an actor of that type).
    fn controller_of(&self, key: &str) -> Option<(u64, u64)> {
        let player = |a: &Actor| {
            let lc = self.life_of(a);
            lc != 0 && mem_text(read_u64(lc + la::LIFE_RESOURCE.offset()) + la::RESOURCE_NAME) == "Player"
        };
        match self.actor(key) {
            Some(a) if player(a) => Some((self.link, self.link_controller)),
            Some(a) => Some((a.address, a.controller)),
            None if key == "Player" => Some((self.link, self.link_controller)),
            None => None,
        }
    }

    /// Whether a write is no sound, or one whose event is still the actor's live table's at its index: the site's check
    /// before the game's play by name.
    fn sound_live(actor: u64, e: &game_core::actors::WriteEntry) -> bool {
        use game_core::actors::WriteKinds as K;
        e.what & K::SOUND.bits() == 0
            || game_core::sounds::live(actor, game_core::sounds::Key { text: e.sound, index: e.sound_index }).is_some()
    }

    /// `game.setSounds(key, keys)`: the actor's sound user, whose live table has these sound events, in this order
    /// (`actors.sounds` reads them, `actors.playSound` plays one: recorded in `actorWrites` as its `sound`).
    pub fn set_sounds(&mut self, key: &str, keys: &[String]) -> Result<(), String> {
        let Some(components) = self.actor(key).map(|a| a.components) else {
            return Err(format!("setSounds: no actor {key:?} (setActor first)"));
        };
        // (checked before the table is mapped: a refused call maps nothing)
        if !game_core::sounds::fake_keys_ok(keys) {
            return Err(format!(
                "setSounds: a key is 1 to {} bytes of printable ASCII with no space, and there are at most {}",
                game_core::sounds::KEY_MAX,
                game_core::sounds::KEYS_MAX
            ));
        }
        let at = self.alloc(game_core::sounds::fake_size(keys));
        if !game_core::sounds::fake_user(components, at, keys) {
            return Err("setSounds: the table could not be laid out".into());
        }
        Ok(())
    }

    /// `game.setFaces(key, names)`: the actor's graph gets these states too (the face animations among them).
    pub fn set_faces(&mut self, key: &str, names: &[String]) -> bool {
        let Some((_, w)) = self.controller_of(key) else { return false };
        self.anim_graph(w, names);
        true
    }

    /// `game.playAnimation(key, slot, name, blend)`: the game asks the actor's controller to play a state, as its own
    /// animation nodes do (the central play: the mods' rules and the `animated` event, then the slot's state).
    pub fn play_animation(&mut self, key: &str, slot: u32, name: &str, blend: Option<f32>) -> Option<bool> {
        let (actor, w) = self.controller_of(key)?;
        let holder = anim_text(name);
        let cell = anim_text("........");
        host_sys::fake::write_u64(cell, holder);
        Some(central_play(actor, w, cell, slot, blend, None))
    }

    /// `game.animation(key)`: each slot's state, speed, cross-fade and the time it has played (the sum of its speeds).
    pub fn animation(&self, key: &str) -> Option<J> {
        use game_core::layout::anim as la_;
        let (_, w) = self.controller_of(key)?;
        let slots: Vec<J> = (0..ANIM_SLOTS)
            .map(|i| {
                let object = anim_slot(w, i);
                let name = read_u64(object + la_::SLOT_NAME.offset());
                serde_json::json!({
                    "slot": i,
                    "name": (name != 0).then(|| mem_text(name)),
                    "rate": f32_at(object + la_::SLOT_RATE.offset()),
                    "blend": f32_at(object + la_::SLOT_BLEND.offset()),
                    "time": PHASE.with_borrow(|p| p.get(&(w, i as u32)).copied().unwrap_or(0.0)),
                })
            })
            .collect();
        let vars: serde_json::Map<String, J> =
            VARS.with_borrow(|v| v.get(&w).cloned().unwrap_or_default()).into_iter().collect();
        Some(serde_json::json!({ "slots": slots, "variables": vars }))
    }

    /// One actor's update of its animations, in the game's order: the asks made at its entry, the player's reset of its
    /// first slots' speeds, the controller's advance (the site `actors.animAdvance`, then the time stepped by each
    /// slot's speed).
    fn anim_update(&self, actor: u64, controller: u64, player: bool) {
        use game_core::layout::anim as la_;
        game_core::anim::fake_animate(actor, self.link_sp);
        if player {
            for i in 0..5 {
                let rate = anim_slot(controller, i) + la_::SLOT_RATE.offset();
                if f32_at(rate) >= 0.1 {
                    put_f32(rate, 1.0);
                }
            }
        }
        game_core::anim::fake_advance(controller);
        for i in 0..ANIM_SLOTS {
            let object = anim_slot(controller, i);
            if read_u64(object + la_::SLOT_NAME.offset()) != 0 {
                let r = f32_at(object + la_::SLOT_RATE.offset());
                PHASE.with_borrow_mut(|p| *p.entry((controller, i as u32)).or_insert(0.0) += r);
            }
        }
    }
}

/// A new occupant of Link's slot has no observation until its own update. It must neither take
/// the old player's trip nor supply a new request with a serial under the old observation.
#[test]
fn guarded_travel_needs_the_player_that_updated() {
    use game_core::travel::{Ask, TicketState, ask_age, ask_while_here, cancel_if_left, ticket_state};
    let _one = super::ONE_GAME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut world = World::new();
    world.set_map("field");
    world.set_child(true);
    world.set_mode(Mode::Play);
    world.set_link(true);
    let serial = world.link + la::SERIAL.offset();
    let first = game_core::player::actor_ref().expect("player in play").serial;
    let original = ask_age(true);
    host_sys::fake::write_u32(serial, first.wrapping_add(1));
    let request = Ask::Age { adult: true };
    assert_eq!(ask_while_here(request), None, "reused before submission");
    assert_eq!(ticket_state(original), TicketState::Waiting);
    world.seen();
    let trip = ask_while_here(request).expect("the replacement updated");
    assert_eq!(ticket_state(original), TicketState::Gone);
    cancel_if_left(trip);
    assert_eq!(ticket_state(trip), TicketState::Waiting);
    host_sys::fake::write_u32(serial, first.wrapping_add(2));
    world.seen();
    cancel_if_left(trip);
    assert_eq!(ticket_state(trip), TicketState::Gone, "reused while waiting on the same map");
}

#[cfg(test)]
mod sound_tests {
    use super::{ActorSpec, Mode, World};
    use game_core::actors::{ActorWrite, ActorsSink, WRITE_FRAMES, WRITES_MAX, WriteCounts, WriteTarget};
    use game_sites::MainThread;

    struct Quiet;
    impl ActorsSink for Quiet {}

    /// A fake game whose actors' list is watched: on drop (a check failed too) the watch is turned off, which empties
    /// the process's list, so no later game sees this one's actor.
    struct Game {
        w: World,
        main: MainThread,
    }

    impl Drop for Game {
        fn drop(&mut self) {
            game_core::actors::watch(&self.main, false);
        }
    }

    impl Game {
        /// Writes made and dropped since the start, once the queue has reaped what the last update finished.
        fn counts(&self) -> WriteCounts {
            game_core::actors::writes(&self.main, &[]);
            game_core::actors::writes_counts(&self.main)
        }
    }

    /// The fake game in play with one listed actor whose table has the key `Old`, and a sound of it queued (published
    /// for the actor's next update) through the actors' write queue, as `playSound` queues it.
    fn queued() -> Game {
        let main = MainThread::for_tests();
        // (an earlier game's writes still waiting aged out first: the queue is the process's)
        for _ in 0..=WRITE_FRAMES {
            game_core::actors::writes(&main, &[]);
        }
        assert_eq!(game_core::actors::writes_room(&main), WRITES_MAX, "an empty queue");
        let mut g = Game { w: World::new(), main };
        g.w.set_mode(Mode::Play);
        g.w.set_actor("stale", &ActorSpec { file: Some("Npc_Stale".into()), ..ActorSpec::default() });
        g.w.set_sounds("stale", &["Old".to_owned()]).expect("a table");
        let a = g.w.actor("stale").expect("placed").address;
        game_core::actors::watch(&g.main, true);
        for frame in 0..3 {
            g.w.frame(1.0 / 60.0);
            game_core::actors::poll(&g.main, &mut Quiet, frame);
        }
        let h = game_core::actors::by_address(&g.main, a, 0).expect("listed").handle;
        let k = game_core::sounds::key(a, "Old").expect("its key");
        let sound = ActorWrite { sound: Some(k), ..ActorWrite::new(WriteTarget::Listed(h)) };
        assert_eq!(game_core::actors::writes(&g.main, &[sound]), 1, "queued");
        assert!(g.w.actor_writes.is_empty(), "not made before the actor's update");
        g
    }

    /// The sounds the fake game recorded made for the actor `stale`.
    fn made(w: &World) -> Vec<String> {
        let of = |r: &serde_json::Value| (r["key"] == "stale").then(|| r["sound"].as_str().unwrap_or("").to_owned());
        w.actor_writes.iter().filter_map(of).collect()
    }

    /// Through the fake game's update (the site `actors.write` as it plays it): a sound queued for one table is made
    /// at the actor's update; queued for one and updated after `setSounds` laid out another, it is dropped and nothing
    /// is recorded, as the site drops it. A refused `setSounds` maps nothing.
    #[test]
    fn a_sound_of_a_table_since_replaced_is_dropped_and_a_refused_table_maps_nothing() {
        // (the actors' list and queue are the process's: one game at a time)
        let _one = super::super::ONE_GAME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut g = queued();
        let before = g.counts();
        g.w.after_phase();
        let after = g.counts();
        assert_eq!(made(&g.w), ["Old"], "made at the update, the table unchanged");
        assert_eq!((after.made - before.made, after.dropped - before.dropped), (1, 0), "its ticket made");
        drop(g);

        let mut g = queued();
        g.w.set_sounds("stale", &["Old".to_owned()]).expect("another table");
        let before = g.counts();
        g.w.after_phase();
        let after = g.counts();
        assert_eq!(made(&g.w), Vec::<String>::new(), "the same key, another table's event: nothing recorded");
        assert_eq!((after.made - before.made, after.dropped - before.dropped), (0, 1), "its ticket dropped");

        let next = g.w.next;
        assert!(g.w.set_sounds("stale", &["with space".to_owned()]).is_err());
        assert!(g.w.set_sounds("stale", &vec!["A".to_owned(); game_core::sounds::KEYS_MAX as usize + 1]).is_err());
        assert_eq!(g.w.next, next, "nothing mapped for a refused table");
    }
}
