//! The services that read the game (services_game.c): `game.state`, `game.flags.get`/`has`/`placement`, `player.state`
//! and the numbers mods give it (`player.provideStat`); and the
//! game's moments (game_events.c, text_shown.c): `game.mapLoading`, `mapLoaded`, `saveWriting`, `flagChanged`,
//! `paused`, `songPlayed`, `flagsChanged` and the filter `game.textShown`, polled once a frame while a mod listens; and
//! the content flags bound to the songs (`content.flag`'s `bind: "ocarina.sung"`), handed to the game side as they change.
//!
//! Every read is bounded (game-core's), made on the main thread at the acquire phase, and carries the frame it was made in.
//! With no listener every watch is off and nothing of the game is read.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use game_sites::MainThread;

use crate::bindings::{
    ActorInfo, Age, AgeSwitchOptions, AttentionScoringOptions, EventId, FilterId, FlagChange, FlagsChange, Gait,
    GameApi, GameFlagKind, GameFlagsApi, GameMode, GamePaused, GameState, MagicMeter, MapLoaded, MapLoading,
    Permission, PlayerApi, PlayerAttention, PlayerChanges, PlayerSpeeds, PlayerStat, PlayerState, PositionOptions,
    SaveWriting, Song, SongPlayed, SongSource, SpeedRateOptions, TextShown, Vec3,
};
use crate::call::{CallCx, ModId, Promise};
use crate::error::{ApiError, ApiResult, ErrorClass};
use crate::journal::LiveKey;
use crate::script::ScriptHost;
use crate::value::{CallbackId, FromValue, Handle, Json, ToValue, Value};

use super::Services;

/// A watched flag's name, at most this many bytes (`FLAG_NAME`).
pub const FLAG_NAME: usize = 256;

/// The names a `flagsChanged` list holds at most: as many as the game watches, all mods together.
pub const FLAGS_LIST: usize = game_core::watch::FLAGS_MAX;

/// The game's moments' state between frames.
#[derive(Default)]
pub(crate) struct GameEvents {
    /// The flags watched, by name and hash, in the order the listeners named them, and whether a `flagChanged` listener
    /// names it (one told by `flagsChanged` alone is not fired one by one).
    names: Rc<Vec<(String, u32, bool)>>,
    /// The watched events' subscriptions `names` was made from (`flagChanged`'s, then `flagsChanged`'s): made again
    /// only when they change, not each frame (a list of a thousand names).
    watch_subs: Vec<(ModId, Option<Value>)>,
    told_full: bool,
    /// The pause as the last frame saw it: `None` with no baseline (nothing listened).
    paused_seen: Option<(bool, bool)>,
    /// The texts' sites are on.
    texts_on: bool,
    /// The flags bound to `"ocarina.sung"` as last handed to the game side.
    song_binds: Vec<u32>,
    /// The map and working save in which accepted previews are being observed.
    songbook: Option<(String, u32)>,
}

/// Placements' flags `game.flags.placement` keeps where it found, at most (a read after the first is one entry).
const PLACEMENT_CURSORS: usize = 64;

/// The numbers the mods give (`player.provideStat`): each mod's, in the order given, the last the one used.
#[derive(Default)]
pub(crate) struct Provided {
    heart_containers: Vec<(ModId, Option<i32>, LiveKey)>,
    /// Where each placement's flag was found (`game.flags.placement`), the latest read last.
    cursors: Vec<(u64, game_core::flags::Bool64Cursor)>,
}

impl Provided {
    /// The count the game side uses: the last given.
    fn publish(&self) {
        game_core::travel::set_heart_containers_taken(self.heart_containers.last().and_then(|(_, v, _)| *v));
    }
}

/// The game's hash of a flag's name.
#[must_use]
pub fn flag_hash(name: &str) -> u32 {
    game_core::flags::hash(name.as_bytes())
}

/// A flag's name as a mod gives it to `game.flags` and `flagChanged`: a game name as it is, or one of a mod's content
/// flags by its id, as the runtime takes a mod's content (`":Seen"` the calling mod's own, `"owner/name:Seen"` another
/// mod's), as its game name: the mod's word, a dot and the id, as `content.flag` names it ([`content::plan::word`]).
/// `None`: a name with a `:` that names no flag (no id after it, an id that is not a declaration's, no mod for `":id"`).
#[must_use]
pub fn flag_name<'a>(caller: &ModId, name: &'a str) -> Option<Cow<'a, str>> {
    let Some((owner, id)) = name.split_once(':') else { return Some(Cow::Borrowed(name)) };
    // (a mod's tests run as "tests:<id>", for that mod: its ":id" is the mod's, as `script::testing` names it)
    let caller = caller.as_str().strip_prefix("tests:").unwrap_or(caller.as_str());
    let owner = if owner.is_empty() { caller } else { owner };
    (!owner.is_empty() && content::plan::id_ok(id)).then(|| Cow::Owned(format!("{}.{id}", content::plan::word(owner))))
}

/// The `UnknownNameError` of a name with a `:` that names no content flag.
fn no_flag(name: &str) -> ApiError {
    ApiError::new(
        ErrorClass::UnknownName,
        format!(
            "no flag named {name:?} in this game build (\":id\" names one of your mod's content flags, \"<mod>:id\" \
             another mod's)"
        ),
    )
}

/// A flag a watched event's listener names (`on()` of `event`), checked: 1 to [`FLAG_NAME`] bytes, as given and as its
/// game name ([`flag_name`]), and one this build has once the game's flags exist (`UnknownNameError` otherwise). Its game
/// name and hash.
fn watched_name<'a>(id: &ModId, given: &'a str, event: &str) -> ApiResult<(Cow<'a, str>, u32)> {
    let long = |n: &str| {
        ApiError::argument(format!(
            "longshot/game {event}.on(): a flag's name is 1 to {FLAG_NAME} bytes (this one is {})",
            n.len()
        ))
    };
    if given.is_empty() || given.len() > FLAG_NAME {
        return Err(long(given));
    }
    let Some(name) = flag_name(id, given) else {
        return Err(ApiError::unknown_name("flags", given));
    };
    if name.is_empty() || name.len() > FLAG_NAME {
        return Err(long(&name));
    }
    let h = flag_hash(&name);
    // (the game's flags not made yet: not known, taken)
    if let Ok(None) = flag_value(h) {
        return Err(ApiError::unknown_name("flags", &name));
    }
    Ok((name, h))
}

/// A filter record with its field `name` set to `v`, its other fields as they are.
fn with_field(filter: &Value, name: &str, v: Value) -> Value {
    match filter {
        Value::Record(f) => {
            Value::Record(f.iter().map(|(k, x)| (k.clone(), if k == name { v.clone() } else { x.clone() })).collect())
        }
        _ => Value::Record(vec![(name.to_owned(), v)]),
    }
}

/// A filter record with its field `name` set to `v`, added when it has none.
fn with_field_added(filter: &Value, name: &str, v: Value) -> Value {
    let mut out = with_field(filter, name, v.clone());
    if let Value::Record(f) = &mut out
        && !f.iter().any(|(k, _)| k == name)
    {
        f.push((name.to_owned(), v));
    }
    out
}

/// Longshot's flag list's names that `game.flags.get` reads (switches, counters, enums), sorted: made by the build
/// from `game/modapi/flag-names.tsv`.
static FLAG_LIST: &str = include_str!(concat!(env!("OUT_DIR"), "/flag_names.txt"));

/// A prefix's bytes, at most (`FlagsFilter.prefix`).
pub const FLAG_PREFIX: usize = 63;

