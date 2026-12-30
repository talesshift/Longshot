//! The fake game's part of the test runner (`script::testing::TestHooks`): its JavaScript (`fake.js`, the members a
//! test's `game` has on the fake game), and the calls that JavaScript makes (`native.fake(op, args)`), each over the
//! game ([`Game`]) and, while a test's code runs, the services.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use api::ModId;
use api::services::Services;
use game_core::menus::pause_pages::{self, testing as pause_menu};
use game_sites::MainThread;
use serde_json::{Value as J, json};

use super::session::Game;

thread_local! {
    /// The game's `longshot_options.ini` this test's game has: its lines in memory.
    pub(super) static OPTIONS: RefCell<Arc<api::settings::options::MemOptions>> = RefCell::default();
}
use super::world::{ActorSpec, FlagValue, Mode, World};

/// The fake game's JavaScript: one function expression of the runner's `native` (runner.js's fake mode).
const FAKE_JS: &str = include_str!("fake.js");

/// The fake game's hooks of one test.
pub struct FakeHooks {
    game: Rc<RefCell<Game>>,
    only: usize,
}

impl FakeHooks {
    /// The hooks of the game, running its test numbered `only`.
    pub fn new(game: Rc<RefCell<Game>>, only: usize) -> Self {
        Self { game, only }
    }
}

impl script::testing::TestHooks for FakeHooks {
    fn fake_source(&self) -> Option<&str> {
        Some(FAKE_JS)
    }

    fn fake_call(
        &self,
        services: Option<&Services>,
        main: Option<&MainThread>,
        op: &str,
        args: &str,
    ) -> Result<String, String> {
        let args: J = serde_json::from_str(args).map_err(|e| format!("game.{op}: its arguments: {e}"))?;
        let mut g = self.game.borrow_mut();
        let out = call(&mut g, services, main, op, &args)?;
        Ok(out.to_string())
    }

    fn only(&self) -> Option<usize> {
        Some(self.only)
    }
}

/// `setSetting` of a button: refused, as it has no value ([`"pressSetting"`] presses it).
fn no_button(m: &api::manifest::ModManifest, key: &str) -> Result<(), String> {
    match m.setting(key) {
        Some((_, s)) if s.kind == api::manifest::SettingType::Button => {
            Err(format!("setSetting(\"{key}\"): a button has no value: pressSetting(\"{key}\") presses it"))
        }
        _ => Ok(()),
    }
}

fn str_of<'a>(v: &'a J, what: &str) -> Result<&'a str, String> {
    v.as_str().ok_or_else(|| format!("{what} is a string"))
}

/// A flag's name as a test gives it: a game name as it is, or a content flag by its id (`":Seen"`, the mod's own;
/// `"owner/name:Seen"`, another's) as its game name, as the mod's script names it.
fn flag_name(g: &Game, name: &str, what: &str) -> Result<String, String> {
    api::services::game::flag_name(&ModId::new(g.id.as_str()), name)
        .map(std::borrow::Cow::into_owned)
        .ok_or_else(|| format!("{what}(\"{name}\"): no flag of a mod's by that id (\":Seen\", \"owner/name:Seen\")"))
}

fn names(v: &J) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

fn f32_of(v: Option<&J>, or: f32) -> f32 {
    v.and_then(J::as_f64).map_or(or, |f| f as f32)
}

/// A save slot's store file of the mod's, on the fake game's disk (`<user>/modstore/save/default/slot_NN/`).
fn slot_path(g: &Game, slot: i64) -> std::path::PathBuf {
    slot_path_of(&g.id, slot)
}

/// Mod `id`'s file of save slot `slot`.
fn slot_path_of(id: &str, slot: i64) -> std::path::PathBuf {
    super::disk::TestDisk::user()
        .join("modstore")
        .join("save")
        .join("default")
        .join(format!("slot_{slot:02}"))
        .join(api::storage::file_name(id))
}

fn slot_file_of(g: &Game, id: &str, slot: i64) -> Option<J> {
    use api::disk::Disk;
    let b = g.disk.read(&slot_path_of(id, slot), 64 << 20).ok()?;
    serde_json::from_slice(&b).ok()
}

/// `seedStorage(scope, data, { dataVersion, modVersion, slot })`: a store's file on the disk, as an earlier run (or
/// another version of the mod) left it.
fn seed_storage(g: &Game, a: &J) -> Result<J, String> {
    use api::disk::Disk;
    let scope = a["scope"].as_str().unwrap_or("");
    let o = &a["options"];
    let slot = o["slot"].as_i64();
    let root = super::disk::TestDisk::user().join("modstore");
    let file = api::storage::file_name(&g.id);
    let path = match scope {
        "global" => root.join("global").join(file),
        "profile" => root.join("profile").join("default").join(file),
        "save" => slot_path(
            g,
            slot.ok_or("seedStorage(\"save\", ...): name the slot ({ slot: 0 }); loadSlot(0) then reads it")?,
        ),
        _ => return Err(format!("seedStorage: no scope {scope:?} (global, profile, save)")),
    };
    let version = o["modVersion"].as_str().map_or_else(|| g.manifest.version.to_string(), str::to_owned);
    let data: serde_json::Map<String, J> = a["data"].as_object().cloned().unwrap_or_default();
    let mut text = format!(
        "{{\"format\":1,\"mod\":{},\"modVersion\":{},\"scope\":{},{}\"dataVersion\":{},\"data\":{{\n",
        json!(g.id),
        json!(version),
        json!(scope),
        slot.filter(|_| scope == "save").map_or(String::new(), |n| format!("\"slot\":{n},")),
        o["dataVersion"].as_i64().unwrap_or(0)
    );
    let mut keys: Vec<&String> = data.keys().collect();
    keys.sort();
    let lines: Vec<String> = keys.iter().map(|k| format!("{}:{}", json!(k), data[*k])).collect();
    text.push_str(&lines.join(",\n"));
    text.push_str("\n}}\n");
    if !(path.parent().is_some_and(|d| g.disk.make_dirs(d)) && g.disk.write_atomic(&path, text.as_bytes())) {
        return Err("seedStorage: the file could not be written".into());
    }
    Ok(J::Null)
}

/// The game's save moments: its save written, a slot loaded (or the last one again), a slot deleted or copied. The
/// game's flags go with the slot's save (World), the items' watch is told as the game's own save and load sites tell
/// it, and the mods' stores hear the notes the game's file system sends, acted on now, as the next frame would.
fn saves(g: &mut Game, s: &Services, main: &MainThread, op: &str, a: &J) -> Result<J, String> {
    use api::storage::Note;
    let slot_arg = |k: &str| -> Result<i32, String> {
        a[k].as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| (0..api::storage::SLOTS).contains(n))
            .ok_or_else(|| format!("{op}: a save slot, 0 to {}", api::storage::SLOTS - 1))
    };
    // (before the mod started, the notes wait for its start: in the game the mods start before the player saves or
    // loads, so their stores hear every note)
    let mut said = Vec::new();
    match op {
        "saveGame" => {
            let slot = match a["slot"].as_i64() {
                None => g.world.slot.unwrap_or(0),
                Some(_) => slot_arg("slot")?,
            };
            g.world.save_slot(slot);
            // (the save request, as the game's save.request site notes it)
            game_core::items::note_save();
            game_core::watch::note_save();
            said.push(Note::Request);
            said.push(Note::Written(slot));
        }
        "loadSlot" | "reload" => {
            let slot = if op == "reload" {
                g.world.slot.ok_or("reload: no slot is loaded (loadSlot or saveGame first)")?
            } else {
                slot_arg("slot")?
            };
            g.world.load_slot(slot);
            // (a load ends in play, on the slot's map, once its loading screen is done)
            g.world.set_mode(Mode::Play);
            g.world.set_link(true);
            if let Some(site) = game_sites::SiteId::by_name("save.load") {
                game_sites::chain::fake_hit(site, &mut host_sys::Ctx::zeroed());
            }
            said.push(Note::Read(slot));
        }
        "deleteSlot" => {
            let slot = slot_arg("slot")?;
            g.world.delete_slot(slot);
            said.push(Note::Deleted(slot));
        }
        _ => {
            let (from, to) = (slot_arg("from")?, slot_arg("to")?);
            g.world.copy_slot(from, to);
            s.storage.borrow().wait_written(5_000_000_000);
            // (a slot copied takes its mods' data along: the launcher copies modstore/save/<uid>/slot_NN with the
            // slot, LongshotLauncher's "a slot copied or moved to another profile takes its mods' data")
            copy_store(g, i64::from(from), i64::from(to));
        }
    }
    if g.started.is_none() || g.restart_wanted {
        g.notes_waiting.extend(said);
        return Ok(J::Null);
    }
    let notes = s.storage.borrow().notes();
    for n in said {
        notes.note(n);
    }
    let on_title = game_core::state::read().map(|st| st.mode == game_core::state::Mode::Title);
    s.storage.borrow_mut().frame(main, host_sys::time::now_ns(), on_title, &mut s.journal.borrow_mut());
    Ok(J::Null)
}

fn copy_store(g: &Game, from: i64, to: i64) {
    use api::disk::Disk;
    let (src, dst) = (slot_path(g, from), slot_path(g, to));
    match g.disk.read(&src, 64 << 20) {
        Ok(b) => {
            // (the copy names its own slot)
            let text =
                String::from_utf8_lossy(&b).replacen(&format!("\"slot\":{from},"), &format!("\"slot\":{to},"), 1);
            let b = text.into_bytes();
            let _ = dst.parent().is_some_and(|d| g.disk.make_dirs(d)) && g.disk.write_atomic(&dst, &b);
        }
        Err(_) => {
            let _ = g.disk.remove_file(&dst);
        }
    }
}

/// A list of bytes.
fn names_u8(v: &J) -> Vec<u8> {
    v.as_array().map_or_else(Vec::new, |b| {
        b.iter().map(|x| x.as_u64().and_then(|x| u8::try_from(x).ok()).unwrap_or(0)).collect()
    })
}

/// A lift state by the schema's name (`LiftState`).
fn lift_of(name: &str) -> Option<game_core::actors::Lift> {
    use game_core::actors::Lift as L;
    Some(match name {
        "free" => L::Free,
        "lifting" => L::Lifting,
        "carried" => L::Carried,
        "thrown" => L::Thrown,
        "fell" => L::Fell,
        "puttingDown" => L::PuttingDown,
        "putDown" => L::PutDown,
        "puttingAway" => L::PuttingAway,
        "putAway" => L::PutAway,
        _ => return None,
    })
}

/// An item reason by the schema's name (`ItemReason`).
fn item_reason(name: &str) -> Option<game_core::items::Reason> {
    use game_core::items::Reason as R;
    Some(match name {
        "pickedUp" => R::PickedUp,
        "bought" => R::Bought,
        "sold" => R::Sold,
        "borrowed" => R::Borrowed,
        "used" => R::Used,
        "putBack" => R::PutBack,
        "broke" => R::Broke,
        "event" => R::Event,
        "script" => R::Script,
        "sequence" => R::Sequence,
        "museumTrade" => R::MuseumTrade,
        "museumReturn" => R::MuseumReturn,
        _ => return None,
    })
}