/// The names of Longshot's flag list beginning with `prefix` (`FlagsFilter.prefix`): 1 to [`FLAGS_LIST`] of them,
/// else an ArgumentError saying why.
fn prefixed_names(prefix: &str) -> ApiResult<Vec<&'static str>> {
    if prefix.is_empty() || prefix.len() > FLAG_PREFIX {
        return Err(ApiError::argument(format!(
            "longshot/game flagsChanged.on(): a prefix is 1 to {FLAG_PREFIX} bytes (this one is {})",
            prefix.len()
        )));
    }
    // (sorted: the names beginning with it are together, from the first not before it)
    let all: Vec<&'static str> = FLAG_LIST.lines().collect();
    let from = all.partition_point(|n| *n < prefix);
    let names: Vec<&'static str> = all[from..].iter().take_while(|n| n.starts_with(prefix)).copied().collect();
    if names.is_empty() {
        let shown: String = prefix.chars().take(40).collect();
        return Err(ApiError::argument(format!(
            "longshot/game flagsChanged.on(): no flag of Longshot's name list begins with {shown:?} (a name holding a \
             number of the game's files, a chest's IsTreasureBoxOpen.<id>, is not in it: list those in `flags`)"
        )));
    }
    if names.len() > FLAGS_LIST {
        return Err(ApiError::argument(format!(
            "longshot/game flagsChanged.on(): {} flags begin with {prefix:?}, {FLAGS_LIST} at most",
            names.len()
        )));
    }
    Ok(names)
}