fn pause_tab(tab: pause_menu::Page) -> J {
    match tab {
        pause_menu::Page::Stock(name) => J::from(name),
        pause_menu::Page::Mod { owner, id, label } => json!({ "owner": owner, "id": id, "label": label }),
    }
}

/// What the fake build has changed (another version, or a site it lacks now): the features asked again.
fn build_changed(services: Option<&Services>) {
    if let Some(s) = services {
        s.features_changed();
    }
}

/// One call of the fake game's.
fn call(g: &mut Game, services: Option<&Services>, main: Option<&MainThread>, op: &str, a: &J) -> Result<J, String> {
    if let Some(r) = super::beside::call(g, op, a) {
        return r;
    }
    let started = matches!(g.started, Some(Ok(())));
    match op {
        "frame" => Ok(json!(g.world.frame)),
        "time" => Ok(json!(g.world.ns as f64 / 1e9)),
        "info" => {
            let manifest = api::manifest::file::read(&g.root, usize::MAX)
                .ok()
                .flatten()
                .and_then(|f| f.value().ok())
                .unwrap_or(J::Null);
            Ok(json!({ "id": g.id, "modDir": g.root.to_string_lossy(), "manifest": manifest }))
        }
        "status" => Ok(json!({
            "started": g.started.is_some() || (g.off && g.off_began),
            "off": g.off,
            "error": g.started.as_ref().and_then(|s| s.as_ref().err()),
            "stopped": g.stopped,
        })),
        // (the game starts its mod at its next step, whatever asked)
        "start" => Ok(J::Null),
        "stop" => {
            g.stop_wanted = true;
            Ok(J::Null)
        }
        // (its switch, before the start (game.switches) or the player's in the Mods tab: off, it
        // stops and is not started again; on, it starts at the next step as at the game's start)
        "switch" => {
            let on = a.as_bool().ok_or("switch: true or false")?;
            if on {
                if g.off {
                    g.off = false;
                    g.off_began = false;
                    g.started = None;
                    g.stopped = None;
                    g.stop_wanted = false;
                }
            } else {
                g.off = true;
                g.stop_wanted = g.started.as_ref().is_some_and(Result::is_ok) && g.stopped.is_none();
            }
            Ok(J::Null)
        }
        "hostOs" => Ok(J::from(if cfg!(windows) { "windows" } else { "other" })),
        "ipcPid" => {
            let pid = a.as_u64().and_then(|p| u32::try_from(p).ok()).and_then(std::num::NonZeroU32::new);
            let pid = pid.ok_or("game.ipc.pid: a whole number, 1 to 4294967295")?;
            api::services::Services::set_fake_ipc_pid(Some(pid));
            Ok(J::Null)
        }
        "dt" => {
            g.dt = match a.as_f64() {
                None => None,
                Some(dt) if dt.is_finite() && (0.0..=3600.0).contains(&dt) => Some(dt),
                Some(dt) => return Err(format!("frames(n, {{ dt }}): dt is seconds, 0 to 3600, not {dt}")),
            };
            Ok(J::Null)
        }
        "dev" => {
            g.dev = a.as_bool().unwrap_or(false);
            if let Some(s) = services {
                s.set_dev_mode(g.dev);
            }
            Ok(J::Null)
        }
        "enterMap" => {
            let map = str_of(&a["map"], "enterMap(map): the map")?;
            g.world.set_map(map);
            g.world.set_child(a["age"].as_str() != Some("adult"));
            g.world.set_hours(a["timeOfDay"].as_f64().unwrap_or(12.0));
            g.world.set_mode(Mode::Play);
            g.world.set_link(true);
            Ok(J::Null)
        }
        "gameStarted" => {
            let at = a.as_i64().ok_or("game.gameStarted: Unix seconds, a whole number")?;
            api::services::time::set_game_started(at);
            Ok(J::Null)
        }
        "setVersion" => {
            let longshot = a["longshot"].as_str().map_or_else(host_sys::info::version, str::to_owned);
            let build = a["gameBuild"].as_str().map_or_else(host_sys::info::build_id, str::to_owned);
            host_sys::fake::set_build(&longshot, &build);
            build_changed(services);
            Ok(J::Null)
        }
        "toTitle" => {
            g.world.set_mode(Mode::Title);
            g.world.set_link(false);
            // (no lock-on and nothing for Navi to attend to on the title: back in play, both are set again)
            g.world.set_target(None);
            g.world.set_attention(None, 0);
            Ok(J::Null)
        }
        "setState" => {
            if let Some(m) = a.get("map") {
                g.world.set_map(m.as_str().unwrap_or(""));
            }
            if let Some(age) = a.get("age").and_then(J::as_str) {
                g.world.set_child(age != "adult");
            }
            if let Some(h) = a.get("timeOfDay").and_then(J::as_f64) {
                g.world.set_hours(h);
            }
            if let Some(m) = a.get("mode").and_then(J::as_str) {
                let mode = Mode::by_name(m).ok_or_else(|| format!("setState: \"{m}\" is no mode of GameState"))?;
                g.world.set_mode(mode);
            }
            // (the game's own load flag alone, as at the title while a save loads: after the mode, which sets it too)
            if let Some(l) = a.get("loading").and_then(J::as_bool) {
                g.world.set_loading(l);
            }
            Ok(J::Null)
        }
        "setPlayer" => {
            if a.is_null() {
                g.world.set_link(false);
                return Ok(J::Null);
            }
            g.world.set_link(true);
            if let Some(p) = a.get("position") {
                let was = g.world.position();
                g.world.set_position([
                    f32_of(p.get("x"), was[0]),
                    f32_of(p.get("y"), was[1]),
                    f32_of(p.get("z"), was[2]),
                ]);
            }
            // (the top of a jump he is in: after his position, which puts it at his y as he stands)
            if let Some(y) = a.get("airPeakY").and_then(J::as_f64) {
                g.world.set_air_peak(y as f32);
            }
            for (key, flag) in [
                ("life", World::LIFE),
                ("maxLife", World::MAX_LIFE),
                ("rupees", World::RUPEES),
                ("maxRupees", World::MAX_RUPEES),
            ] {
                if let Some(n) = a.get(key).and_then(J::as_f64) {
                    g.world.set_number(flag, n as i64);
                }
            }
            // (his update seen again after his fields: what it samples (his air peak) is theirs at the first read,
            //  before a frame passes; the call above put him there first, so a position given in part keeps the rest)
            g.world.set_link(true);
            // (his tokens and pieces of heart, as the game counts them every 2 s: counted at once here; a count not
            //  given is kept, and null is not counted)
            if a.get("skulltulas").is_some() || a.get("heartPieces").is_some() {
                let was = game_core::player::read();
                let count = |key: &str, was: Option<i64>| match a.get(key) {
                    Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()),
                    None => was.and_then(|n| u32::try_from(n).ok()),
                };
                game_core::player::progress(count("skulltulas", was.tokens), count("heartPieces", was.pieces));
            }
            Ok(J::Null)
        }
        "setFlag" => {
            let name = &flag_name(g, str_of(&a["name"], "setFlag(name, value): the name")?, "setFlag")?;
            let v = &a["value"];
            let array = match a["kind"].as_str() {
                Some("boolarray") => Some(game_core::flags::ArrayKind::Bool),
                Some("intarray") => Some(game_core::flags::ArrayKind::Int),
                Some("enumarray") => Some(game_core::flags::ArrayKind::Enum),
                Some("uintarray") => Some(game_core::flags::ArrayKind::UInt),
                _ => None,
            };
            if let Some(kind) = array {
                // (each value as the game stores it: a switch 0 or 1, a number, an enum value's name hashed)
                let values = v
                    .as_array()
                    .ok_or("setFlag(name, values, { kind }): an array flag's values are a list")?
                    .iter()
                    .map(|x| match x {
                        J::Bool(b) => i64::from(*b),
                        J::String(s) => i64::from(game_core::flags::hash(s.as_bytes())),
                        _ => x.as_f64().unwrap_or(0.0) as i64,
                    })
                    .collect::<Vec<_>>();
                if !g.world.set_array(name, kind, &values) {
                    return Err(format!(
                        "setFlag(\"{name}\"): the fake game holds {} flags of a kind, {} values an array",
                        super::world::FLAGS,
                        super::world::ARRAY_VALUES
                    ));
                }
                return Ok(J::Null);
            }
            let n = v.as_f64();
            let value = match (a["kind"].as_str(), v) {
                // (a kind named: the container the flag is in, as the game's flag list has it)
                (Some("bool"), _) => FlagValue::Bool(v.as_bool().unwrap_or_else(|| n.is_some_and(|n| n != 0.0))),
                (Some("int"), _) => FlagValue::Int(n.unwrap_or(0.0) as i32),
                // (a value's name is its hash, as the game stores it)
                (Some("enum"), J::String(s)) => FlagValue::Enum(game_core::flags::hash(s.as_bytes())),
                (Some("enum"), _) => FlagValue::Enum(n.unwrap_or(0.0) as u32),
                (Some("uint"), _) => FlagValue::UInt(n.unwrap_or(0.0) as u32),
                (Some("float"), _) => FlagValue::Float(n.unwrap_or(0.0) as f32),
                (Some("text"), _) => FlagValue::Text(v.as_str().unwrap_or("").to_owned()),
                (Some(k), _) => return Err(format!("setFlag(name, value, {{ kind }}): no kind \"{k}\"")),
                (None, J::Bool(b)) => FlagValue::Bool(*b),
                (None, J::String(s)) => FlagValue::Text(s.clone()),
                (None, J::Number(n)) if n.as_i64().is_some_and(|i| i32::try_from(i).is_ok()) => {
                    FlagValue::Int(n.as_i64().and_then(|i| i32::try_from(i).ok()).unwrap_or(0))
                }
                (None, J::Number(n)) => FlagValue::Float(n.as_f64().unwrap_or(0.0) as f32),
                _ => return Err(format!("setFlag(\"{name}\", value): a boolean, a number or a string")),
            };
            if !g.world.set_flag(name, &value) {
                return Err(format!(
                    "setFlag(\"{name}\"): the fake game holds {} flags of a kind",
                    super::world::FLAGS
                ));
            }
            Ok(J::Null)
        }
        "flag" => {
            let given = str_of(a, "flag(name): the name")?;
            let Some(name) = api::services::game::flag_name(&ModId::new(g.id.as_str()), given) else {
                return Ok(J::Null);
            };
            Ok(match g.world.flag(&name) {
                None => J::Null,
                // (a switch reads 0 or 1, as flags.get gives it)
                Some(FlagValue::Bool(b)) => json!(u8::from(b)),
                Some(FlagValue::Enum(n) | FlagValue::UInt(n)) => json!(n),
                Some(FlagValue::Int(n)) => json!(n),
                Some(FlagValue::Float(f)) => json!(f),
                Some(FlagValue::Text(t)) => json!(t),
            })
        }
        "skipCutscenes" => {
            // (the player's Debug > Skip cinematics, as game.skipsCutscenes reads it)
            host_sys::settings_link::fake_skip_cinematics(a.as_bool() == Some(true));
            Ok(J::Null)
        }
        "playSong" => {
            // (as the ocarina's site tells a recognised song: the bound flags set at once, songPlayed at the next frame)
            let name = str_of(&a["song"], "playSong(song): the song")?;
            let song = api::bindings::Song::ALL.iter().position(|s| s.name() == name).ok_or_else(|| {
                format!("playSong(\"{name}\"): no song by that name (zeldasLullaby, sunsSong, preludeOfLight, ...)")
            })?;
            let sung = match a["source"].as_str() {
                Some("buttons") => false,
                Some("microphone") => true,
                other => {
                    return Err(format!("playSong(song, {{ source }}): \"buttons\" or \"microphone\", not {other:?}"));
                }
            };
            game_core::ocarina::tell(game_core::ocarina::Song { song: song as u8, sung });
            Ok(J::Null)
        }
        "revoke" | "grant" => {
            let on = op == "grant";
            for p in names(a) {
                if on {
                    g.grants.insert(p.clone());
                } else {
                    g.grants.remove(&p);
                }
                if started && let Some(s) = services {
                    // (as the player switches it in the Mods tab: applied at the next frame, permissions.changed told)
                    let _ = s.perms.borrow_mut().switch(&g.id, &p, on, false);
                }
            }
            Ok(J::Null)
        }
        "granted" => Ok(json!(g.grants.iter().collect::<Vec<_>>())),
        "systemMod" => {
            let name = str_of(&a["name"], "systemMod(name): the system mod's name")?;
            let m = g.systems.iter_mut().find(|m| m.name == name).ok_or_else(|| {
                format!(
                    "systemMod(\"{name}\"): the mod names no system/{name} in its dependencies, or this build has none"
                )
            })?;
            if a["off"].as_bool() == Some(true) {
                if started {
                    return Err("systemMod(name, { off: true }): before the game starts".into());
                }
                m.off = true;
            }
            Ok(json!({ "id": m.id }))
        }
        "systemSetting" => {
            let name = str_of(&a["name"], "systemMod(name): the name")?;
            let key = str_of(&a["id"], "setting(id): the id")?;
            let m = g.systems.iter().find(|m| m.name == name).ok_or("systemMod: no such system mod")?;
            let (Some(s), Some(main)) = (services, main) else { return Ok(J::Null) };
            let text = s
                .settings
                .borrow()
                .get(main, &s.storage.borrow(), &m.id, &m.manifest, key)
                .map_err(|e| format!("setting(\"{key}\"): {}", e.message))?;
            serde_json::from_str(&text).map_err(|e| e.to_string())
        }
        "systemSetSetting" => {
            let name = str_of(&a["name"], "systemMod(name): the name")?;
            let key = str_of(&a["id"], "setSetting(id, value): the id")?.to_owned();
            let value = a["value"].to_string();
            let m = g.systems.iter_mut().find(|m| m.name == name).ok_or("systemMod: no such system mod")?;
            no_button(&m.manifest, &key)?;
            // (after fresh(), before the next frame: the new game's, set at its start, as the player's before it starts)
            match (started && !g.restart_wanted && !m.off, services) {
                (true, Some(s)) => {
                    let man = Arc::clone(&m.manifest);
                    let ok = s.settings.borrow_mut().player_set(
                        &mut s.storage.borrow_mut(),
                        &m.id,
                        &man,
                        &key,
                        Some(value.as_str()),
                        true,
                    );
                    if !ok {
                        return Err(format!(
                            "setSetting(\"{key}\", {value}): not one of the setting's values, or its row is locked"
                        ));
                    }
                }
                _ => {
                    // (after fresh(): refused at once, as in play, though set at the new game's start)
                    if started && !api::settings::Settings::player_value_ok(&m.manifest, &key, &value) {
                        return Err(format!("setSetting(\"{key}\", {value}): not one of the setting's values"));
                    }
                    m.settings_waiting.push((key, value))
                }
            }
            Ok(J::Null)
        }
        "setSetting" => {
            let id = str_of(&a["id"], "setSetting(id, value): the id")?;
            let value = a["value"].to_string();
            no_button(&g.manifest, id)?;
            // (after fresh(), before the next frame: the new game's, set at its start, as the player's before it starts)
            match (started && !g.restart_wanted, services) {
                (true, Some(s)) => {
                    let m = s.manifest(&g.id).ok_or("setSetting: the mod has no manifest")?;
                    let ok = s.settings.borrow_mut().player_set(
                        &mut s.storage.borrow_mut(),
                        &g.id,
                        &m,
                        id,
                        Some(value.as_str()),
                        true,
                    );
                    if !ok {
                        return Err(format!(
                            "setSetting(\"{id}\", {value}): not one of the setting's values, or its row is locked"
                        ));
                    }
                }
                _ => {
                    // (after fresh(): refused at once, as in play, though set at the new game's start)
                    let man = services.and_then(|s| s.manifest(&g.id));
                    if started && man.is_some_and(|m| !api::settings::Settings::player_value_ok(&m, id, &value)) {
                        return Err(format!("setSetting(\"{id}\", {value}): not one of the setting's values"));
                    }
                    g.settings_waiting.push((id.to_owned(), value))
                }
            }
            Ok(J::Null)
        }
        "pressSetting" => {
            // (a press is told to the mod that runs and never kept, so none before its start)
            let id = str_of(a, "pressSetting(id): the id")?;
            let s = services.filter(|_| started && !g.restart_wanted).ok_or_else(|| {
                format!("pressSetting(\"{id}\"): the mod does not run yet: call start() or frames() first")
            })?;
            let pressed = s.settings.borrow_mut().press(&s.storage.borrow(), &g.id, id);
            pressed.map_err(|why| format!("pressSetting(\"{id}\"): {why}"))?;
            Ok(J::Null)
        }
        "systemPressSetting" => {
            let name = str_of(&a["name"], "systemMod(name): the name")?;
            let key = str_of(&a["id"], "pressSetting(id): the id")?;
            let m = g.systems.iter().find(|m| m.name == name).ok_or("systemMod: no such system mod")?;
            let s = services.filter(|_| started && !g.restart_wanted && !m.off).ok_or_else(|| {
                format!("pressSetting(\"{key}\"): the mod does not run yet: call start() or frames() first")
            })?;
            let pressed = s.settings.borrow_mut().press(&s.storage.borrow(), &m.id, key);
            pressed.map_err(|why| format!("pressSetting(\"{key}\"): {why}"))?;
            Ok(J::Null)
        }
        "padRouteOf" => {
            // (the controller speaker's route of one of the game's sounds, every mod's routes as the host would ask)
            let archive = str_of(&a["archive"], "padRouteOf(archive, asset): the archive")?;
            let asset = str_of(&a["asset"], "padRouteOf(archive, asset): the asset")?;
            let Some(s) = services else { return Ok(J::Null) };
            let routes = s.pad_routes();
            let slot = api::services::pad_routes::route_of(&routes, archive, asset);
            let mode = |m: u8| ["tv", "pad", "both"].get(usize::from(m)).copied().unwrap_or("tv");
            Ok(routes
                .iter()
                .find(|r| r.slot == slot && slot != 0)
                .map_or(J::Null, |r| json!({ "mod": r.owner, "mode": mode(r.mode), "rumble": r.rumble })))
        }
        "soundGain" => {
            // (the mod's Sound volume as the gain its sounds load with: the Audio tab's curve, 100% until set)
            let Some(s) = services.filter(|_| started) else { return Ok(json!(1.0)) };
            let Some(m) = s.manifest(&g.id) else { return Ok(json!(1.0)) };
            Ok(json!(s.settings.borrow().sound_volume(&s.storage.borrow(), &g.id, m.version)))
        }
        "setting" => {
            let id = str_of(a, "setting(id): the id")?;
            let (Some(s), Some(main)) = (services, main) else { return Ok(J::Null) };
            let Some(m) = s.manifest(&g.id) else {
                return Err("setting(): the mod has not started".into());
            };
            let text = s
                .settings
                .borrow()
                .get(main, &s.storage.borrow(), &g.id, &m, id)
                .map_err(|e| format!("setting(\"{id}\"): {}", e.message))?;
            serde_json::from_str(&text).map_err(|e| e.to_string())
        }
        "optionsLine" => {
            use api::settings::OptionsFile as _;
            let key = str_of(a, "optionsLine(key): the key")?;
            Ok(OPTIONS.with(|o| o.borrow().line(key)).map_or(J::Null, J::String))
        }
        "setOptionsLine" => {
            use api::settings::OptionsFile as _;
            let key = str_of(&a["key"], "setOptionsLine(key, text): the key")?;
            let text = str_of(&a["text"], "setOptionsLine(key, text): the text")?;
            OPTIONS.with(|o| o.borrow().set_line(key, text));
            Ok(J::Null)
        }
        "menuRow" => {
            // (the row of the game's menu one of the mod's settings with a place is, as the settings point last made it)
            let id = str_of(a, "menuRow(id): the id")?;
            let Some(s) = services else { return Ok(J::Null) };
            let rows = s.settings.borrow().menu().rows();
            let Some(r) = rows.iter().find(|r| r.mod_id == g.id && r.key == id) else { return Ok(J::Null) };
            let hints: Vec<&str> = match &r.kind {
                api::settings::SettingKind::Choice { hints, .. } => hints.to_vec(),
                _ => Vec::new(),
            };
            Ok(json!({
                "tab": r.section.tab, "section": r.section.heading, "order": r.section.order,
                "after": r.section.after, "before": r.section.before, "label": r.label, "text": r.text,
                "shown": r.shown, "presetExempt": r.preset_exempt, "hints": hints, "locked": r.locked,
            }))
        }
        "setActor" => {
            let key = str_of(&a["key"], "setActor(key, actor): the key")?;
            let s = &a["spec"];
            let text = |k: &str| s.get(k).and_then(J::as_str).map(str::to_owned);
            let life = |k: &str| {
                s.get(k).map(|v| v.as_f64().map(|n| n.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32))
            };
            let vec3 = |k: &str| {
                s.get(k)
                    .filter(|v| v.is_object())
                    .map(|v| [f32_of(v.get("x"), 0.0), f32_of(v.get("y"), 0.0), f32_of(v.get("z"), 0.0)])
            };
            let rotation = s.get("rotation").filter(|v| v.is_object()).map(|v| {
                let n = |k: &str| v.get(k).and_then(J::as_f64).unwrap_or(0.0);
                [n("yaw"), n("pitch"), n("roll")]
            });
            let visible = s.get("visible").map(J::as_bool);
            let movable = s.get("movable").and_then(J::as_bool);
            let lift = match s.get("lift").and_then(J::as_str) {
                None => None,
                Some(name) => Some(lift_of(name).ok_or_else(|| format!("setActor: \"{name}\" is no lift state"))?),
            };
            // (given, a whole number from 0 to 4294967295; null is refused too, as JSON writes NaN and the infinities
            // as null: only a serial left out is none)
            let serial = match s.get("serial") {
                None => None,
                Some(n) => Some(
                    n.as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or("setActor: serial, a whole number from 0 to 4294967295")?,
                ),
            };
            let spec = ActorSpec {
                visible,
                movable,
                type_name: text("type"),
                file: text("file"),
                life: life("life"),
                max_life: life("maxLife"),
                position: vec3("position"),
                rotation,
                scale: vec3("scale"),
                body: s.get("body").and_then(J::as_bool),
                velocity: vec3("velocity"),
                lift,
                thrown_velocity: vec3("thrownVelocity"),
                serial,
            };
            g.world.set_actor(key, &spec);
            Ok(J::Null)
        }
        "setTarget" => {
            // (what Link is locked on to: an actor's key, or null for nothing)
            let key = a.as_str();
            if !a.is_null() && key.is_none() {
                return Err("setTarget(key): an actor's key, or null".into());
            }
            if !g.world.set_target(key) {
                return Err(format!("setTarget: no actor {:?} (setActor first)", key.unwrap_or_default()));
            }
            Ok(J::Null)
        }
        "lockOn" => {
            // (the game locking Link on: its candidates' keys, its own first first; the key locked on to)
            let Some(list) = a.as_array() else { return Err("lockOn(keys): a list of actors' keys".into()) };
            let mut keys = Vec::with_capacity(list.len());
            for k in list {
                keys.push(k.as_str().ok_or("lockOn(keys): a list of actors' keys")?.to_owned());
            }
            Ok(g.world.lock_on(&keys)?.map_or(J::Null, J::String))
        }
        "setAttention" => {
            // (what Navi attends to: an actor's key, or null for nothing, and the game's kind for it)
            let key = a.get("key").and_then(J::as_str);
            if a.get("key").is_none_or(|k| !k.is_null() && !k.is_string()) {
                return Err("setAttention(key, kind?): an actor's key, or null".into());
            }
            let kind = match a.get("kind") {
                None | Some(J::Null) => 1,
                Some(k) => match k.as_u64().and_then(|k| u32::try_from(k).ok()) {
                    Some(k) => k,
                    None => return Err("setAttention(key, kind?): the kind, a whole number from 0".into()),
                },
            };
            if !g.world.set_attention(key, kind) {
                return Err(format!("setAttention: no actor {:?} (setActor first)", key.unwrap_or_default()));
            }
            Ok(J::Null)
        }
        "actorWrites" => Ok(J::Array(g.world.actor_writes.clone())),
        "hostLogs" => {
            // (the game's own log, the host's: what Longshot says of the mods, as the player's log file has it)
            let lines = host_sys::fake::log_lines().into_iter().map(|(level, text)| {
                let level = match level {
                    host_sys::log::Level::Error => "error",
                    host_sys::log::Level::Warn => "warn",
                    host_sys::log::Level::Info => "info",
                    _ => "debug",
                };
                json!({ "level": level, "text": text })
            });
            Ok(J::Array(lines.collect()))
        }
        "rules" => Ok(json!(World::life_rules())),
        "spawned" => {
            // (what the spawner made, by the test's keys: the live with the key the mod was given (its handle as the
            // actors list has it), and the ended with why)
            let mut live = Vec::new();
            let mut ended = Vec::new();
            for (k, ty, why) in &g.world.spawns {
                match why {
                    Some(w) => ended.push(json!({ "testKey": k, "key": null, "type": ty, "why": w })),
                    None => {
                        let Some(actor) = g.world.actor(k) else { continue };
                        let listed = main.and_then(|m| {
                            (0..game_core::actors::count(m))
                                .filter_map(|i| game_core::actors::at(m, i))
                                .find(|a| a.address == actor.address)
                        });
                        let key = listed.as_ref().map(|a| format!("{}.{}", a.handle.id, a.handle.generation));
                        let pos = listed.as_ref().and_then(|a| a.pos).unwrap_or([0.0; 3]);
                        let rot = listed
                            .as_ref()
                            .and_then(|a| a.rot)
                            .and_then(|r| game_core::actors::rotation_to_angles(&r))
                            .map_or(json!(null), |r| json!({ "yaw": r.yaw, "pitch": r.pitch, "roll": r.roll }));
                        live.push(json!({
                            "testKey": k, "key": key, "type": ty,
                            "position": { "x": pos[0], "y": pos[1], "z": pos[2] },
                            "rotation": rot, "state": "made",
                        }));
                    }
                }
            }
            Ok(json!({ "live": live, "ended": ended }))
        }
        "memMap" => {
            let at = a["at"].as_u64().ok_or("memory.map(address, ...): the address")?;
            let bytes: Vec<u8> = match &a["bytes"] {
                J::Number(n) => vec![0; usize::try_from(n.as_u64().unwrap_or(0)).unwrap_or(0).min(64 << 20)],
                J::Array(b) => b.iter().map(|x| x.as_u64().and_then(|x| u8::try_from(x).ok()).unwrap_or(0)).collect(),
                _ => return Err("memory.map(address, sizeOrBytes): a size or the bytes".into()),
            };
            let kind = a["kind"].as_str().unwrap_or("data");
            let kind = super::memory::kind_of(kind).ok_or_else(|| format!("memory.map: no kind \"{kind}\""))?;
            g.memory.map(at, bytes, kind);
            Ok(J::Null)
        }
        "memUnmap" => {
            g.memory.unmap(a.as_u64().ok_or("memory.unmap(address): the address")?);
            Ok(J::Null)
        }
        "memPoke" => {
            let at = a["at"].as_u64().ok_or("memory.poke(address, bytes): the address")?;
            let b: Vec<u8> = names_u8(&a["bytes"]);
            if !g.memory.poke(at, &b) {
                return Err(format!("memory.poke: 0x{at:x} is not mapped"));
            }
            Ok(J::Null)
        }
        "memPeek" => {
            let at = a["at"].as_u64().ok_or("memory.peek(address, length): the address")?;
            let n = usize::try_from(a["length"].as_u64().unwrap_or(0)).unwrap_or(0);
            Ok(g.memory.peek(at, n).map_or(J::Null, |b| json!(b)))
        }
        "hasFeature" => Ok(json!(
            services.is_some_and(|s| s.feature_by_name(str_of(a, "hasFeature(name): the name").unwrap_or("")))
        )),
        "showText" => {
            g.world.show_text(str_of(a, "showText(text): the text")?);
            Ok(J::Null)
        }
        "texts" => Ok(J::Array(g.world.texts.clone())),
        "allowGrappleBounces" | "allowGrappleReach" => {
            let name = if op == "allowGrappleReach" { "rules.grappleReach.add" } else { "rules.grappleBounces.add" };
            if !g.previews.iter().any(|p| p == name) {
                g.previews.push(name.into());
            }
            if let Some(s) = services {
                s.set_previews_on(g.previews.clone());
            }
            Ok(J::Null)
        }
        "grappleReach" => {
            use game_core::grapple::{Tool, reach};
            let tool = match a["tool"].as_str() {
                Some("hookshot") => Tool::Hookshot,
                Some("longshot") => Tool::Longshot,
                _ => return Err("grappleReach: expected hookshot or longshot".into()),
            };
            let percent = if services.is_some_and(|s| s.feature_by_name("rules.grappleReach.add")) {
                reach::test_percent(tool)
            } else {
                100
            };
            Ok(J::from(percent))
        }
        "grappleContact" => {
            use game_core::grapple::{Tool, test_bounce};
            let tool = match a["tool"].as_str() {
                Some("hookshot") => Tool::Hookshot,
                Some("longshot") => Tool::Longshot,
                _ => return Err("grappleContact: expected hookshot or longshot".into()),
            };
            let link = a["link"].as_bool().ok_or("grappleContact: expected link to be a boolean")?;
            Ok(J::Bool(match a["result"].as_str() {
                Some("latch") => true,
                Some("bounce") => {
                    link && services.is_some_and(|s| s.feature_by_name("rules.grappleBounces.add")) && test_bounce(tool)
                }
                Some("miss" | "outOfRange" | "cancel" | "blocked" | "interaction") => false,
                _ => return Err("grappleContact: unknown result".into()),
            }))
        }
        "songbookPreview" => {
            let name = str_of(&a["song"], "songbookPreview: expected a song")?;
            let song = api::bindings::Song::ALL
                .iter()
                .position(|s| s.name() == name)
                .and_then(|i| u8::try_from(i).ok())
                .ok_or("songbookPreview: unknown song")?;
            let activation = a["activation"]
                .as_i64()
                .filter(|n| (1..(1_i64 << 53)).contains(n))
                .ok_or("songbookPreview: expected a positive safe integer activation")?;
            game_core::songbook::preview_started(activation, song);
            Ok(J::Null)
        }
        "allowTextShown" | "allowSongbookPreview" => {
            let feature = if op == "allowTextShown" { "game.textShown" } else { "game.songbookPreview" };
            if !g.previews.iter().any(|p| p == feature) {
                g.previews.push(feature.into());
            }
            if let Some(s) = services {
                s.set_previews_on(g.previews.clone());
            }
            Ok(J::Null)
        }
        "setGamePaused" => {
            if a.as_bool() != Some(true)
                && let Some(s) = services
            {
                s.equipment_page_left();
            }
            g.world.set_game_paused(a.as_bool().unwrap_or(false));
            Ok(J::Null)
        }
        "setGameHudShown" => {
            g.world.set_hud_shown(a.as_bool().unwrap_or(true));
            Ok(J::Null)
        }
        "paused" => Ok(json!(game_core::pause::held())),
        // (what the game reads each frame for the running mods: their cost to its frame while they only wait)
        "watched" => Ok(json!({
            "flags": game_core::watch::flags_count(main.ok_or("watched: off the main thread")?),
            "items": game_core::items::watching(),
        })),
        "hudHidden" => Ok(json!(!g.world.hud_shown())),
        // (the markers the game's own reader takes, before the world layer's count and distance; one refused: not there)
        "markers" => {
            let s = services.ok_or("markers: no game")?;
            let map = s.game_state_now().map;
            Ok(J::Array(
                s.markers(map.as_deref())
                    .into_iter()
                    .map(|m| json!({ "x": m.at[0], "y": m.at[1], "z": m.at[2], "map": m.map, "label": m.label }))
                    .collect(),
            ))
        }
        "lockOnHidden" => Ok(json!(game_core::hud::lock_on::hidden())),
        "actionPrompt" => Ok(game_core::action_prompt::shown()
            .map_or(J::Null, |(button, command)| json!({ "button": button, "command": command }))),
        // (the Insert menu: the renderer's declarations and the Mods tab a test gives, testing_game::menu)
        "menuDeclare" => super::menu::declare(services.ok_or("menu.declare: no game")?, &g.root, a),
        "menuSystemSettings" => super::menu::system_settings(&g.root, false),
        "menuUnplacedSettings" => super::menu::system_settings(&g.root, true),
        "menuSettingsTable" => super::menu::settings_table(&g.root),
        "menuSetRow" => super::menu::set_row(
            services.ok_or("menu.setRow: no game")?,
            main.ok_or("menu.setRow: off the main thread")?,
            a,
        ),
        "menuSetBinding" => super::menu::set_binding(a),
        "menuSetRecordings" => super::menu::set_recordings(a),
        "menuStatus" => super::menu::status(a),
        "menuAsked" => Ok(super::menu::asked(services)),
        "menuPagesTold" => Ok(super::menu::pages_told()),
        "uiPending" => {
            let id = api::call::ModId::new(a.as_str().unwrap_or_default());
            Ok(J::Bool(services.is_some_and(|s| s.ui_flush_pending(&id))))
        }
        "uiSettingsPage" => {
            let id = api::call::ModId::new(a.as_str().unwrap_or_default());
            let page = services.and_then(|s| s.ui_settings_page(&id));
            Ok(page.map_or(J::Null, |p| J::from(p.name())))
        }
        "menuReads" => Ok(super::menu::reads()),
        // (a cost test's ceiling is applied in the test, not here: it reduces scriptTime's frames itself (a median, or
        //  the least of several samples' most) and compares that with its ceiling times cpuScale, read once after the
        //  samples. cpuScale is cpu_ref's: a script's least thread CPU time now (fake.js runs it) over its calibrated
        //  REFERENCE_NS, at least 1, so it only ever loosens a ceiling)
        //  (refused where the tests run beside others, tests.rs's shards: there a CPU time says nothing of the mod)
        "cpuScale" if super::cpu_ref::refused() => Err(
            "game.cpuScale: this test times its CPU beside other tests: name it in tests.rs's TIMED, which runs alone"
                .into(),
        ),
        // (asked with nothing: a scale there is without timing, or null; then with fake.js's least time of the work)
        "cpuScale" => {
            Ok(a.as_i64().map(super::cpu_ref::scale_of).or_else(super::cpu_ref::untimed).map_or(J::Null, J::from))
        }
        "threadCpuNs" => Ok(J::from(host_sys::time::os_thread_cpu_ns())),
        // (an unoptimised build's script engine: its times are not the mod's cost, a ceiling set for the release's
        //  engine means nothing there)
        "optimized" => Ok(J::Bool(!cfg!(debug_assertions))),
        "scriptTime" => {
            // (the tested mod's script time each frame, ms, oldest first, and the most of them: the runtime's own count
            //  on the OS's thread CPU clock (Session::script_ns), so a thread switched out is not counted; no scaling)
            #[allow(clippy::cast_precision_loss)] // (a frame's ns: far below 2^52)
            let ms: Vec<f64> = g.script_ns.iter().map(|&n| n as f64 / 1e6).collect();
            let max = ms.iter().copied().fold(0.0, f64::max);
            Ok(json!({ "frames": ms, "maxMs": max }))
        }
        "menuOpen" => {
            host_sys::fake::set_renderer_option(1, i32::from(a.as_bool().unwrap_or(true)));
            Ok(J::Null)
        }
        "menuUpscaler" => {
            // (HOS_UPSCALER_*, as the renderer's status gives them)
            let n = match a.as_str() {
                _ if a.is_null() => 0,
                Some("dlss") => 1,
                Some("fsr") => 2,
                Some("xess") => 3,
                _ => return Err("menu.upscaler: \"dlss\", \"fsr\", \"xess\" or null".into()),
            };
            super::menu::with_status(|st| st.upscaler = n);
            Ok(J::Null)
        }
        "menuSetLang" => super::menu::set_lang(a),
        "menuSetGameLang" => {
            let code = str_of(a, "setGameLang(code): the code")?;
            // (one game language: content.read's own and longshot/i18n's)
            g.reader.set(&json!({ "language": code }));
            host_sys::fake::set_game_language(code, code);
            Ok(J::Null)
        }
        "menuPauseButtons" => Ok(J::from(game_core::pause_buttons::labels())),
        "menuPausePages" => Ok(J::Array(pause_menu::pages().into_iter().map(pause_tab).collect())),
        "menuActivePage" => Ok(pause_menu::active().map_or(J::Null, pause_tab)),
        "menuOpenPause" | "menuSelectPage" => {
            let (owner, id) = if let Some(stock) = a.as_str() {
                (None, stock)
            } else {
                let owner = match a.get("owner") {
                    Some(value) => str_of(value, "pause page owner")?,
                    None => g.id.as_str(),
                };
                (Some(owner), str_of(&a["id"], "pause page id")?)
            };
            let open = op == "menuOpenPause";
            pause_menu::select(open, owner, id)?;
            if let Some(s) = services {
                s.equipment_page_left();
            }
            if open {
                g.world.set_game_paused(true);
            }
            Ok(J::Null)
        }
        "menuClosePause" => {
            if let Some(s) = services {
                s.equipment_page_left();
            }
            pause_menu::close();
            g.world.set_game_paused(false);
            Ok(J::Null)
        }
        "menuPauseFooter" => {
            if pause_pages::active_page().is_none() {
                return Ok(J::Array(Vec::new()));
            }
            let Some(page) = pause_pages::hosted_page() else { return Ok(J::Array(Vec::new())) };
            Ok(J::Array(
                page.footer
                    .iter()
                    .filter(|a| a.visible)
                    .map(|action| {
                        let button = action.button.map(|b| super::input::BUTTONS[usize::from(b)]);
                        json!({ "label": action.label, "button": button, "enabled": action.enabled })
                    })
                    .collect(),
            ))
        }
        "menuPressFooter" => {
            let index =
                a.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or("pressFooter expects a nonnegative index")?;
            if let Some((visit, key)) = pause_menu::footer_target(index) {
                g.ui.click_pause_footer(visit, key);
            }
            Ok(J::Null)
        }
        "menuPressFooterButton" => {
            let button = match a.as_str() {
                Some(key @ ("a" | "x" | "y" | "zl" | "zr")) => key,
                _ => return Err("pressFooterButton expects a pause footer shortcut".into()),
            };
            if let Some(index) = super::input::BUTTONS.iter().position(|&b| b == button) {
                pause_menu::press_footer_button(index);
                // Resolve each read before another helper can change focus or the binding.
                g.ui.tick(&game_ui::input::Input::default());
            }
            Ok(J::Null)
        }
        "menuPreview" => super::menu::preview(a),
        "menuCaps" => super::menu::caps(a),
        "frameStats" => super::menu::stats(a),
        "frameStatsAsked" => Ok(super::menu::stats_asked()),
        "modsTabPut" => super::menu::put(a),
        "modsTabEdits" => Ok(super::menu::edits()),
        "titleMenuList" => {
            let flag = |k: &str| a.get(k).and_then(J::as_bool).unwrap_or(false);
            game_core::title_menu::entry::fake_list(flag("up"), flag("focused"));
            Ok(J::Null)
        }
        // (a game build with no entry for the title list's text boxes: a mod's title entry is off there)
        "titleMenuAllowEntry" => {
            if a.as_bool() == Some(false) {
                World::lack(game_core::locations::Location::ui_textBoxVtable);
            }
            build_changed(services);
            Ok(J::Null)
        }
        "titleMenuLabel" => Ok(game_core::title_menu::entry::wanted().map_or(J::Null, J::String)),
        "allowPause" | "allowHideHud" | "allowActionPrompt" => {
            use game_core::locations::Location;
            let lacking = a.as_bool() == Some(false);
            match op {
                "allowPause" if lacking => {
                    World::lack(Location::pause_request);
                    World::lack(Location::pause_release);
                }
                "allowHideHud" if lacking => World::lack(Location::pause_layerSetVisible),
                "allowActionPrompt" => game_core::action_prompt::lack_for_tests(lacking),
                _ => {}
            }
            build_changed(services);
            Ok(J::Null)
        }
        "allowHideLockOn" => {
            game_core::hud::lock_on::lack_for_tests(a.as_bool() == Some(false));
            build_changed(services);
            Ok(J::Null)
        }
        "audio" => {
            // (the mod's sounds and voices as the mixer holds them; a placed voice's actor by the test's key)
            let (Some(s), Some(main)) = (services, main) else {
                return Ok(json!({ "plays": [], "voices": [], "sounds": [] }));
            };
            let mut now = s.audio_of(main, &ModId::new(g.id.as_str()));
            for v in now["voices"].as_array_mut().into_iter().flatten() {
                let key = v["actor"].as_u64().and_then(|a| g.world.actor_key(a));
                v["actor"] = json!(key);
            }
            now["plays"] = J::Array(g.plays.clone());
            Ok(now)
        }
        "rewards" => {
            // (the rewards the game was given, by placement id: what each place drops now)
            let Some(t) = game_sites::rules::TableId::by_name("rewards.drop") else { return Ok(json!({})) };
            let list = game_sites::rules::with_published::<game_core::rewards::RewardTable, _>(t, |t| {
                t.map_or_else(Vec::new, |t| {
                    t.rewards().iter().map(|r| (format!("{:016x}", r.id), r.item.as_str().to_owned())).collect()
                })
            });
            Ok(J::Object(list.into_iter().map(|(k, v)| (k, J::String(v))).collect()))
        }
        "dropFor" => {
            // (the location as items.checked names it, "map/id", or the id alone)
            let location = str_of(&a["location"], "dropFor(location, item): the location")?;
            let item = str_of(&a["item"], "dropFor(location, item): the placement's own drop")?;
            let hex = location.rsplit('/').next().unwrap_or("");
            let id = u64::from_str_radix(hex, 16)
                .ok()
                .filter(|_| hex.len() == 16)
                .ok_or("dropFor(location): \"map/id\" or the id, 16 hex digits")?;
            Ok(json!(g.world.drop_for(id, item)))
        }
        "particleName" => {
            // (an effect's name as the game's effect links read it; the name of the one that plays)
            Ok(json!(g.world.particle_name(str_of(a, "particleName(name): the effect's name")?)))
        }
        "refuseSpawn" => {
            World::refuse_spawn(str_of(a, "refuseSpawn(name): the actor file's name")?);
            Ok(J::Null)
        }
        "attached" => Ok(g.world.attached()),
        "attachSlotsBusy" => Ok(json!(game_core::attach::busy(main.ok_or("attachSlotsBusy: off the main thread")?))),
        "bones" => {
            let key = str_of(a, "bones(key): the actor's key")?;
            g.world.bones(key).ok_or_else(|| format!("bones: no actor {key:?} (setActor first)"))
        }
        "animation" => {
            let key = str_of(a, "animation(key): the actor's key")?;
            g.world.animation(key).ok_or_else(|| format!("animation: no actor {key:?} (setActor first)"))
        }
        "setSounds" => {
            let key = str_of(&a["key"], "setSounds(key, keys): the actor's key")?;
            let keys: Vec<String> = a
                .get("keys")
                .and_then(|n| n.as_array())
                .ok_or("setSounds(key, keys): keys is a list of strings")?
                .iter()
                .map(|n| n.as_str().map(str::to_owned).ok_or("setSounds(key, keys): keys is a list of strings"))
                .collect::<Result<_, _>>()?;
            g.world.set_sounds(key, &keys)?;
            Ok(J::Null)
        }
        "setFaces" => {
            let key = str_of(&a["key"], "setFaces(key, names): the actor's key")?;
            let names: Vec<String> = a
                .get("names")
                .and_then(|n| n.as_array())
                .ok_or("setFaces(key, names): names is a list of strings")?
                .iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect();
            if !g.world.set_faces(key, &names) {
                return Err(format!("setFaces: no actor {key:?} (setActor first)"));
            }
            Ok(J::Null)
        }
        "playAnimation" => {
            let key = str_of(&a["key"], "playAnimation(key, slot, name): the actor's key")?;
            let slot = a
                .get("slot")
                .and_then(J::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or("playAnimation: slot is a whole number")?;
            let name = a.get("name").and_then(J::as_str).ok_or("playAnimation: name is a string")?;
            let blend = a.get("blend").and_then(J::as_f64).map(|b| b as f32);
            let played = g
                .world
                .play_animation(key, slot, name, blend)
                .ok_or_else(|| format!("playAnimation: no actor {key:?} (setActor first)"))?;
            Ok(J::Bool(played))
        }
        "holdActor" => {
            let key = str_of(a, "holdActor(key): the actor's key")?;
            if !g.world.hold_actor(key) {
                return Err(format!("holdActor: no actor {key:?} (setActor first)"));
            }
            Ok(J::Null)
        }
        "answers" => {
            let name = str_of(a, "answers(query): the query's name")?;
            g.world.answers(name).map(J::Object).ok_or_else(|| format!("answers(\"{name}\"): no such query"))
        }
        "rulesPublished" => Ok(json!(g.world.rules_published)),
        // (Link's speed rate as his update takes it: the Cheats mod's Movement speed times a mod's player.setSpeedRate)
        "speedRate" => Ok(json!(game_core::debug::speed_rate())),
        // (Link's gait as the speed sites would class it, from now: player.state().gait, and the rate for it)
        "setGait" => {
            use game_core::debug::Gait;
            let gait = match a.as_str() {
                None if a.is_null() => None,
                Some("walk") => Some(Gait::Walk),
                Some("run") => Some(Gait::Run),
                Some("sprint") => Some(Gait::Sprint),
                _ => return Err("setGait(gait): \"walk\", \"run\", \"sprint\" or null".into()),
            };
            game_core::debug::set_gait_for_test(gait);
            Ok(J::Null)
        }
        // (Link's roll: the player's own begun or any ended, whether the game lets him, and the one under way)
        "setRolling" => {
            let on = a.as_bool().ok_or("setRolling(rolling): true or false")?;
            g.world.set_roll(on.then_some(None));
            Ok(J::Null)
        }
        "allowRoll" => {
            g.world.can_roll = a.as_bool().ok_or("allowRoll(can): true or false")?;
            Ok(J::Null)
        }
        "roll" => Ok(g.world.roll().map_or(
            J::Null,
            |yaw| json!({ "direction": yaw.map(|y| (f64::from(y.to_degrees()) * 1000.0).round() / 1000.0) }),
        )),
        "allowEquipmentCards" => {
            for name in ["items.equipmentConfirmed", "items.setClearOnReselect"] {
                if !g.previews.iter().any(|p| p == name) {
                    g.previews.push(name.into());
                }
            }
            if let Some(s) = services {
                s.set_previews_on(g.previews.clone());
            }
            Ok(J::Null)
        }
        "confirmEquipment" => {
            let item = str_of(a, "confirmEquipment: expected an actor name")?;
            let s = services.ok_or("confirmEquipment: wait for a frame with the mod running")?;
            if !s.feature_by_name("items.equipmentConfirmed") && !s.feature_by_name("items.setClearOnReselect") {
                return Err("confirmEquipment: call allowEquipmentCards first".into());
            }
            let Some(card) = g.world.confirm_equipment(item) else { return Ok(J::Bool(false)) };
            s.equipment_card(card);
            Ok(J::Bool(true))
        }
        // (what Link wears in a slot: its PlayerStatus flag, and for the accessory and the boots whether it is on)
        "setEquipment" => {
            const SLOTS: [&str; 5] = ["weapon", "shield", "tunic", "accessory", "boots"];
            let usage = "setEquipment(slot, item, { worn }): slot one of weapon, shield, tunic, accessory, boots; item \
                         an actor's name or null";
            let slot = a["slot"].as_str().and_then(|s| SLOTS.iter().position(|n| *n == s)).ok_or(usage)?;
            let item = match &a["item"] {
                J::Null => "",
                J::String(s) if s.len() < 64 => s.as_str(),
                _ => return Err(usage.into()),
            };
            let worn = a["worn"].as_bool().unwrap_or(true);
            g.world.set_equipment(slot, item, worn);
            Ok(J::Null)
        }
        // (Link's lock-on held invalid now, as the game reads it: a mod's player.blockLockOn)
        "lockOnBlocked" => Ok(json!(g.world.lock_on_blocked())),
        // (Link's active custom attention scoring weights from player.setAttentionScoring, or null)
        "attentionScoring" => Ok(json!(game_core::player::attention_scoring().map(|s| json!({
            "angleWeight": s.angle_weight,
            "distanceWeight": s.distance_weight,
            "maxAngle": s.max_angle,
            "lineWeight": s.line_weight,
            "rangeScale": s.range_scale,
            "maxDistance": s.max_distance,
            "nativePriorityWeight": s.native_priority_weight,
            "hysteresisScale": s.hysteresis_scale,
            "receiverOwnedMode": match s.receiver_owned_mode {
                game_core::player::ReceiverOwnedMode::Keep => "keep",
                game_core::player::ReceiverOwnedMode::ExpandRange => "expandRange",
                game_core::player::ReceiverOwnedMode::Full => "full",
            },
        })))),
        // (the navmesh nav.closest is answered from: flat areas, each { min: {x, z}, max: {x, z}, y }; null, none)
        "navmesh" => {
            let areas = match a {
                J::Null => None,
                J::Array(list) => {
                    let num = |v: &J, k: &str, what: &str| {
                        v.get(k)
                            .and_then(J::as_f64)
                            .filter(|n| n.is_finite())
                            .map(|n| n as f32)
                            .ok_or_else(|| format!("navmesh(areas): an area's {what} is a number"))
                    };
                    let mut out = Vec::new();
                    for v in list {
                        let (lo, hi) = (v.get("min").unwrap_or(&J::Null), v.get("max").unwrap_or(&J::Null));
                        let min = [num(lo, "x", "min.x")?, num(lo, "z", "min.z")?];
                        let max = [num(hi, "x", "max.x")?, num(hi, "z", "max.z")?];
                        if min[0] > max[0] || min[1] > max[1] {
                            return Err("navmesh(areas): an area's min is at or below its max".into());
                        }
                        out.push(game_core::nav::TestArea { min, max, y: num(v, "y", "y")? });
                    }
                    Some(out)
                }
                _ => return Err("navmesh(areas): a list of { min: {x, z}, max: {x, z}, y }, or null".into()),
            };
            game_core::nav::set_test_navmesh(areas);
            build_changed(services);
            Ok(J::Null)
        }
        "writes" => {
            // (the game's trace of the mod's flag writes, oldest first: what became of each)
            let Some(s) = services else { return Ok(json!([])) };
            let mut list: Vec<J> = s
                .write_trace()
                .into_iter()
                .filter(|w| w.mod_id.as_str() == g.id)
                .map(|w| {
                    let result = match w.status {
                        api::services::writes::WriteStatus::Ok => "ok".to_owned(),
                        api::services::writes::WriteStatus::Later => "later".to_owned(),
                        api::services::writes::WriteStatus::Refused(c) => {
                            format!("{}Error", c.name().trim_end_matches("Error"))
                        }
                    };
                    json!({ "call": w.call, "flag": w.flag, "before": w.before, "value": w.value, "result": result })
                })
                .collect();
            list.reverse();
            Ok(J::Array(list))
        }
        "content" => Ok(g.content.clone().unwrap_or(J::Null)),
        "sitesReach" => g.sites.reach(str_of(&a["name"], "sites.reach(name): the site")?, &a["args"]),
        "sitesValue" => Ok(json!(g.sites.value(str_of(&a["name"], "sites.value(name): the site")?))),
        "sitesAnswer" => {
            g.sites.answer(str_of(&a["name"], "sites.answer(name): the function")?, &a["results"]).map(|()| J::Null)
        }
        "sitesCalls" => g.sites.calls(str_of(&a["name"], "sites.calls(name): the function")?),
        "sitesNotBuilt" => {
            let name = str_of(&a["name"], "sites.notBuilt(name): the site")?;
            let why = a["why"].as_str().unwrap_or("not found in this game's code");
            g.sites_not_built = Some((name.to_owned(), why.to_owned()));
            Ok(J::Null)
        }
        "prompts" => {
            // (the prompt the Mods tab draws now: the first waiting, as the player sees it)
            let Some(s) = services else { return Ok(json!([])) };
            let m = Arc::clone(&g.manifest);
            let id = g.id.clone();
            let view = s.perms.borrow().prompt_view(|of| (of == id).then(|| Arc::clone(&m)));
            Ok(J::Array(view.map_or_else(Vec::new, |v| {
                v.asked.iter().map(|a| json!({ "permission": a.name, "mod": v.mod_id, "risk": a.risk })).collect()
            })))
        }
        "answer" => {
            // (the player's answer to the prompt drawn, applied at the next frame as the menu's is)
            let allow = a.as_bool().ok_or("answer(allow): true or false")?;
            let Some(s) = services else { return Err("answer(): no prompt waits".into()) };
            let m = Arc::clone(&g.manifest);
            let id = g.id.clone();
            let p = s.perms.borrow();
            let Some(v) = p.prompt_view(|of| (of == id).then(|| Arc::clone(&m))) else {
                return Err("answer(): no prompt waits".into());
            };
            p.answer(v.serial, allow);
            Ok(J::Null)
        }
        "contentData" => {
            if !a.is_object() {
                return Err("contentData(data): an object".into());
            }
            g.reader.set(a);
            if let Some(code) = a.get("language").and_then(J::as_str) {
                host_sys::fake::set_game_language(code, code);
            }
            Ok(J::Null)
        }
        "romfsActors" => {
            if let Some(set) = a.get("set") {
                g.romfs_actors = match set {
                    J::Null => None,
                    J::Array(l) => Some(l.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()),
                    _ => return Err("romfs.actors: a list of actors' names, or null".into()),
                };
            }
            Ok(json!(g.romfs_actors))
        }
        "romfsAdd" => {
            let path = str_of(&a["path"], "romfs.add(path, data): the path")?;
            host_sys::fake::put_romfs(path, &names_u8(&a["bytes"]));
            Ok(J::Null)
        }
        "setGameDataList" => {
            // (the player's GameDataList as flags.evaluate and the enums' reads take it: enums and enum arrays by name
            // with their values' names, BoolExp rules as [opcode, operand] with an operand's name hashed as the game
            // does)
            use content::byml::{Dict, Document, Node};
            let hash = |v: &J| match v {
                J::String(s) => Ok(game_core::flags::hash(s.as_bytes())),
                J::Number(n) => n.as_i64().map(|i| i as u32).ok_or_else(|| "a whole number".to_owned()),
                _ => Err("a name or a number".to_owned()),
            };
            let dict = |entries: Vec<(&str, Node)>| {
                let mut d = Dict::new();
                for (k, v) in entries {
                    d.insert(k, v);
                }
                Node::Dict(d)
            };
            let enums_of = |key: &str| {
                let mut enums = Vec::new();
                for (name, values) in a[key].as_object().into_iter().flatten() {
                    let names: Vec<&str> = values.as_array().into_iter().flatten().filter_map(J::as_str).collect();
                    let hashes = names.iter().map(|n| Node::UInt(game_core::flags::hash(n.as_bytes()))).collect();
                    enums.push(dict(vec![
                        ("Hash", Node::UInt(game_core::flags::hash(name.as_bytes()))),
                        ("RawValues", Node::Array(names.iter().map(|n| Node::String(n.as_bytes().to_vec())).collect())),
                        ("Values", Node::Array(hashes)),
                    ]));
                }
                enums
            };
            let mut exps = Vec::new();
            for (name, ops) in a["boolExps"].as_object().into_iter().flatten() {
                let mut list = Vec::new();
                for op in ops.as_array().into_iter().flatten() {
                    let op = op.as_array().ok_or("setGameDataList({ boolExps }): each step [opcode, operand?]")?;
                    let words = op
                        .iter()
                        .map(|v| hash(v).map(Node::UInt))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| format!("setGameDataList({{ boolExps: {name} }}): {e}"))?;
                    list.push(Node::Array(words));
                }
                exps.push(dict(vec![
                    ("Hash", Node::UInt(game_core::flags::hash(name.as_bytes()))),
                    ("Values", Node::Array(list)),
                ]));
            }
            let root = dict(vec![(
                "Data",
                dict(vec![
                    ("BoolExp", Node::Array(exps)),
                    ("Enum", Node::Array(enums_of("enums"))),
                    ("EnumArray", Node::Array(enums_of("enumArrays"))),
                ]),
            )]);
            let bytes =
                Document { big_endian: false, version: 7, root: Some(root) }.write().map_err(|e| e.to_string())?;
            // (the fake RomFS keeps a .zs file decoded)
            host_sys::fake::put_romfs("GameData/GameDataList.Product.0.byml.zs", &bytes);
            Ok(J::Null)
        }
        "romfsRemove" => {
            host_sys::fake::remove_romfs(str_of(&a["path"], "romfs.remove(path): the path")?);
            Ok(J::Null)
        }
        "stats" => Ok(json!({ "heartContainers": game_core::travel::heart_containers_taken() })),
        "netServer" => {
            let origin = str_of(&a["origin"], "net.server(origin): the server's origin")?;
            g.net.server(origin, a["local"].as_bool().unwrap_or(false));
            Ok(J::Null)
        }
        "netTake" => Ok(g.net.take()),
        "discord" => {
            let endpoint = str_of(&a["endpoint"], "discord(endpoint): the endpoint")?;
            g.net.discord(endpoint, a["ready"].as_bool().unwrap_or(true));
            Ok(J::Null)
        }
        "discordState" => Ok(g.net.discord_state(str_of(&a["endpoint"], "the endpoint")?)),
        "discordStop" => {
            g.net.discord_stop(str_of(&a["endpoint"], "the endpoint")?);
            Ok(J::Null)
        }
        "hotReload" => {
            g.reload_wanted = Some(match a["reason"].as_str() {
                Some("request") => api::watch::Reason::Request,
                _ => api::watch::Reason::Files,
            });
            Ok(J::Null)
        }
        "reloads" => Ok(json!(g.reloads)),
        "fresh" => {
            g.restart();
            Ok(J::Null)
        }
        "mapOpen" => g.map.open(a),
        "mapMinimap" => g.map.minimap(a),
        "mapPage" => g.map.page(a),
        "mapPlaces" => g.map.places(a),
        "mapMarkers" => Ok(g.map.markers()),
        "mapOverrides" => Ok(g.map.overrides()),
        "mapCursor" => Ok(g.map.cursor_state()),
        "mapMoveCursor" => g.map.move_cursor(a),
        "mapChoose" => g.map.choose(),
        "naviLines" => Ok(g.map.set_navi(a)),
        "naviSaid" => Ok(g.map.said()),
        "gfxShapes" => Ok(services.map_or(J::Array(Vec::new()), |s| s.world_shapes_of(&ModId::new(g.id.as_str())))),
        "gfxItems" => Ok(g.drawn.items()),
        "gfxEffects" => {
            // (each with what its handle's info() says of the renderer's report, as the gfx service reads it)
            let mut list = services.map_or(J::Array(Vec::new()), |s| s.effects_of(&ModId::new(g.id.as_str())));
            for e in list.as_array_mut().into_iter().flatten() {
                use api::services::host::PostSink;
                let r = g.post.report(e["id"].as_u64().unwrap_or(0)).unwrap_or_default();
                let enabled = e["enabled"].as_bool().unwrap_or(false);
                e["state"] = json!(if r.unsupported {
                    "unsupported"
                } else if r.stopped.is_some() {
                    "stopped"
                } else if r.running && enabled {
                    "running"
                } else {
                    "waiting"
                });
                e["reason"] = json!(r.stopped.or(r.why.filter(|_| r.unsupported)));
                e["gpuMs"] = json!(r.gpu_ms.filter(|g| *g > 0.0));
            }
            Ok(list)
        }
        "gfxRenderer" => g.post.set_renderer(a).map(|()| J::Null),
        "gfxReshadeSplit" => Ok(json!(g.post.reshade_split_now())),
        "gfxConstants" => Ok(g.programs.constants()),
        "gfxCoat" => Ok(g.coat.now()),
        "gfxPost" => {
            let f = game_core::postfx::now();
            Ok(
                json!({ "vignette": f.vignette, "depthBlur": f.depth_blur, "edgeBlur": f.edge_blur, "defeatFilter": f.defeat_filter }),
            )
        }
        "gfxReport" => {
            let id = a["id"].as_u64().ok_or("gfx.report(effect): an effect of game.gfx.effects")?;
            g.post.set_report(id, &a["report"]);
            Ok(J::Null)
        }
        "netPush" => super::net::Net::push(a).map(|()| J::Null),
        "selectUsable" | "usableDisplay" => {
            if op == "selectUsable" && a.is_null() {
                game_core::equipment::select_for_test(&g.id, None);
                return Ok(J::Null);
            }
            let reference = str_of(a, "expected a mod's item reference")?;
            let name = services.and_then(|s| s.content_resolve(&api::ModId::new(g.id.as_str()), reference));
            if op == "usableDisplay" {
                return Ok(name
                    .and_then(|n| game_core::equipment::display_for_test(&g.id, &n))
                    .map_or(J::Null, |(count, selected)| json!({ "count": count, "selected": selected })));
            }
            if !name.is_some_and(|n| game_core::equipment::select_for_test(&g.id, Some(&n))) {
                return Err("selectUsable: item was not registered".into());
            }
            Ok(J::Null)
        }
        "pickUpWindows" => {
            let list = super::world::pick_up_windows()
                .into_iter()
                .map(|(item, frame)| json!({ "item": item, "frame": frame }));
            Ok(J::Array(list.collect()))
        }
        "grants" => {
            let grants = services.map(|s| s.grants_of(g.id.as_str())).unwrap_or_default();
            let state = |c| match c {
                'g' => "given",
                's' => "saved",
                _ => "queued",
            };
            let list = grants.into_iter().map(|(item, count, key, c, slot)| {
                let key = if key.is_empty() { J::Null } else { J::String(key) };
                json!({ "item": item, "count": count, "key": key, "state": state(c), "slot": slot })
            });
            Ok(J::Array(list.collect()))
        }
        "checkPlace" => {
            let id = str_of(&a["id"], "checkPlace(id): the placement id")?;
            let n = u64::from_str_radix(id, 16)
                .ok()
                .filter(|_| id.len() == 16 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                .ok_or("checkPlace(id): the placement id as 16 lower-case hex digits")?;
            if !g.world.check_place(n, a["resets"].as_bool().unwrap_or(false)) {
                return Err("checkPlace: the fake game holds 256 checked places".into());
            }
            Ok(J::Null)
        }
        "setNoRoom" => {
            let item = str_of(&a["item"], "setNoRoom(item): the item's name")?;
            if !game_core::items::name_ok(item) {
                return Err(format!("setNoRoom(item): \"{item}\" is no item name (1 to 63 of A-Z, a-z, 0-9, _)"));
            }
            World::set_no_room(item, a["none"].as_bool().unwrap_or(true));
            Ok(J::Null)
        }
        "setMost" => {
            let item = str_of(&a["item"], "setMost(item, most): the item's name")?;
            if !game_core::items::name_ok(item) {
                return Err(format!("setMost(item): \"{item}\" is no item name (1 to 63 of A-Z, a-z, 0-9, _)"));
            }
            let most = match &a["most"] {
                J::Null => None,
                n => Some(
                    n.as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .filter(|n| (0..=999).contains(n))
                        .ok_or("setMost(item, most): most is a whole number of 0 to 999, or null")?,
                ),
            };
            World::set_most(item, most);
            Ok(J::Null)
        }
        "takeItem" | "setHeld" => {
            let item = str_of(&a["item"], "takeItem(item): the item's name")?;
            if !game_core::items::name_ok(item) {
                return Err(format!("{op}(item): \"{item}\" is no item name (1 to 63 of A-Z, a-z, 0-9, _)"));
            }
            let count = a["count"].as_i64().unwrap_or(1);
            if op == "setHeld" {
                let count = i32::try_from(count).ok().filter(|c| (0..=999).contains(c));
                World::set_held(item, count.ok_or("setHeld(item, count): count is a whole number of 0 to 999")?);
                return Ok(J::Null);
            }
            let count = i32::try_from(count)
                .ok()
                .filter(|c| (1..=999).contains(c))
                .ok_or("takeItem(item, count): count is a whole number of 1 or more")?;
            let reason = item_reason(a["reason"].as_str().unwrap_or("pickedUp"))
                .ok_or("takeItem(item, count, reason): no such item reason")?;
            g.world.take_item(item, count, reason);
            Ok(J::Null)
        }
        "removeActor" => {
            let key = str_of(a, "removeActor(key): the key")?;
            // (a spawned one the game took: its end is the game's, not the spawner's)
            g.world.spawn_ended(key, "gone");
            if !g.world.remove_actor(key) {
                return Err(format!("removeActor: no actor {key:?} (setActor first)"));
            }
            Ok(J::Null)
        }
        "guard" => {
            // (a blocked hit, as the game hands it to the life component of the actor that blocked)
            let target = a.get("target").and_then(J::as_str).unwrap_or("Player");
            let name = a.get("reaction").and_then(J::as_str).unwrap_or("held");
            // (one of the API's GuardReaction names, as the core names the game's value)
            let value = game_core::guard::reaction_value(name)
                .ok_or_else(|| format!("guard: no reaction {name:?} (GuardReaction's names, as \"held\")"))?;
            let nayrus_love = a.get("nayrusLove").and_then(J::as_bool).unwrap_or(false);
            let component =
                if target == "Player" { Some(g.world.link_life()) } else { g.world.life_component_of(target) }
                    .filter(|c| *c != 0)
                    .ok_or_else(|| format!("guard: no actor {target:?} with a life (setActor first)"))?;
            // (who dealt it: the hit's link to what hit, and that actor's creator, as `damage` names them)
            // (the owner is the source's: who shot or wielded it, so it needs the source)
            let source = a.get("source").and_then(J::as_str);
            let owner = a.get("owner").and_then(J::as_str);
            if owner.is_some() && source.is_none() {
                return Err("guard: an owner is the source's (who shot or wielded it): name the source too".into());
            }
            for key in [source, owner].into_iter().flatten() {
                if g.world.actor_address(key).is_none() {
                    return Err(format!("guard: no actor {key:?} (setActor first)"));
                }
            }
            g.world.guard(component, value, nayrus_love, source, owner);
            Ok(J::Null)
        }
        "damage" => {
            // (a hit as the game deals it where it writes a life: through the rules it was given)
            let target = a.get("target").and_then(J::as_str).unwrap_or("Player");
            let hit = a
                .get("hit")
                .and_then(J::as_i64)
                .filter(|&h| h >= 0)
                .ok_or("damage: hit is a whole number of quarter hearts from 0")?;
            let hit = i32::try_from(hit).unwrap_or(i32::MAX);
            let from_player = a.get("sourceKind").and_then(J::as_str) == Some("player");
            // (who hit, and who threw it: the life component's attacker, as the game records it before the write)
            let component =
                if target == "Player" { Some(g.world.link_life()) } else { g.world.life_component_of(target) };
            // (what it was dealt with: one of the API's DamageType names, the game's with its first letter lowered)
            let kind = a.get("damageType").and_then(J::as_str);
            let mask = match kind {
                Some(k) if !k.is_empty() => k
                    .get(..1)
                    .and_then(|first| game_core::rules::damage_type_bit(&(first.to_uppercase() + &k[1..])))
                    .ok_or_else(|| {
                        format!("damage: no kind of damage {k:?} (DamageType's names, as \"smallWeapon\")")
                    })?,
                _ => 0,
            };
            if let Some(c) = component.filter(|c| *c != 0) {
                g.world.hit_by(c, a.get("source").and_then(J::as_str), a.get("owner").and_then(J::as_str));
                g.world.hit_with(c, mask);
            }
            let (old, life) = if target == "Player" {
                g.world.damage_link(hit, from_player).ok_or("damage: there is no Link (enterMap or setPlayer first)")?
            } else {
                g.world
                    .damage_actor(target, hit, from_player)
                    .ok_or_else(|| format!("damage: no actor {target:?} with a life (setActor first)"))?
            };
            Ok(json!({ "life": life, "hit": old - life }))
        }
        "removeFeature" => {
            for f in names(a) {
                if !api::bindings::Feature::ALL.iter().any(|k| k.name() == f) {
                    return Err(format!("removeFeature: \"{f}\" is not a feature of this API"));
                }
                if !g.removed.contains(&f) {
                    g.removed.push(f);
                }
            }
            if let Some(s) = services {
                s.set_removed_features(g.removed.clone());
            }
            Ok(J::Null)
        }
        "setPad" => {
            g.input.set_pad(a);
            Ok(J::Null)
        }
        "tapKey" => {
            let key = str_of(a, "tapKey(name): the key's name")?;
            if host_sys::input::key_vk(key).is_none() {
                return Err(format!("tapKey: \"{key}\" is no key's name"));
            }
            host_sys::fake::tap_key(key);
            Ok(J::Null)
        }
        "holdKey" | "releaseKey" => {
            let key = str_of(a, "holdKey(name): the key's name")?;
            if host_sys::input::key_vk(key).is_none() {
                return Err(format!(
                    "{op}: \"{key}\" is no key's name (a Keybind's: \"F6\", \"A\", \"Num1\", \"Space\")"
                ));
            }
            host_sys::fake::set_key(key, op == "holdKey");
            Ok(J::Null)
        }
        "movePointer" => {
            let n = |k: &str| a.get(k).and_then(J::as_f64).unwrap_or(0.0);
            host_sys::fake::set_pointer(Some((n("dx"), n("dy"))));
            Ok(J::Null)
        }
        "cameraSet" => {
            g.camera.set(a);
            g.camera.build();
            Ok(J::Null)
        }
        "cameraView" => Ok(g.camera.view()),
        // (what the mods ask of the follow camera, as the game's camera sites read it: setAutoTurn, setLockOnMode)
        "cameraAutoTurn" => Ok(json!(!game_core::camera::turn::still())),
        "cameraLockOnMode" => Ok(json!(if game_core::camera::turn::free() { "free" } else { "game" })),
        "gameReads" => Ok(g.input.game_reads()),
        "presses" => Ok(J::Array(g.input.presses.clone())),
        "rumbles" => Ok(J::Array(g.input.rumbles.clone())),
        "saveGame" | "loadSlot" | "reload" | "deleteSlot" | "copySlot" => {
            let (Some(s), Some(main)) = (services, main) else { return Err(format!("{op}: before the game runs")) };
            saves(g, s, main, op, a)
        }
        "saveSlot" => {
            Ok(main.and_then(|m| services.and_then(|s| s.storage.borrow().slot(m))).map_or(J::Null, |n| json!(n)))
        }
        "seedStorage" => seed_storage(g, a),
        "storedData" => {
            // (what the mod's store holds now; with a slot, what the slot's file on the disk holds)
            let scope = match a["scope"].as_str() {
                Some("global") => api::storage::Scope::Global,
                Some("profile") => api::storage::Scope::Profile,
                Some("save") => api::storage::Scope::Save,
                _ => return Err("storedData(scope): \"global\", \"profile\" or \"save\"".into()),
            };
            if let Some(slot) = a["slot"].as_i64() {
                if let Some(s) = services {
                    s.storage.borrow().wait_written(5_000_000_000);
                }
                return Ok(slot_file_of(g, &g.id, slot).and_then(|f| f.get("data").cloned()).unwrap_or(J::Null));
            }
            let (Some(s), Some(main)) = (services, main) else { return Ok(J::Null) };
            let st = s.storage.borrow();
            let Ok(keys) = st.keys(main, &g.id, scope) else { return Ok(J::Null) };
            let mut out = serde_json::Map::new();
            for k in keys {
                if let Ok(Some(v)) = st.get(main, &g.id, scope, &k) {
                    out.insert(k, serde_json::from_str(&v).unwrap_or(J::Null));
                }
            }
            Ok(J::Object(out))
        }
        "storedFlags" => {
            // (the save flags as stored, the data's entry of the empty key: the playthrough's, or with a slot that slot's
            // file's; the tested mod's, or another's by its id)
            let id = a["mod"].as_str().map_or_else(|| g.id.clone(), str::to_owned);
            if let Some(slot) = a["slot"].as_i64() {
                if let Some(s) = services {
                    s.storage.borrow().wait_written(5_000_000_000);
                }
                let flags = slot_file_of(g, &id, slot).and_then(|f| f.get("data").and_then(|d| d.get("").cloned()));
                return Ok(flags.filter(J::is_object).unwrap_or_else(|| json!({})));
            }
            let (Some(s), Some(main)) = (services, main) else { return Ok(json!({})) };
            let flags = s.storage.borrow().flags_stored(main, &id).unwrap_or_default();
            Ok(J::Object(flags.into_iter().map(|(n, v)| (n, json!(v))).collect()))
        }
        "claims" => {
            let Some(s) = services else { return Ok(json!({})) };
            let c = s.claims.borrow();
            // (the claims the mod holds, and the others a test gave another mod or the game's own; a shared claim
            // by its first holder, as claimant() names it)
            let mut names: Vec<String> = c.held_by(&g.id).into_iter().map(str::to_owned).collect();
            names.extend(["camera", "input.pad", "items.rewards", "items.prices", "audio.groups"].map(str::to_owned));
            for m in &g.manifest.claims {
                names.push(m.clone());
            }
            let held: serde_json::Map<String, J> =
                names.iter().filter_map(|k| c.holder(k).map(|h| (k.clone(), J::String(h.to_owned())))).collect();
            Ok(J::Object(held))
        }
        "claimHeldBy" | "claimSharedBy" => {
            let claim = str_of(&a["claim"], &format!("{op}(claim, mod): the claim"))?;
            let (Some(s), Some(main)) = (services, main) else { return Ok(J::Null) };
            let mut c = s.claims.borrow_mut();
            match a["mod"].as_str() {
                // (another mod beside the mod under test in a shared claim: items.rewards, items.prices)
                Some(by) if op == "claimSharedBy" => {
                    c.take_shared(main, by, claim).map_err(|e| format!("{op}: {}", e.message))?;
                }
                // (another mod holding it alone, as a randomizer that declares it)
                Some(by) => c.take(main, by, claim).map_err(|e| format!("{op}: {}", e.message))?,
                None if op == "claimSharedBy" => return Err("claimSharedBy(claim, mod): the mod".into()),
                // (no one but the mod under test: every other holder gone, a shared claim's too)
                None => {
                    let others: Vec<String> =
                        c.holders(claim).into_iter().filter(|h| *h != g.id).map(str::to_owned).collect();
                    for h in others {
                        c.gone(&h);
                    }
                }
            }
            Ok(J::Null)
        }
        "logs" => {
            // (the mod's whole log from its start, its faults' and its stop's lines among them)
            // (another mod's: a system mod's beside it, `{ mod }`)
            let who = a["mod"].as_str().unwrap_or(g.id.as_str()).to_owned();
            let from = if who == g.id { g.log_from } else { 0 };
            let mid = ModId::new(who.as_str());
            let line = |l: api::services::inspect::LogLine, worker: Option<usize>| {
                let level = match l.level {
                    api::services::LogLevel::Debug => "debug",
                    api::services::LogLevel::Info => "info",
                    api::services::LogLevel::Warn => "warn",
                    api::services::LogLevel::Error => "error",
                };
                let mut j = json!({ "level": level, "text": l.text, "frame": l.frame });
                if let Some(n) = worker {
                    j["worker"] = json!(n);
                }
                (l.frame, j)
            };
            let mut out: Vec<(i64, J)> = g.rings.lines(&mid, 0).into_iter().skip(from).map(|l| line(l, None)).collect();
            // (its workers' lines, each marked with its worker's number, in frame order among the mod's)
            let workers = g.worker_rings.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            for (i, r) in workers.iter().enumerate() {
                out.extend(r.lines(&mid, 0).into_iter().map(|l| line(l, Some(i + 1))));
            }
            out.sort_by_key(|(f, _)| *f);
            Ok(J::Array(out.into_iter().map(|(_, j)| j).collect()))
        }
        "ui.imageState" => {
            let src = a.as_str().ok_or("game.ui.image: a src")?;
            let st = services.and_then(|s| s.ui_image_state(&ModId::new(g.id.as_str()), src));
            Ok(st.map_or(
                J::Null,
                |(state, w, h, bytes)| json!({ "state": state, "width": w, "height": h, "bytes": bytes }),
            ))
        }
        // (UI's present at a frame: its clock moves by the frame's dt, as the game's does)
        "ui.tick" => {
            #[allow(clippy::cast_precision_loss)]
            let dt = g.dt.unwrap_or(super::world::FRAME_NS as f64 / 1e9);
            g.ui.call("tick", &json!(dt))
        }
        _ if op.starts_with("ui.") => g.ui.call(op.strip_prefix("ui.").unwrap_or(""), a),
        _ => Err(format!("game.{op}: not in the fake game yet (Longshot.exe mod test)")),
    }
}