/// The flags a watched event's filter names, by game name: `flagChanged`'s `flag`, or `flagsChanged`'s `flags` (a list
/// as `on()` reads it, JSON as the service keeps it).
fn filter_names(f: &Value) -> Vec<&str> {
    if let Some(Value::String(n)) = f.field("flag") {
        return vec![n.as_str()];
    }
    match f.field("flags") {
        Some(Value::List(l)) => {
            l.iter().filter_map(|v| if let Value::String(s) = v { Some(s.as_str()) } else { None }).collect()
        }
        Some(Value::Json(j)) => j
            .as_tree()
            .and_then(serde_json::Value::as_array)
            .map(|a| a.iter().filter_map(serde_json::Value::as_str).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The distinct flags the watched events' listeners name, by hash, all mods and both events together: those whose mod
/// holds `state.read`, as `game_events_step` watches them. A listener whose permission was taken back holds no room;
/// given back, its flags are watched again as far as the game's watch goes (past it, the first are, told in the log).
fn watched_hashes(s: &Services, watched: &[(ModId, Option<Value>)]) -> HashSet<u32> {
    watched
        .iter()
        .filter(|(id, _)| s.holds_p(id, Permission::StateRead))
        .filter_map(|(_, f)| f.as_ref())
        .flat_map(filter_names)
        .map(flag_hash)
        .collect()
}

/// The flags the watched events' listeners name (`subs`, flagChanged's first `n_singles`, then flagsChanged's): each
/// name once, its hash and whether a flagChanged listener names it; the hashes for the game's watch, each once; and
/// whether some were left out. The game watches FLAGS_MAX hashes, as `on()` counts them: another name of a hash
/// watched already takes no more room, so every flag `on()` let in is watched, but once a permission given back put the
/// watch over full (`on()` lets a flag watched already in then): the first in the mods' order are, the rest told.
fn watch_list(subs: &[(ModId, Option<Value>)], n_singles: usize) -> (Vec<(String, u32, bool)>, Vec<u32>, bool) {
    let mut names: Vec<(String, u32, bool)> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::new();
    let mut hashes: Vec<u32> = Vec::new();
    let mut seen = HashSet::new();
    let mut full = false;
    for (i, (_, f)) in subs.iter().enumerate() {
        let one = i < n_singles;
        for n in f.as_ref().map(filter_names).unwrap_or_default() {
            if let Some(&k) = at.get(n) {
                names[k].2 |= one;
                continue;
            }
            let h = flag_hash(n);
            if n.len() > FLAG_NAME || (!seen.contains(&h) && hashes.len() == game_core::watch::FLAGS_MAX) {
                full = true;
                continue;
            }
            if seen.insert(h) {
                hashes.push(h);
            }
            at.insert(n, names.len());
            names.push((n.to_owned(), h, one));
        }
    }
    (names, hashes, full)
}

/// The `UnknownNameError` of `evaluate` and the enums' reads when the game's flag list cannot be read.
fn no_game_data_list() -> ApiError {
    ApiError::new(
        ErrorClass::UnknownName,
        "the game's GameDataList could not be read: no BoolExp, Enum or EnumArray flag is known",
    )
}

/// The `UnknownNameError` of a name that is no Enum flag.
fn no_enum(name: &str) -> ApiError {
    ApiError::new(ErrorClass::UnknownName, format!("no Enum flag named {name:?} in this game (its GameDataList)"))
}

/// The hash of the save caption's place, `game.state().savedPlace`'s flag.
static CAPTION_PLACE: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| flag_hash("CaptionData.LocationName"));

/// A number flag of that name: `Ok(Some)` its value, `Ok(None)` none, `Err` the game's flags are not made yet.
fn flag_value(hash: u32) -> Result<Option<i64>, ()> {
    game_core::watch::flag_value(hash).map_err(|_| ())
}

fn vec3(v: [f32; 3]) -> Vec3 {
    Vec3 { x: f64::from(v[0]), y: f64::from(v[1]), z: f64::from(v[2]) }
}

impl Services {
    /// The game's mode as the API names it: a mod's pause makes play read paused.
    #[must_use]
    pub fn game_mode(&self) -> GameMode {
        let Some(s) = game_core::state::read() else { return GameMode::Title };
        match s.mode {
            game_core::state::Mode::Loading => GameMode::Loading,
            game_core::state::Mode::Play if self.pause_held() => GameMode::Paused,
            game_core::state::Mode::Play => GameMode::Play,
            game_core::state::Mode::Paused => GameMode::Paused,
            game_core::state::Mode::Movie => GameMode::Movie,
            game_core::state::Mode::Title => GameMode::Title,
        }
    }

    /// The frame being run (the acquire phase's number).
    #[must_use]
    pub fn frame_no(&self) -> i64 {
        i64::try_from(self.frame_no.get()).unwrap_or(i64::MAX)
    }

    /// `on()` of `game.flagChanged` checked by the service (the script's host asks before it keeps the listener): a
    /// name too long or empty, one this build lacks, or one flag more than the game watches, all mods together. A flag
    /// named by its id (`":Seen"`, [`flag_name`]) is kept as its game name: `Some` is the filter the host keeps in place
    /// of the one given, so the event's flag (its game name) matches it.
    pub fn flag_watch_refused(
        &self,
        id: &ModId,
        filter: &Value,
        watched: &[(ModId, Option<Value>)],
    ) -> ApiResult<Option<Value>> {
        let Some(Value::String(given)) = filter.field("flag") else { return Ok(None) };
        let (name, h) = watched_name(id, given, "flagChanged")?;
        let kept = match &name {
            Cow::Borrowed(_) => None,
            Cow::Owned(n) => Some(with_field(filter, "flag", Value::String(n.clone()))),
        };
        let distinct = watched_hashes(self, watched);
        if !distinct.contains(&h) && distinct.len() >= game_core::watch::FLAGS_MAX {
            return Err(ApiError::limit(format!(
                "longshot/game flagChanged.on(): {} flags are watched already, all mods together",
                game_core::watch::FLAGS_MAX
            )));
        }
        Ok(kept)
    }

    /// `on()` of `game.flagsChanged` checked by the service, as [`Self::flag_watch_refused`] checks `flagChanged`'s:
    /// a list of 1 to [`FLAGS_LIST`] names, each as `flagChanged`'s is, and the flags it adds within the game's watch,
    /// all mods and both events together. `Some` always: the filter kept in place of the one given, its list by game
    /// names, each once, in the order given, as one JSON value (a subscription's filter is read each frame: one copy
    /// of a reference, not of a thousand names).
    pub fn flags_watch_refused(
        &self,
        id: &ModId,
        filter: &Value,
        watched: &[(ModId, Option<Value>)],
    ) -> ApiResult<Option<Value>> {
        let not_a_list = || ApiError::argument("longshot/game flagsChanged.on(): its flags are a list of flags' names");
        let given: Vec<&str> = match filter.field("flags") {
            None => Vec::new(),
            Some(Value::List(l)) => l
                .iter()
                .map(|g| if let Value::String(g) = g { Ok(g.as_str()) } else { Err(not_a_list()) })
                .collect::<ApiResult<_>>()?,
            Some(_) => return Err(not_a_list()),
        };
        let prefixed = match filter.field("prefix") {
            None => Vec::new(),
            Some(Value::String(p)) => prefixed_names(p)?,
            Some(_) => return Err(ApiError::argument("longshot/game flagsChanged.on(): its prefix is a string")),
        };
        if filter.field("flags").is_none() && filter.field("prefix").is_none() {
            return Ok(None);
        }
        if given.len() + prefixed.len() > FLAGS_LIST || (filter.field("flags").is_some() && given.is_empty()) {
            return Err(ApiError::argument(format!(
                "longshot/game flagsChanged.on(): a list names 1 to {FLAGS_LIST} flags, its prefix's with it (this \
                 one {})",
                given.len() + prefixed.len()
            )));
        }
        let mut names: Vec<serde_json::Value> = Vec::with_capacity(given.len() + prefixed.len());
        let mut seen = HashSet::new();
        let mut hashes = HashSet::new();
        for g in given {
            let (name, h) = watched_name(id, g, "flagsChanged")?;
            if seen.insert(name.clone().into_owned()) {
                hashes.insert(h);
                names.push(serde_json::Value::String(name.into_owned()));
            }
        }
        // (the name list's flags this game has: one it lacks is left out, not refused, as the list is another
        // build's)
        for n in prefixed {
            let h = flag_hash(n);
            if matches!(flag_value(h), Ok(None)) {
                continue;
            }
            if seen.insert(n.to_owned()) {
                hashes.insert(h);
                names.push(serde_json::Value::String(n.to_owned()));
            }
        }
        let distinct = watched_hashes(self, watched);
        let added = hashes.iter().filter(|h| !distinct.contains(h)).count();
        // (a list adding none takes no more room, as flagChanged's one flag watched already: the watch can be over
        // full once a permission given back counts its listeners again)
        if added > 0 && distinct.len() + added > game_core::watch::FLAGS_MAX {
            return Err(ApiError::limit(format!(
                "longshot/game flagsChanged.on(): {} flags are watched already, all mods together, and the list adds \
                 {added}: {} at most",
                distinct.len(),
                game_core::watch::FLAGS_MAX
            )));
        }
        let list = Json::tree(serde_json::Value::Array(names))?;
        Ok(Some(with_field_added(filter, "flags", Value::Json(list))))
    }

    /// A map load's start or end, as the watch saw it: the event fired.
    pub(crate) fn map_event(
        &mut self,
        main: &MainThread,
        scripts: &mut dyn ScriptHost,
        e: game_core::watch::MapEvent,
        frame: i64,
    ) {
        self.map_hold_event(matches!(e, game_core::watch::MapEvent::Loaded { .. }));
        let (id, payload) = match e {
            game_core::watch::MapEvent::Loading { from } => {
                (EventId::GameMapLoading, MapLoading { frame, from: (!from.is_empty()).then_some(from) }.to_value())
            }
            game_core::watch::MapEvent::Loaded { map, from } => {
                (EventId::GameMapLoaded, MapLoaded { frame, map, from: (!from.is_empty()).then_some(from) }.to_value())
            }
        };
        scripts.fire(main, self, id as u16, &payload, None);
    }

    /// The game's moments of this frame (after `dev.reloading` and `stopping`): the watches set from the
    /// running mods' listeners, then polled, and what they saw fired in order.
    pub(crate) fn game_events_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        // (the GameDataList read off the frame, once, so a mod's first `flags.evaluate` does not wait for it)
        super::flag_exps::warm();
        // (a listener looked for first, with no list made: most frames no mod listens to most of them)
        let listens = |s: &Services, ev: EventId| -> Vec<(ModId, Option<Value>)> {
            if !scripts.listened(ev as u16) {
                return Vec::new();
            }
            scripts_subs(&*scripts, ev).into_iter().filter(|(id, _)| s.holds_p(id, Permission::StateRead)).collect()
        };
        let maps =
            !listens(self, EventId::GameMapLoading).is_empty() || !listens(self, EventId::GameMapLoaded).is_empty();
        // (and while a map's hold is open, for the end of its load)
        let maps = (maps || self.map_hold_open()) && self.feature_by_name("game.mapLoading");
        let saves = !listens(self, EventId::GameSaveWriting).is_empty() && self.feature_by_name("game.saveWriting");
        let pauses = !listens(self, EventId::GamePaused).is_empty();
        let songs = !listens(self, EventId::GameSongPlayed).is_empty() && self.feature_by_name("game.songPlayed");
        if songs != game_core::ocarina::watch_on() {
            game_core::ocarina::watch(songs);
        }
        // (the running mods' flags bound to the songs: set by the game side as each is recognised, before its flow goes
        // on; handed over when they change)
        let binds = self.content_binds("ocarina.sung");
        if binds != self.game_events.borrow().song_binds {
            game_core::ocarina::binds(&binds);
            self.game_events.borrow_mut().song_binds = binds;
        }
        // (the flags watched: those flagChanged's listeners name, then flagsChanged's lists'; made again only when the
        // subscriptions change, a list's filter being one reference to its names)
        let singles = listens(self, EventId::GameFlagChanged);
        let n_singles = singles.len();
        let mut subs = singles;
        subs.extend(listens(self, EventId::GameFlagsChanged));
        let lists = subs.len() > n_singles;
        let remade = self.game_events.borrow().watch_subs != subs;
        if remade {
            let (names, hashes, full) = watch_list(&subs, n_singles);
            game_core::watch::flags_set(main, &hashes);
            let mut ev = self.game_events.borrow_mut();
            // (told once each time the listeners go past the watch: a permission given back can do it again)
            if !full {
                ev.told_full = false;
            } else if !ev.told_full {
                ev.told_full = true;
                host_sys::log::warn(&format!(
                    "script runtime: more than {} flags named by flagChanged and flagsChanged listeners: the first {} \
                     are watched",
                    game_core::watch::FLAGS_MAX,
                    game_core::watch::FLAGS_MAX
                ));
            }
            ev.names = Rc::new(names);
            ev.watch_subs = subs;
        } else if subs.is_empty() && game_core::watch::flags_count(main) > 0 {
            game_core::watch::flags_set(main, &[]);
        }
        let names = Rc::clone(&self.game_events.borrow().names);
        if maps != game_core::watch::maps_on(main) {
            game_core::watch::maps(main, maps);
        }
        if saves != game_core::watch::saves_on() {
            game_core::watch::saves(saves);
        }
        let frame = self.frame_no();
        if maps {
            for e in game_core::watch::maps_poll(main) {
                self.map_event(main, scripts, e, frame);
            }
        }
        // (a load that ended with no map is told by no event: its holds end with it)
        if !game_core::watch::maps_loading(main) {
            self.map_hold_no_map();
        }
        if saves {
            // (each request its own event: two in a frame, two)
            for _ in 0..game_core::watch::saves_take() {
                scripts.fire(main, self, EventId::GameSaveWriting as u16, &SaveWriting { frame }.to_value(), None);
            }
        }
        let changes = if names.is_empty() { Vec::new() } else { game_core::watch::flags_poll(main) };
        for c in changes.iter().filter(|_| n_singles > 0) {
            // (a payload names the flag as its listener did: two names of one hash are each told)
            for (name, _, _) in names.iter().filter(|&&(_, h, one)| one && h == c.hash) {
                let p = FlagChange { frame, flag: name.clone(), value: c.value, previous: c.previous };
                scripts.fire(main, self, EventId::GameFlagChanged as u16, &p.to_value(), None);
            }
        }
        if pauses {
            let game = game_core::pause::types().is_some_and(|held| held & game_core::pause::MENU_TYPES != 0);
            let by_mod = self.pause_held();
            let was = self.game_events.borrow().paused_seen;
            if let Some((g, m)) = was
                && (g != game || m != by_mod)
            {
                let p = GamePaused { frame, paused: game || by_mod, game, r#mod: by_mod };
                scripts.fire(main, self, EventId::GamePaused as u16, &p.to_value(), None);
            }
            self.game_events.borrow_mut().paused_seen = Some((game, by_mod));
        } else {
            // (no listener: nothing read; the next listener's first frame is a baseline)
            self.game_events.borrow_mut().paused_seen = None;
        }
        if songs {
            for s in game_core::ocarina::take() {
                let Some(&song) = Song::ALL.get(usize::from(s.song)) else { continue };
                // (SongSource's order: buttons, microphone)
                let source = SongSource::ALL[usize::from(s.sung)];
                let p = SongPlayed { frame, song, source };
                scripts.fire(main, self, EventId::GameSongPlayed as u16, &p.to_value(), None);
            }
        }
        if lists && !changes.is_empty() {
            // (each listener its own payload: the changes of its list, in its order, by the names it kept)
            let by_hash: HashMap<u32, (i64, i64)> = changes.iter().map(|c| (c.hash, (c.value, c.previous))).collect();
            let mut each = |f: Option<&Value>| -> Option<Value> {
                let changes: Vec<FlagChange> = filter_names(f?)
                    .into_iter()
                    .filter_map(|n| {
                        let &(value, previous) = by_hash.get(&flag_hash(n))?;
                        Some(FlagChange { frame, flag: n.to_owned(), value, previous })
                    })
                    .collect();
                (!changes.is_empty()).then(|| FlagsChange { frame, changes }.to_value())
            };
            scripts.fire_each(main, self, EventId::GameFlagsChanged as u16, &mut each);
        }
    }

    /// `game.textShown`: while a running mod filters it, each text a message box opened since is made a draft (its
    /// tags as content's text names them), run through the filters in load order, and a changed text handed back to
    /// the game; a cancel shows an empty text.
    pub(crate) fn text_shown_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        let want = !self.running.get_mut().is_empty()
            && scripts.filter_subscribed(FilterId::GameTextShown as u16) > 0
            && game_core::texts::features() & game_core::texts::ON != 0
            && self.feature_by_name("game.textShown");
        let on = self.game_events.get_mut().texts_on;
        if want != on {
            game_core::texts::watch(main, want);
            self.game_events.get_mut().texts_on = want;
        }
        if !want {
            return;
        }
        let tags = content::text::Tags::game();
        while let Some(seen) = game_core::texts::take(main) {
            let tagged = content::text::tags::tagged_text(&seen.text, content::text::Encoding::Utf8, tags);
            let draft = TextShown {
                frame: self.frame_no(),
                file: seen.file.clone(),
                label: seen.label.clone(),
                text: tagged.clone(),
            };
            let len = u32::try_from(seen.text.len()).unwrap_or(u32::MAX);
            let Some(out) = scripts.filter(main, self, FilterId::GameTextShown as u16, draft.to_value()) else {
                game_core::texts::replace(main, seen.hash, len, b"");
                continue;
            };
            let Ok(d) = TextShown::from_value(&out, "the draft") else { continue };
            if d.text == tagged {
                continue;
            }
            match content::text::tags::encode(content::text::Encoding::Utf8, &d.text, tags) {
                Err(e) => host_sys::log::warn(&format!(
                    "game.textShown: the text of {}:{} is shown as the game has it: its tags do not read ({e})",
                    seen.file, seen.label
                )),
                Ok(mut bytes) => {
                    bytes.pop(); // (its terminator)
                    if bytes.len() >= game_core::texts::TEXT_MAX {
                        host_sys::log::warn(&format!(
                            "game.textShown: the text of {}:{} is shown as the game has it: the filters made it {} bytes, past {}",
                            seen.file,
                            seen.label,
                            bytes.len(),
                            game_core::texts::TEXT_MAX - 1
                        ));
                    } else if !game_core::texts::replace(main, seen.hash, len, &bytes) {
                        host_sys::log::warn(&format!(
                            "game.textShown: the text of {}:{} is shown as the game has it: {} changed texts wait already",
                            seen.file,
                            seen.label,
                            game_core::texts::POOL
                        ));
                    }
                }
            }
        }
        game_core::texts::frame(main);
    }

    /// Whether the feature of that schema name is in this build.
    pub fn feature_by_name(&self, name: &str) -> bool {
        crate::bindings::Feature::by_name(name).is_some_and(|f| self.feature(f))
    }
}

/// The live subscriptions of an event, from the script host.
fn scripts_subs(scripts: &dyn ScriptHost, ev: EventId) -> Vec<(ModId, Option<Value>)> {
    scripts.subscriptions(ev as u16)
}

impl Services {
    /// Whether a listener of `ev` would be told it: one the fire delivers to, its mod holding `permission` (or its
    /// test's setup holding it: [`Services::delivers`]); the fire skips the others, so a watch kept for them reads for
    /// no one, and loses what it saw.
    pub(crate) fn heard(&self, scripts: &dyn ScriptHost, ev: EventId, permission: crate::bindings::Permission) -> bool {
        scripts.listened(ev as u16) && scripts_subs(scripts, ev).iter().any(|(id, _)| self.delivers(id, permission))
    }

    /// One notification per accepted Songbook action. No calls into scripts from a menu thread.
    pub(crate) fn songbook_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        let event = EventId::GameSongbookPreview;
        let listen = self.heard(scripts, event, Permission::StateRead) && self.feature_by_name("game.songbookPreview");
        if !listen && self.game_events.get_mut().songbook.is_none() {
            return;
        }
        use game_core::state::Mode;
        let now = if listen {
            game_core::state::read()
                .filter(|s| s.loading == Some(false) && !matches!(s.mode, Mode::Title | Mode::Loading))
                .and_then(|s| s.map)
                .filter(|m| !m.is_empty() && m.is_ascii())
                .map(|m| (m, self.storage.get_mut().save_serial()))
        } else {
            None
        };
        let last = &mut self.game_events.get_mut().songbook;
        if *last != now {
            game_core::songbook::reset(now.is_some());
            *last = now;
            return;
        }
        if now.is_none() {
            return;
        }
        let frame = self.frame_no();
        for start in game_core::songbook::take() {
            let Some(&song) = Song::ALL.get(usize::from(start.song)) else { continue };
            let payload = crate::bindings::SongbookPreview { frame, song, activation: start.activation };
            scripts.fire(main, self, event as u16, &payload.to_value(), None);
        }
    }

    /// `game.state()`'s value now (a native mod's through [`super::ModApi::game_state`]).
    #[must_use]
    pub fn game_state_now(&self) -> GameState {
        let s = game_core::state::read();
        let mode = self.game_mode();
        let s = s.unwrap_or_default();
        GameState {
            frame: self.frame_no(),
            mode,
            // (the game's names are ASCII; anything else: nothing)
            map: s.map.filter(|m| !m.is_empty() && m.is_ascii()),
            age: s.child.map(|c| if c { Age::Child } else { Age::Adult }),
            time_of_day: s.hours.filter(|h| (0.0..24.0).contains(h)),
            // (the game's own flag, at the title too: a save's load from the file select, before there is a map)
            loading: s.loading == Some(true),
            // (none on the title screen, as map and age: the game keeps the last save's text there)
            saved_place: game_core::flags::GameData::current()
                .filter(|_| mode != GameMode::Title)
                .and_then(|d| d.text(*CAPTION_PLACE))
                .filter(|p| !p.is_empty() && p.is_ascii()),
        }
    }
}

impl GameApi for Services {
    fn state(&self, _cx: &mut CallCx<'_>) -> ApiResult<GameState> {
        Ok(self.game_state_now())
    }

    fn skips_cutscenes(&self, _cx: &mut CallCx<'_>) -> ApiResult<bool> {
        // (what the event.skip site reads: game_core::session)
        Ok(host_sys::settings_link::now().is_some_and(|s| s.skip_cinematics != 0))
    }

    fn after(&self, cx: &mut CallCx<'_>, seconds: f64, r#fn: CallbackId) -> ApiResult<()> {
        self.timer_add(cx, seconds, r#fn, true, false)
    }

    fn pause(&self, cx: &mut CallCx<'_>) -> ApiResult<Handle> {
        self.game_pause(cx)
    }

    fn hold_map(&self, cx: &mut CallCx<'_>) -> ApiResult<Handle> {
        self.map_hold_take(cx)
    }
}

impl Services {
    /// A mod's count taken away (it gave another, or stopped): its live effect's key, if it had one.
    fn provided_give(&self, id: &ModId) -> Option<LiveKey> {
        let mut p = self.provided.borrow_mut();
        let at = p.heart_containers.iter().position(|(m, _, _)| m == id)?;
        let (_, _, key) = p.heart_containers.remove(at);
        p.publish();
        Some(key)
    }
}

impl GameFlagsApi for Services {
    fn get(&self, cx: &mut CallCx<'_>, name: &str) -> ApiResult<i64> {
        let name = &*flag_name(cx.mod_id, name).ok_or_else(|| no_flag(name))?;
        match flag_value(flag_hash(name)) {
            Ok(Some(v)) => Ok(v),
            Err(()) => Err(ApiError::new(
                ErrorClass::UnknownName,
                "the game's flags are not made yet (flags.has says false until they are)",
            )),
            Ok(None) => {
                Err(ApiError::new(ErrorClass::UnknownName, format!("no flag named {name:?} in this game build")))
            }
        }
    }

    fn has(&self, cx: &mut CallCx<'_>, name: &str) -> ApiResult<bool> {
        Ok(flag_name(cx.mod_id, name).is_some_and(|n| matches!(flag_value(flag_hash(&n)), Ok(Some(_)))))
    }

    fn exists(&self, cx: &mut CallCx<'_>, name: &str) -> ApiResult<bool> {
        Ok(self.kind(cx, name)?.is_some())
    }

    fn kind(&self, cx: &mut CallCx<'_>, name: &str) -> ApiResult<Option<GameFlagKind>> {
        use game_core::flags::{ArrayKind as A, FlagKind as K};
        let Some(name) = flag_name(cx.mod_id, name) else { return Ok(None) };
        let hash = flag_hash(&name);
        if let Some(mgr) = game_core::flags::GameData::current() {
            if let Some(k) = K::ALL.into_iter().find(|k| mgr.entry(*k, hash).is_some()) {
                return Ok(Some(match k {
                    K::Bool => GameFlagKind::Boolean,
                    K::Int => GameFlagKind::Integer,
                    K::UInt => GameFlagKind::Natural,
                    K::Enum => GameFlagKind::Enumeration,
                    K::Float => GameFlagKind::FloatingPoint,
                    K::Text => GameFlagKind::Text,
                }));
            }
            if let Some(k) = mgr.array_kind(hash) {
                return Ok(Some(match k {
                    A::Bool => GameFlagKind::BooleanArray,
                    A::Int => GameFlagKind::IntegerArray,
                    A::UInt => GameFlagKind::NaturalArray,
                    A::Enum => GameFlagKind::EnumerationArray,
                }));
            }
        }
        // (a BoolExp is the list's, never stored: known once the list is read)
        let exp = matches!(super::flag_exps::table(), super::flag_exps::Lookup::Ready(t) if t.has_exp(hash));
        Ok(exp.then_some(GameFlagKind::BoolExp))
    }

    fn evaluate(&self, _cx: &mut CallCx<'_>, name: &str) -> ApiResult<Option<bool>> {
        use super::flag_exps::Lookup;
        let table = match super::flag_exps::table() {
            Lookup::Ready(t) => t,
            // (the game's first frames: the list is being read, so not known now)
            Lookup::Loading => return Ok(None),
            Lookup::Missing => return Err(no_game_data_list()),
        };
        let hash = flag_hash(name);
        if !table.has_exp(hash) {
            return Err(ApiError::new(
                ErrorClass::UnknownName,
                format!("no BoolExp flag named {name:?} in this game (its GameDataList)"),
            ));
        }
        // (each kind's flags have their own hashes: the read finds the one the rule names)
        Ok(table.evaluate(hash, &mut |_, h| flag_value(h).ok().flatten()))
    }

    fn enum_value(&self, _cx: &mut CallCx<'_>, name: &str) -> ApiResult<Option<String>> {
        use super::flag_exps::Lookup;
        let table = match super::flag_exps::table() {
            Lookup::Ready(t) => t,
            Lookup::Loading => return Ok(None),
            Lookup::Missing => return Err(no_game_data_list()),
        };
        let hash = flag_hash(name);
        if table.is_enum_array(hash) {
            return Err(ApiError::new(
                ErrorClass::UnknownName,
                format!("{name:?} is an EnumArray flag, not an Enum one: `flags.enumArray` reads it"),
            ));
        }
        if table.enum_values(hash).is_none() {
            return Err(no_enum(name));
        }
        let now = flag_value(hash).ok().flatten().and_then(|v| u32::try_from(v).ok());
        Ok(now.and_then(|v| table.enum_name(hash, v)).map(str::to_owned))
    }

    fn enum_values(&self, _cx: &mut CallCx<'_>, name: &str) -> ApiResult<Vec<String>> {
        use super::flag_exps::Lookup;
        let table = match super::flag_exps::table() {
            Lookup::Ready(t) => t,
            // (not known yet: none, rather than a guess)
            Lookup::Loading => return Ok(Vec::new()),
            Lookup::Missing => return Err(no_game_data_list()),
        };
        let values = table.enum_values(flag_hash(name)).ok_or_else(|| no_enum(name))?;
        Ok(values.map(str::to_owned).collect())
    }

    fn get_float(&self, cx: &mut CallCx<'_>, name: &str) -> ApiResult<Option<f64>> {
        let name = &*flag_name(cx.mod_id, name).ok_or_else(|| no_flag(name))?;
        let Some(mgr) = game_core::flags::GameData::current() else { return Ok(None) };
        let value = mgr.float_found(flag_hash(name)).ok_or_else(|| {
            ApiError::new(ErrorClass::UnknownName, format!("no float flag named {name:?} in this game build"))
        })?;
        Ok(value.map(f64::from))
    }

    fn get_array(&self, cx: &mut CallCx<'_>, name: &str) -> ApiResult<Option<Vec<i64>>> {
        let name = &*flag_name(cx.mod_id, name).ok_or_else(|| no_flag(name))?;
        let Some(mgr) = game_core::flags::GameData::current() else { return Ok(None) };
        let (_, values) = mgr.array_found(flag_hash(name)).ok_or_else(|| {
            ApiError::new(ErrorClass::UnknownName, format!("no array flag named {name:?} in this game build"))
        })?;
        Ok(values)
    }

    fn enum_array(&self, _cx: &mut CallCx<'_>, name: &str) -> ApiResult<Json> {
        use super::flag_exps::Lookup;
        let table = match super::flag_exps::table() {
            Lookup::Ready(t) => t,
            Lookup::Loading => return Json::tree(serde_json::Value::Null),
            Lookup::Missing => return Err(no_game_data_list()),
        };
        let hash = flag_hash(name);
        if !table.is_enum_array(hash) {
            return Err(ApiError::new(
                ErrorClass::UnknownName,
                format!("no EnumArray flag named {name:?} in this game (its GameDataList)"),
            ));
        }
        let values = game_core::flags::GameData::current().and_then(|mgr| mgr.array_found(hash)?.1);
        let named = values.map(|v| {
            v.into_iter()
                .map(|v| {
                    u32::try_from(v)
                        .ok()
                        .and_then(|v| table.enum_name(hash, v))
                        .map_or(serde_json::Value::Null, serde_json::Value::from)
                })
                .collect()
        });
        Json::tree(named.map_or(serde_json::Value::Null, serde_json::Value::Array))
    }

    fn text(&self, cx: &mut CallCx<'_>, name: &str) -> ApiResult<Option<String>> {
        let name = &*flag_name(cx.mod_id, name).ok_or_else(|| no_flag(name))?;
        // (before the game's flags are made: not known yet, as `get` cannot say either)
        let Some(mgr) = game_core::flags::GameData::current() else { return Ok(None) };
        // (one lookup: no such text flag is an error, one whose text cannot be read now is null)
        mgr.text_found(flag_hash(name)).ok_or_else(|| {
            ApiError::new(
                ErrorClass::UnknownName,
                format!("no text flag named {name:?} in this game build (a number or a switch: `flags.get`)"),
            )
        })
    }

    fn set(&self, cx: &mut CallCx<'_>, name: &str, value: i64) -> ApiResult<bool> {
        let name = flag_name(cx.mod_id, name).ok_or_else(|| no_flag(name))?;
        self.flag_set(cx, &name, value)
    }

    fn placement(&self, _cx: &mut CallCx<'_>, id: &str) -> ApiResult<Option<bool>> {
        let Some(key) = super::rules::placement_id(id) else {
            let shown: String = id.chars().take(40).collect();
            return Err(ApiError::argument(format!(
                "{shown:?} is no placement id (16 hex digits, 0x before them or not)"
            )));
        };
        let Some(data) = game_core::flags::GameData::current() else { return Ok(None) };
        let mut p = self.provided.borrow_mut();
        let mut cursor = match p.cursors.iter().position(|(k, _)| *k == key) {
            Some(i) => p.cursors.remove(i).1,
            None => game_core::flags::Bool64Cursor::default(),
        };
        // (a chest by its own Bool, IsTreasureBoxOpen.<id>; another placement by its Bool64bitKey flag)
        let done = data.placement(key, &mut cursor);
        if p.cursors.len() >= PLACEMENT_CURSORS {
            p.cursors.remove(0);
        }
        p.cursors.push((key, cursor));
        Ok(done)
    }

    fn get_many(&self, cx: &mut CallCx<'_>, names: &Json) -> ApiResult<Json> {
        let names = strings(names, "names")?;
        let values: Vec<serde_json::Value> = names
            .iter()
            .map(|n| {
                flag_name(cx.mod_id, n)
                    .and_then(|n| flag_value(flag_hash(&n)).ok().flatten())
                    .map_or(serde_json::Value::Null, serde_json::Value::from)
            })
            .collect();
        Json::tree(serde_json::Value::Array(values))
    }

    fn placements(&self, _cx: &mut CallCx<'_>, ids: &Json) -> ApiResult<Json> {
        let ids = strings(ids, "ids")?;
        let mut keys = Vec::with_capacity(ids.len());
        for id in &ids {
            let Some(key) = super::rules::placement_id(id) else {
                let shown: String = id.chars().take(40).collect();
                return Err(ApiError::argument(format!(
                    "{shown:?} is no placement id (16 hex digits, 0x before them or not)"
                )));
            };
            keys.push(key);
        }
        let done = game_core::flags::GameData::current()
            .map(|d| d.placements(&keys))
            .unwrap_or_else(|| vec![None; keys.len()]);
        let values = done.into_iter().map(|d| d.map_or(serde_json::Value::Null, serde_json::Value::Bool)).collect();
        Json::tree(serde_json::Value::Array(values))
    }
}

/// The most names or ids `getMany` and `placements` take in one call.
const MANY_MAX: usize = 4096;

/// A `value` argument that must be a list of at most [`MANY_MAX`] strings.
fn strings(v: &Json, what: &str) -> ApiResult<Vec<String>> {
    let serde_json::Value::Array(items) = v.to_value()? else {
        return Err(ApiError::argument(format!("{what} must be a list of strings")));
    };
    if items.len() > MANY_MAX {
        return Err(ApiError::argument(format!("{what}: {} given, at most {MANY_MAX} a call", items.len())));
    }
    items
        .iter()
        .map(|s| {
            s.as_str().map(str::to_owned).ok_or_else(|| ApiError::argument(format!("{what} must be a list of strings")))
        })
        .collect()
}

impl PlayerApi for Services {
    fn magic(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<MagicMeter>> {
        let _ = cx.main()?;
        Ok(game_core::magic::read().map(|meter| MagicMeter {
            current: i64::from(meter.current),
            capacity: i64::from(meter.capacity),
            acquired: meter.capacity > 0,
        }))
    }

    fn refill_magic(&self, cx: &mut CallCx<'_>) -> ApiResult<bool> {
        use crate::journal::{NativeChange, NativeWrite, Write};
        let main = cx.main()?;
        let Some(before) = game_core::magic::read() else { return Ok(false) };
        let accepted = game_core::magic::refill();
        let Some(after) = game_core::magic::read() else { return Ok(false) };
        if accepted || before != after {
            self.journal.borrow_mut().write(
                main,
                cx.mod_id,
                Write::Native(NativeWrite::Magic(NativeChange { before, after })),
            );
        }
        Ok(accepted)
    }

    fn set_full_magic_highlight(&self, cx: &mut CallCx<'_>, enabled: bool) -> ApiResult<()> {
        game_core::magic::highlight(cx.mod_id.as_str(), enabled);
        Ok(())
    }

    fn state(&self, _cx: &mut CallCx<'_>) -> ApiResult<Option<PlayerState>> {
        let p = game_core::player::read();
        if !p.present {
            return Ok(None);
        }
        Ok(Some(PlayerState {
            frame: self.frame_no(),
            position: vec3(p.pos.unwrap_or_default()),
            velocity: vec3(p.vel.unwrap_or_default()),
            life: p.life.unwrap_or(0),
            max_life: p.max_life.unwrap_or(0),
            rupees: p.rupees.unwrap_or(0),
            max_rupees: p.wallet.unwrap_or(0),
            skulltulas: p.tokens,
            heart_pieces: p.pieces,
            air_peak_y: p.air_peak.map(f64::from),
            gait: game_core::debug::gait_now().map(|g| match g {
                game_core::debug::Gait::Walk => Gait::Walk,
                game_core::debug::Gait::Run => Gait::Run,
                game_core::debug::Gait::Sprint => Gait::Sprint,
            }),
            rolling: game_core::player::actor().and_then(game_core::roll::is_rolling).unwrap_or(false),
        }))
    }

    fn speeds(&self, _cx: &mut CallCx<'_>) -> ApiResult<Option<PlayerSpeeds>> {
        if game_core::player::actor().is_none() {
            return Ok(None);
        }
        Ok(game_core::debug::own_speeds()
            .map(|(run, sprint)| PlayerSpeeds { run: f64::from(run), sprint: f64::from(sprint) }))
    }

    fn actor(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<ActorInfo>> {
        self.player_actor(cx)
    }

    fn target(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<ActorInfo>> {
        self.player_target(cx)
    }

    fn attention(&self, cx: &mut CallCx<'_>) -> ApiResult<Option<PlayerAttention>> {
        self.player_attention(cx)
    }

    fn prefer_target(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<bool> {
        self.player_prefer_target(cx, Some(actor))
    }

    fn clear_preferred_target(&self, cx: &mut CallCx<'_>) -> ApiResult<()> {
        self.player_prefer_target(cx, None).map(|_| ())
    }

    fn set_attention_scoring(&self, cx: &mut CallCx<'_>, options: &AttentionScoringOptions) -> ApiResult<()> {
        self.player_set_attention_scoring(cx, Some(options))
    }

    fn clear_attention_scoring(&self, cx: &mut CallCx<'_>) -> ApiResult<()> {
        self.player_set_attention_scoring(cx, None)
    }

    fn block_lock_on(&self, cx: &mut CallCx<'_>) -> ApiResult<Handle> {
        self.player_block_lock_on(cx)
    }

    fn set(&self, cx: &mut CallCx<'_>, changes: &PlayerChanges) -> ApiResult<bool> {
        self.player_set(cx, changes)
    }

    fn set_position(&self, cx: &mut CallCx<'_>, position: &Vec3, options: &PositionOptions) -> ApiResult<bool> {
        let Some(link) = game_core::player::actor() else { return Ok(false) };
        self.actor_write_position(cx, link, position, options.exact.unwrap_or(false))
    }

    fn kill(&self, cx: &mut CallCx<'_>) -> ApiResult<bool> {
        self.player_kill(cx)
    }

    fn reset_air_peak(&self, cx: &mut CallCx<'_>) -> ApiResult<bool> {
        self.player_reset_air_peak(cx)
    }

    fn set_speed_rate(&self, cx: &mut CallCx<'_>, rate: f64, options: &SpeedRateOptions) -> ApiResult<bool> {
        self.player_set_speed_rate(cx, rate, options.gait)
    }

    fn clear_speed_rate(&self, cx: &mut CallCx<'_>, options: &SpeedRateOptions) -> ApiResult<bool> {
        Ok(self.player_clear_speed_rate(cx, options.gait))
    }

    fn roll(&self, cx: &mut CallCx<'_>, direction: Option<f64>, promise: Promise) -> ApiResult<()> {
        self.player_roll(cx, direction, promise)
    }

    fn set_roll_rate(&self, cx: &mut CallCx<'_>, rate: f64) -> ApiResult<bool> {
        self.player_set_roll_rate(cx, rate)
    }

    fn clear_roll_rate(&self, cx: &mut CallCx<'_>) -> ApiResult<bool> {
        self.player_clear_roll_rate(cx)
    }

    fn set_age(&self, cx: &mut CallCx<'_>, age: &str, options: &AgeSwitchOptions, promise: Promise) -> ApiResult<()> {
        self.travel_age(cx, age, options.while_here == Some(true), promise)
    }

    fn provide_stat(&self, cx: &mut CallCx<'_>, stat: PlayerStat, value: &Json) -> ApiResult<()> {
        let main = cx.main()?;
        let PlayerStat::HeartContainers = stat;
        let top = game_core::travel::HEART_CONTAINERS;
        let value = match value.to_value()? {
            serde_json::Value::Null => None,
            v => match v.as_i64().and_then(|n| i32::try_from(n).ok()) {
                Some(n) if (0..=top).contains(&n) => Some(n),
                _ => {
                    let shown: String = value.as_str().chars().take(40).collect();
                    return Err(ApiError::argument(format!(
                        "the boss heart containers taken are a whole number from 0 to {top}, or null; given {shown}"
                    )));
                }
            },
        };
        let id = cx.mod_id.clone();
        // (the mod's earlier value goes; the new one is the last given)
        let key = match self.provided_give(&id) {
            Some(key) => key,
            None => {
                let owner = id.clone();
                self.live_add(main, &id, "a count of the heart containers (player.provideStat)".into(), move |s, _| {
                    s.provided_give(&owner);
                })
            }
        };
        let mut p = self.provided.borrow_mut();
        p.heart_containers.push((id, value, key));
        p.publish();
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    // (flag reads keep no callback, make no promise and charge no heap)
    use crate::call::Unasked;

    /// Two names of one hash (`Test.S84711` and `Test.S107732`, a murmur3 collision) take one place in the game's
    /// watch, as `on()` counts them: a list of 1,024 names over 1,023 hashes and one single flag more are all watched.
    #[test]
    fn two_names_of_one_hash_take_one_place_in_the_watch() {
        assert_eq!(flag_hash("Test.S84711"), flag_hash("Test.S107732"));
        let mut list: Vec<Value> = ["Test.S84711", "Test.S107732"].iter().map(|n| Value::String((*n).into())).collect();
        list.extend((0..game_core::watch::FLAGS_MAX - 2).map(|i| Value::String(format!("Test.F{i}"))));
        let filter = |field: &str, v: Value| Some(Value::Record(vec![(field.into(), v)]));
        let subs = vec![
            (ModId::new("me/a"), filter("flag", Value::String("Test.Last".into()))),
            (ModId::new("me/b"), filter("flags", Value::List(list))),
        ];
        let (names, hashes, full) = watch_list(&subs, 1);
        assert_eq!((names.len(), hashes.len(), full), (1025, game_core::watch::FLAGS_MAX, false));
        assert!(names.iter().any(|(n, _, _)| n == &format!("Test.F{}", game_core::watch::FLAGS_MAX - 3)), "the last");
        assert_eq!(names[0], ("Test.Last".into(), flag_hash("Test.Last"), true), "flagChanged's");
        // (one flag more: left out, and said)
        let mut more = subs.clone();
        more.push((ModId::new("me/c"), filter("flag", Value::String("Test.More".into()))));
        let (names, hashes, full) = watch_list(&more, 1);
        assert_eq!((names.len(), hashes.len(), full), (1025, game_core::watch::FLAGS_MAX, true));
    }

    /// A permission given back can put the watch over full (its listeners' flags count again): a list that adds no
    /// flag is let in then, as flagChanged's flag watched already is; one that adds a flag is not.
    #[test]
    fn a_list_adding_no_flag_is_let_in_with_the_watch_over_full() {
        let s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let me = ModId::new("me/a");
        s.perms.borrow_mut().started(me.as_str(), crate::perms::Grants::from_names(["state.read"]));
        let filter = |field: &str, names: &[&str]| {
            let v = match names {
                [one] => Value::String((*one).into()),
                _ => Value::List(names.iter().map(|n| Value::String((*n).into())).collect()),
            };
            Value::Record(vec![(field.into(), v)])
        };
        let watched: Vec<_> = (0..=game_core::watch::FLAGS_MAX)
            .map(|i| (me.clone(), Some(filter("flag", &[&format!("Test.F{i}")]))))
            .collect();
        assert!(s.flag_watch_refused(&me, &filter("flag", &["Test.F0"]), &watched).is_ok(), "flagChanged's");
        let known = filter("flags", &["Test.F0", "Test.F1"]);
        assert!(s.flags_watch_refused(&me, &known, &watched).is_ok(), "a list adding none");
        let more = filter("flags", &["Test.F0", "Test.New"]);
        let e = s.flags_watch_refused(&me, &more, &watched).expect_err("a list adding one");
        assert!(e.to_string().contains("at most"), "refused for the watch's room: {e}");
    }

    /// The FNV-1a 32 of `s`, written out here: what `content.flag` names a mod's flags by.
    fn fnv32(s: &str) -> u32 {
        s.bytes().fold(0x811c_9dc5, |h, c| (h ^ u32::from(c)).wrapping_mul(0x0100_0193))
    }

    #[test]
    fn a_flag_is_named_by_its_game_name_or_a_mods_content_flag_by_its_id() {
        let me = ModId::new("features/flags");
        assert_eq!(flag_name(&me, "PlayerStatus.Life").as_deref(), Some("PlayerStatus.Life"));
        assert!(matches!(flag_name(&me, "PlayerStatus.Life"), Some(Cow::Borrowed(_))), "a game name is not copied");
        let own = format!("M{:08x}.Seen", fnv32("features/flags"));
        assert_eq!(flag_name(&me, ":Seen").as_deref(), Some(own.as_str()), "\":Seen\": the mod's own, as content.flag");
        let other = format!("M{:08x}.Seen", fnv32("other/mod"));
        assert_eq!(flag_name(&me, "other/mod:Seen").as_deref(), Some(other.as_str()), "\"other/mod:Seen\": that mod's");
        for bad in [":9Seen", ":", "a:b:c", ":A234567890123456789012345", ":Se-en"] {
            assert_eq!(flag_name(&me, bad), None, "{bad:?} names no content flag");
        }
        assert_eq!(flag_name(&ModId::new(""), ":Seen"), None, "\":id\" with no mod");
        assert_eq!(
            flag_name(&ModId::new("tests:features/flags"), ":Seen").as_deref(),
            Some(own.as_str()),
            "a mod's tests name its flags as the mod does"
        );
    }

    /// Text and float reads return null before GameDataMgr exists. A malformed content name still fails.
    #[test]
    fn text_float_and_array_flags_before_the_games_flags_are_made_are_null() {
        let main = MainThread::for_tests();
        let disk = std::sync::Arc::new(crate::disk::MemDisk::new());
        let services = Services::for_tests(disk as std::sync::Arc<dyn crate::disk::Disk>);
        assert_eq!(game_core::flags::GameData::current(), None, "no flag manager in a unit test");
        let me = ModId::new("features/flags");
        let mut host = Unasked;
        let mut cx = CallCx::on_main(&main, &me, &mut host);
        assert_eq!(GameFlagsApi::text(&services, &mut cx, "PlayerStatus.EquipHeadArmor").ok(), Some(None));
        assert_eq!(GameFlagsApi::get_float(&services, &mut cx, "DreamWorld_BossRushBestTime").ok(), Some(None));
        let refused = GameFlagsApi::get_float(&services, &mut cx, ":9Seen").err().map(|e| e.class);
        assert_eq!(refused, Some(ErrorClass::UnknownName));
        let refused = GameFlagsApi::text(&services, &mut cx, ":9Seen").err().map(|e| e.class);
        assert_eq!(refused, Some(ErrorClass::UnknownName));
        assert_eq!(GameFlagsApi::get_array(&services, &mut cx, "PoeBigInfoData.FenceId").ok(), Some(None));
        let refused = GameFlagsApi::get_array(&services, &mut cx, ":9Seen").err().map(|e| e.class);
        assert_eq!(refused, Some(ErrorClass::UnknownName));
    }

    /// Heard of nothing: the map events' dispatch is what is looked at.
    pub(in crate::services) struct Deaf;

    impl ScriptHost for Deaf {
        fn start(
            &mut self,
            _: &MainThread,
            _: &mut Services,
            _: &crate::script::ScriptMod,
        ) -> Result<(), crate::script::StartError> {
            Ok(())
        }
        fn frame_begin(&mut self, _: &MainThread, _: u64) {}
        fn fire(&mut self, _: &MainThread, _: &mut Services, _: u16, _: &Value, _: Option<&ModId>) {}
        fn settle(&mut self, _: &MainThread, _: &mut Services) {}
        fn frame_end(&mut self, _: &MainThread) {}
        fn stop(&mut self, _: &MainThread, _: &ModId, _: &str) {}
        fn reap(&mut self, _: &MainThread) -> Vec<(ModId, crate::script::Stop)> {
            Vec::new()
        }
        fn fire_handle(&mut self, _: &MainThread, _: &mut Services, _: u16, _: Handle, _: &Value) {}
    }

    /// The game keeps files across maps, so a map load must not forget which it opened: a later change to one is still
    /// said to need a restart.
    #[test]
    fn a_map_load_keeps_the_opened_files_noted() {
        let main = MainThread::for_tests();
        let disk = std::sync::Arc::new(crate::disk::MemDisk::new());
        let mut services = Services::for_tests(disk as std::sync::Arc<dyn crate::disk::Disk>);
        let layers = &content::layers::LAYERS;
        layers.enable_rebuilds();
        let _ = layers.resolve("Tex/Kept_Across_Maps.bntx.zs");
        let from = String::from("Field");
        let loading = game_core::watch::MapEvent::Loading { from: from.clone() };
        services.map_event(&main, &mut Deaf, loading, 1);
        let loaded = game_core::watch::MapEvent::Loaded { map: "Woods".into(), from };
        services.map_event(&main, &mut Deaf, loaded, 2);
        assert!(layers.opened(&content::layers::key("Tex/Kept_Across_Maps.bntx.zs")));
    }

    /// A prefix stands for the names of Longshot's list beginning with it, in order: one that begins none, an empty
    /// one and one past 63 bytes are refused, saying why; a chest's names are not in the list.
    #[test]
    fn a_prefix_is_the_flag_lists_names_beginning_with_it() {
        let names = super::prefixed_names("PlayerStatus.").expect("Link's flags");
        assert!(!names.is_empty() && names.iter().all(|n| n.starts_with("PlayerStatus.")));
        assert!(names.windows(2).all(|w| w[0] < w[1]), "sorted, each once");
        assert!(names.contains(&"PlayerStatus.Life"));
        for bad in ["", "IsTreasureBoxOpen.", "NoSuchFlagAnywhere.", &"x".repeat(64)] {
            assert_eq!(super::prefixed_names(bad).unwrap_err().class, ErrorClass::Argument, "{bad:?}");
        }
    }

    /// A fake game's flags: the Bool64bitKey entries (`list`: each id and its value; `None` the list absent) and the
    /// chests' `IsTreasureBoxOpen.<id>` Bools (each chest's id and its value).
    fn fake_flags(list: Option<&[(u64, u8)]>, chests: &[(u64, u8)]) {
        use game_core::layout::flags as layout;
        use game_core::locations::{Location, fake as places};
        use host_sys::fake;
        const HOLDER: u64 = 0x8000_0000;
        const MGR: u64 = 0x8001_0000;
        const ENTRIES: u64 = 0x8002_0000;
        const BOOLS: u64 = 0x8003_0000;
        const TABLE: u64 = 0x8004_0000;
        fake::reset();
        places::reset();
        for at in [HOLDER, MGR, ENTRIES, BOOLS, TABLE] {
            fake::map(at, 0x1000);
        }
        fake::write_u64(HOLDER, HOLDER + 0x100);
        fake::write_u64(HOLDER + 0x100, MGR);
        places::set(Location::flags_manager, HOLDER);
        if let Some(list) = list {
            for (i, &(id, v)) in (0u64..).zip(list) {
                fake::write_u64(ENTRIES + i * layout::BOOL64_STRIDE, id);
                fake::write(ENTRIES + i * layout::BOOL64_STRIDE + layout::BOOL64_VALUE, &[v]);
            }
            fake::write_u32(MGR + layout::BOOL64_AT, list.len() as u32);
            fake::write_u64(MGR + layout::BOOL64_AT + 8, ENTRIES);
        }
        let c = layout::BOOL;
        let hash = |id: u64| flag_hash(&format!("IsTreasureBoxOpen.{id}"));
        fake::write_u32(MGR + c.at + 8, chests.len() as u32);
        fake::write_u64(MGR + c.at + 16, BOOLS);
        fake::write_u64(MGR + c.at + 24, TABLE);
        fake::write_u32(MGR + c.at + 36, 64);
        for (i, &(id, v)) in (0u32..).zip(chests) {
            let mut s = hash(id) % 64;
            while fake::read(TABLE + u64::from(s) * 8, 4) != [0; 4] {
                s = (s + 1) % 64;
            }
            fake::write_u32(TABLE + u64::from(s) * 8, hash(id));
            fake::write_u32(TABLE + u64::from(s) * 8 + 4, i);
            fake::write(BOOLS + u64::from(i) * c.stride + c.value, &[v]);
        }
    }

    /// `flags.placement` of each id, then `flags.placements` of them all.
    fn placements_read(ids: &[u64]) -> (Vec<Option<bool>>, serde_json::Value) {
        let main = MainThread::for_tests();
        let disk = std::sync::Arc::new(crate::disk::MemDisk::new());
        let services = Services::for_tests(disk as std::sync::Arc<dyn crate::disk::Disk>);
        let me = ModId::new("features/flags");
        let mut host = Unasked;
        let mut cx = CallCx::on_main(&main, &me, &mut host);
        let one = ids
            .iter()
            .map(|id| GameFlagsApi::placement(&services, &mut cx, &format!("{id:016x}")).expect("an id"))
            .collect();
        let list = Json::tree(serde_json::Value::Array(
            ids.iter().map(|id| serde_json::Value::String(format!("{id:016x}"))).collect(),
        ))
        .expect("a list");
        let many = GameFlagsApi::placements(&services, &mut cx, &list).and_then(|j| j.to_value()).expect("read");
        (one, many)
    }

    /// A game chest opened is a placement done: the game keeps it in the Bool `IsTreasureBoxOpen.<its id, in decimal>`,
    /// and its Bool64bitKey entry stays 0. `flags.placement` and `flags.placements` read that Bool for it; a placement
    /// with no such Bool (a heart) still reads its Bool64bitKey flag. The ids are made up.
    #[test]
    fn a_chest_opened_reads_as_its_placement_done() {
        const CHEST: u64 = 0x0a1b_2c3d_4e5f_6071;
        const SHUT: u64 = 0xf7e6_d5c4_b3a2_9180;
        const HEART: u64 = 0x2468_ace0_1357_9bdf;
        fake_flags(Some(&[(CHEST, 0), (SHUT, 0), (HEART, 1)]), &[(CHEST, 1), (SHUT, 0)]);
        let (one, many) = placements_read(&[CHEST, SHUT, HEART]);
        assert_eq!(one, [Some(true), Some(false), Some(true)], "the opened chest done, the shut one not");
        assert_eq!(many, serde_json::json!([true, false, true]), "in one pass, the same");
    }

    /// A chest's own Bool, when the game has it, is what says whether it is open: a Bool64bitKey entry set beside a
    /// shut chest's Bool does not make it done. And `flags.placements` reads the chests' Bools when the Bool64bitKey
    /// list is not there, as `flags.placement` does: the two answer the same. The ids are made up.
    #[test]
    fn a_chests_own_bool_answers_for_it_in_both_reads() {
        const SHUT: u64 = 0xf7e6_d5c4_b3a2_9180;
        const OPEN: u64 = 0x1357_9bdf_0246_8ace;
        const HEART: u64 = 0x2468_ace0_1357_9bdf;
        // (the shut chest's Bool64bitKey entry at 1, its Bool at 0)
        fake_flags(Some(&[(SHUT, 1), (OPEN, 0), (HEART, 1)]), &[(SHUT, 0), (OPEN, 1)]);
        let (one, many) = placements_read(&[SHUT, OPEN, HEART]);
        assert_eq!(one, [Some(false), Some(true), Some(true)], "the shut chest by its Bool");
        assert_eq!(many, serde_json::json!([false, true, true]), "in one pass, the same");

        // (no Bool64bitKey list: the chests by their Bools still, the heart not known)
        fake_flags(None, &[(SHUT, 0), (OPEN, 1)]);
        let (one, many) = placements_read(&[SHUT, OPEN, HEART]);
        assert_eq!(one, [Some(false), Some(true), None], "one by one");
        assert_eq!(many, serde_json::json!([false, true, null]), "in one pass, the same");
    }
}
