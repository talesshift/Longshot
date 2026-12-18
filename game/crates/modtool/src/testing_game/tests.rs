//! `mod test` on made-up mods: the harness (a test passing and failing, the filter, a throw, a mod that faults, a mod
//! that does not start, the JSON), the fake game's setup (a map, Link, flags, settings, permissions) and the mod's UI
//! as the test reads it; and every example mod's own tests.

use std::path::{Path, PathBuf};

use super::*;
use crate::cx::OutputMode;
use crate::testing::{FakeBuilder, Scratch};

const MANIFEST: &str = r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "ui.hud"],
  "settings": [{ "id": "warn_at", "type": "slider", "label": "Warn at", "min": 1, "max": 10, "step": 1, "default": 1 }] }"#;

/// A mod made of `main` (src/main.js) and one test file (test/t.test.js).
fn a_mod(name: &str, main: &str, tests: &str) -> Scratch {
    let s = Scratch::new(name);
    s.write("mod.toml", crate::testing::toml_of(MANIFEST));
    s.write("src/main.js", main);
    s.write("test/t.test.js", tests);
    s
}

fn run_dir(s: &Scratch, filter: Option<&str>) -> Run {
    run(s.path(), filter, false, &mut |_| {}).expect("a run")
}

fn status_of<'a>(r: &'a Run, name: &str) -> &'a TestResult {
    r.tests.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("no test {name}: {r:#?}"))
}

const HEARTS: &str = r#"
import { update } from "longshot/game";
import player from "longshot/player";
import log from "longshot/log";
let last = null;
update.on(() => {
  const p = player.state();
  if (!p) { last = null; return; }
  if (p.life !== last) { log.info(`hearts: ${p.life / 4} / ${p.maxLife / 4}`); last = p.life; }
});
"#;

#[test]
fn a_passing_and_a_failing_test_each_in_a_game_of_its_own() {
    let s = a_mod(
        "pass-fail",
        HEARTS,
        r#"export default {
  "logs the hearts": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ life: 12, maxLife: 12 });
    await game.frames(3);
    game.setPlayer({ life: 10 });
    await game.frames(3);
    assert.deepEqual(game.logs.map((l) => l.text), ["hearts: 3 / 3", "hearts: 2.5 / 3"]);
  },
  "fails": async (game, assert) => {
    await game.frames(1);
    assert.equal(game.logs.length, 1, "nothing logged on the title screen");
  },
  "a fresh game": async (game, assert) => {
    assert.equal(game.started, false);
    await game.frames(2);
    assert.deepEqual(game.logs, []);
    assert.equal(game.player(), null);
    assert.equal(game.state().mode, "title");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(r.id, "local/t");
    assert_eq!(r.tests.len(), 3, "{r:#?}");
    assert_eq!(status_of(&r, "logs the hearts").status, Status::Passed, "{r:#?}");
    let f = status_of(&r, "fails");
    assert_eq!(f.status, Status::Failed);
    assert!(f.message.contains("nothing logged on the title screen"), "{f:?}");
    assert_eq!(status_of(&r, "a fresh game").status, Status::Passed, "{r:#?}");
    assert_eq!(r.counts(), (2, 1, 0));
}

/// `longshot/testing`'s assert is node:assert/strict's: an Error expected by `throws` or `rejects` is matched by its
/// name and message (a thrown null or undefined is a mismatch, not a TypeError), two Errors are deep-equal only with
/// the same name and message, and a typed array or DataView compares its own bytes, read past any getter a subclass
/// shadows, not the whole buffer under it.
#[test]
fn assert_compares_errors_and_views_as_node_does() {
    let s = a_mod(
        "assert-node",
        "",
        r#"const b = new Uint8Array([1, 2, 3, 4]);
const renamed = (message) => Object.defineProperty(new Error(message), "name", { value: "Other" });
class Shadowed extends Uint8Array {
  get byteOffset() { return 100; }
  get byteLength() { return 100; }
  get buffer() { return new ArrayBuffer(1); }
}
export default {
  "throws: another error": async (game, assert) => {
    assert.throws(() => { throw new RangeError("other"); }, new TypeError("want"));
  },
  "throws: the same name, another message": async (game, assert) => {
    assert.throws(() => { throw new TypeError("other"); }, new TypeError("want"));
  },
  "throws: the same message, another name": async (game, assert) => {
    assert.throws(() => { throw renamed("want"); }, new Error("want"));
  },
  "throws: the error": async (game, assert) => {
    assert.throws(() => { throw new TypeError("want"); }, new TypeError("want"));
    const want = new Error("x");
    Object.defineProperty(want, "message", { value: /want/g, enumerable: true });
    assert.throws(() => { throw new Error("want"); }, want, "an own enumerable message is matched once");
  },
  "throws: null": async (game, assert) => {
    assert.throws(() => { throw null; }, new Error("want"));
  },
  "throws: a function": async (game, assert) => {
    const fn = () => {};
    fn.message = "want";
    assert.throws(() => { throw fn; }, { message: "want" });
  },
  "rejects: undefined": async (game, assert) => {
    await assert.rejects(Promise.reject(undefined), new Error("want"));
  },
  "deepStrictEqual: two errors": async (game, assert) => {
    assert.deepStrictEqual(new Error("a"), new Error("b"));
  },
  "notDeepStrictEqual: two errors": async (game, assert) => {
    assert.notDeepStrictEqual(new Error("a"), new Error("b"));
    assert.notDeepStrictEqual(renamed("a"), new Error("a"));
    assert.deepStrictEqual(new Error("a"), new Error("a"));
  },
  "deepStrictEqual: views": async (game, assert) => {
    assert.notDeepStrictEqual(b.subarray(0, 2), b.subarray(2, 4));
    assert.deepStrictEqual(b.subarray(0, 2), new Uint8Array([1, 2]));
    assert.deepStrictEqual(new Uint8Array(b.buffer, 2, 2), new Uint8Array([3, 4]));
    assert.notDeepStrictEqual(new DataView(b.buffer, 0, 2), new DataView(b.buffer, 2, 2));
    assert.deepStrictEqual(new Shadowed([1, 2]), new Shadowed([1, 2]));
    assert.notDeepStrictEqual(new Shadowed([1, 2]), new Shadowed([1, 3]));
    // a view whose prototype was changed is still a view
    const bare = (o, n) => Object.setPrototypeOf(new DataView(new Uint8Array([1, 2, 3]).buffer, o, n), null);
    assert.deepStrictEqual(bare(0, 2), bare(0, 2));
    assert.notDeepStrictEqual(bare(0, 2), bare(1, 2));
    const bytes3 = (v) => Object.setPrototypeOf(v, null);
    assert.notDeepStrictEqual(bytes3(new DataView(new Uint8Array([1, 2]).buffer)), bytes3(new Uint8Array([1, 2])));
  },
  "deepStrictEqual: views with other properties": async (game, assert) => {
    const unit = (u) => Object.assign(new Uint8Array([1, 2]), { unit: u });
    assert.deepStrictEqual(unit("px"), unit("em"));
  },
  "deepStrictEqual: views with the same properties": async (game, assert) => {
    const tag = Symbol("tag");
    const unit = (u, t) => Object.assign(new Uint8Array([1, 2]), { unit: u, [tag]: t });
    assert.deepStrictEqual(unit("px", 1), unit("px", 1));
    assert.notDeepStrictEqual(unit("px", 1), unit("px", 2));
    assert.notDeepStrictEqual(unit("px", 1), new Uint8Array([1, 2]));
  },
  "deepStrictEqual: buffers with other properties": async (game, assert) => {
    const buf = (u) => Object.assign(new Uint8Array([1, 2]).buffer, { unit: u });
    assert.deepStrictEqual(buf("px"), buf("em"));
  },
  "deepStrictEqual: buffers with the same properties": async (game, assert) => {
    const buf = (u) => Object.assign(new Uint8Array([1, 2]).buffer, { unit: u });
    assert.notDeepStrictEqual(buf("px"), buf("em"));
    assert.deepStrictEqual(buf("px"), buf("px"));
  },
  "deepStrictEqual: DataViews with other numeric properties": async (game, assert) => {
    const dv = (n) => Object.assign(new DataView(new Uint8Array([1, 2]).buffer), { 0: n });
    assert.deepStrictEqual(dv(1), dv(2));
  },
  "deepStrictEqual: DataViews with the same numeric properties": async (game, assert) => {
    const dv = (n) => Object.assign(new DataView(new Uint8Array([1, 2]).buffer), { 0: n });
    assert.deepStrictEqual(dv(1), dv(1));
    assert.notDeepStrictEqual(dv(1), dv(2));
  },
  "deepStrictEqual: a view's enumerable property against a hidden one": async (game, assert) => {
    const hide = (v, k) => Object.defineProperty(v, k, { value: 1, enumerable: false });
    const a = Object.assign(new Uint8Array([1]), { x: 1 });
    const b = Object.assign(hide(new Uint8Array([1]), "x"), { y: 1 });
    assert.deepStrictEqual(a, b);
  },
  "deepStrictEqual: errors with other causes": async (game, assert) => {
    assert.deepStrictEqual(new Error("a", { cause: 1 }), new Error("a", { cause: 2 }));
  },
  "deepStrictEqual: aggregate errors with other errors": async (game, assert) => {
    assert.deepStrictEqual(new AggregateError([new Error("x")], "a"), new AggregateError([new Error("y")], "a"));
  },
  "deepStrictEqual: errors with the same causes": async (game, assert) => {
    assert.deepStrictEqual(new Error("a", { cause: new Error("c") }), new Error("a", { cause: new Error("c") }));
    assert.deepStrictEqual(new AggregateError([new Error("x")], "a"), new AggregateError([new Error("x")], "a"));
    assert.notDeepStrictEqual(new Error("a", { cause: 1 }), new Error("a"));
  },
};"#,
    );
    let r = run_dir(&s, None);
    for (name, want) in [
        ("throws: another error", Status::Failed),
        ("throws: the same name, another message", Status::Failed),
        ("throws: the same message, another name", Status::Failed),
        ("throws: the error", Status::Passed),
        ("throws: null", Status::Failed),
        ("throws: a function", Status::Failed),
        ("rejects: undefined", Status::Failed),
        ("deepStrictEqual: two errors", Status::Failed),
        ("notDeepStrictEqual: two errors", Status::Passed),
        ("deepStrictEqual: views", Status::Passed),
        ("deepStrictEqual: views with other properties", Status::Failed),
        ("deepStrictEqual: views with the same properties", Status::Passed),
        ("deepStrictEqual: buffers with other properties", Status::Failed),
        ("deepStrictEqual: buffers with the same properties", Status::Passed),
        ("deepStrictEqual: DataViews with other numeric properties", Status::Failed),
        ("deepStrictEqual: DataViews with the same numeric properties", Status::Passed),
        ("deepStrictEqual: a view's enumerable property against a hidden one", Status::Failed),
        ("deepStrictEqual: errors with other causes", Status::Failed),
        ("deepStrictEqual: aggregate errors with other errors", Status::Failed),
        ("deepStrictEqual: errors with the same causes", Status::Passed),
    ] {
        let t = status_of(&r, name);
        assert_eq!(t.status, want, "{name}: {r:#?}");
        if want == Status::Failed {
            assert!(t.message.starts_with("AssertionError"), "{name}: an assertion's failure, not a throw: {t:?}");
        }
    }
}

/// `game.state().savedPlace` is the save caption's place in play, and nothing on the title screen, where the game keeps
/// the last save's flags (as `map` and `age`).
#[test]
fn the_saved_place_is_none_on_the_title_screen() {
    let s = a_mod(
        "saved-place",
        "",
        r#"import { state } from "longshot/game";
export default {
  "the caption's place in play, none on the title": async (game, assert) => {
    game.enterMap("test-field");
    game.setFlag("CaptionData.LocationName", "KokiriForest");
    await game.frames(1);
    assert.equal(state().savedPlace, "KokiriForest");
    game.toTitle();
    await game.frames(1);
    assert.equal(state().savedPlace ?? null, null, "the flag still set: the last save's");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the caption's place in play, none on the title").status, Status::Passed, "{r:#?}");
}

/// `player.state().airPeakY` is the top of Link's jump as his life component keeps it (his y while he stands), and
/// `player.resetAirPeak()` puts his y there after the frame's `update`, in play only.
#[test]
fn the_air_peak_is_read_and_a_reset_puts_links_y_there() {
    let s = Scratch::new("air-peak");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/peak", "name": "Peak", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"],
  "settings": [{ "id": "try", "type": "slider", "label": "Try", "min": 1, "max": 10, "step": 1, "default": 1 }] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import player from "longshot/player";
import { changed } from "longshot/settings";
import log from "longshot/log";
changed.on("try", () => log.info(`reset: ${player.resetAirPeak()}`));
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "the peak, then a reset": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 1, y: 2, z: 3 }, airPeakY: 5.5 });
    assert.equal(game.player().airPeakY, 5.5, "the first read, before a frame: the peak given");
    game.setPlayer({ position: { x: 1, y: 2, z: 3 } });
    await game.frames(1);
    assert.equal(game.player().airPeakY, 2, "standing: his y");
    game.setPlayer({ airPeakY: 5.5 });
    await game.frames(1);
    assert.equal(game.player().airPeakY, 5.5, "the top of a jump");
    game.setSetting("try", 2);
    await game.frames(2);
    assert.deepEqual(game.logs.map((l) => l.text), ["reset: true"]);
    assert.equal(game.player().airPeakY, 2, "his y again");
  },
  "no reset on the title screen": async (game, assert) => {
    game.setSetting("try", 2);
    await game.frames(2);
    assert.deepEqual(game.logs.map((l) => l.text), ["reset: false"]);
  },
  "no reset in a cutscene, Link there and his peak read": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 1, y: 2, z: 3 } }).setPlayer({ airPeakY: 5.5 });
    game.setState({ mode: "movie" });
    await game.frames(1);
    assert.equal(game.player().airPeakY, 5.5, "read in the cutscene");
    game.setSetting("try", 2);
    await game.frames(2);
    assert.deepEqual(game.logs.map((l) => l.text), ["reset: false"]);
    assert.equal(game.player().airPeakY, 5.5, "unchanged");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the peak, then a reset").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "no reset on the title screen").status, Status::Passed, "{r:#?}");
    let cutscene = status_of(&r, "no reset in a cutscene, Link there and his peak read");
    assert_eq!(cutscene.status, Status::Passed, "{r:#?}");
}

/// `player.actor()` through the script API: Link's own snapshot, as the list has him, read at each call (no handle to
/// keep, none to find by listing), null outside play and back once he is in play again.
#[test]
fn links_own_actor_is_read_as_the_lists_actor() {
    let s = Scratch::new("linkactor");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/linkactor", "name": "L", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["actors.read", "state.read"] }"#,
        ),
    );
    s.write("src/main.js", "");
    s.write(
        "test/t.test.js",
        r#"import player from "longshot/player";
import actors from "longshot/actors";
export default {
  "Link, as the list has him": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 3, y: 0, z: 4 } });
    await game.frames(1);
    const me = player.actor();
    assert.equal(me?.type, "Player");
    assert.equal(me?.key, actors.list({ type: "Player" })[0]?.key, "the list's Link");
    assert.deepEqual([me?.position?.x, me?.position?.z], [3, 4]);
    assert.equal(actors.info(me.actor)?.type, "Player", "its handle asks again");
    game.toTitle();
    await game.frames(1);
    assert.equal(player.actor(), null, "no Link on the title");
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    assert.equal(player.actor()?.type, "Player", "back in play: found again, no handle kept");
  },
};
"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "Link, as the list has him").status, Status::Passed, "{r:#?}");
}

/// `player.target()` through the script API: the fake game's lock-on (`setTarget`) read as the list's snapshot of that
/// actor, null when locked on to nothing, outside play and for an actor gone.
#[test]
fn the_lock_on_target_is_read_as_the_lists_actor() {
    let s = Scratch::new("ztarget");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/ztarget", "name": "Z", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read", "state.read"] }"#,
        ),
    );
    s.write("src/main.js", "");
    s.write(
        "test/t.test.js",
        r#"import player from "longshot/player";
import actors from "longshot/actors";
import { update } from "longshot/game";
export default {
  "locked on, then not": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("kokiri", { type: "NpcCommon", file: "Npc_Kokiri_Boy", position: { x: 2, y: 0, z: 0 } });
    game.setActor("pot", { type: "Pot", file: "Obj_Pot_A_01" });
    await game.frames(1);
    assert.equal(player.target(), null, "locked on to nothing");
    const byFile = (f) => actors.list({ file: f })[0];
    game.setTarget("kokiri");
    await game.frames(1);
    const t = player.target();
    assert.equal(t?.key, byFile("Npc_Kokiri_Boy").key, "the Kokiri, as the list has it");
    assert.equal(t?.file, "Npc_Kokiri_Boy");
    assert.equal(actors.info(t.actor)?.file, "Npc_Kokiri_Boy", "its actor asks again");
    game.setTarget(null);
    await game.frames(1);
    assert.equal(player.target(), null, "let go");
    game.setTarget("kokiri");
    game.removeActor("kokiri");
    await game.frames(1);
    assert.equal(player.target(), null, "an actor the list no longer has");
  },
  "none outside play": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("kokiri", { file: "Npc_Kokiri_Boy" });
    game.setTarget("kokiri");
    await game.frames(1);
    assert.equal(player.target()?.file, "Npc_Kokiri_Boy");
    game.toTitle();
    await game.frames(1);
    assert.equal(player.target(), null, "no Link on the title");
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    assert.equal(player.target(), null, "back in play: no lock-on until one is made again");
    game.setTarget("kokiri");
    await game.frames(1);
    assert.equal(player.target()?.file, "Npc_Kokiri_Boy");
    assert.throws(() => game.setTarget("nobody"), /no actor "nobody"/);
  },
  "an actor spawned this frame: null at update, there from its spawned event": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    const seen = [];
    const sub1 = update.on(() => seen.push(["update", player.target()?.file ?? null, player.attention()?.target.file ?? null]));
    const sub2 = actors.spawned.on((e) => seen.push(["spawned " + e.file, player.target()?.file ?? null, player.attention()?.target.file ?? null]));
    game.setActor("kokiri", { file: "Npc_Kokiri_Boy" });
    game.setTarget("kokiri").setAttention("kokiri");
    await game.frames(1);
    sub1.off(); sub2.off();
    assert.deepEqual(seen, [
      ["update", null, null],
      ["spawned Npc_Kokiri_Boy", "Npc_Kokiri_Boy", "Npc_Kokiri_Boy"],
    ], "read before the list has it, then from its spawned event on, in the same frame");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "locked on, then not").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "none outside play").status, Status::Passed, "{r:#?}");
    assert_eq!(
        status_of(&r, "an actor spawned this frame: null at update, there from its spawned event").status,
        Status::Passed,
        "{r:#?}"
    );
}

/// `actors.sounds` and `actors.playSound` through the script API: the fake game's sound events (`setSounds`) read in
/// the table's order; a key played at the actor's next update as a write of its own (each one recorded), an unknown
/// key ArgumentError, at most 8 a second a mod, and nothing outside play or for an actor with no sound events.
#[test]
fn an_actors_own_sound_is_played_by_its_key_at_its_update() {
    let s = Scratch::new("sounds");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/sounds", "name": "S", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read", "actors.sound"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import actors from "longshot/actors";
import log from "longshot/log";
actors.spawned.on((a) => {
  const keys = actors.sounds(a.actor);
  log.info(a.file + " keys " + JSON.stringify(keys));
  if (a.file === "Npc_Many") {
    log.info(a.file + " plays " + actors.playSound(a.actor, keys[keys.length - 1]));
    return;
  }
  if (!keys?.includes("Notice")) {
    log.info(a.file + " plays " + actors.playSound(a.actor, "Greeting"));
    return;
  }
  try { actors.playSound(a.actor, "Hey"); } catch (e) { log.info("threw " + e.name + ": " + e.message); }
  const r = [];
  for (let i = 0; i < 9; i++) r.push(actors.playSound(a.actor, "Notice"));
  log.info("played " + JSON.stringify(r));
});"#,
    );
    s.write(
        "test/t.test.js",
        r#"import actors from "longshot/actors";
import { has } from "longshot";
export default {
  "played by key": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("soldier", { file: "Npc_Soldier", position: { x: 1, y: 1, z: 0 } });
    game.setActor("sign", { file: "Obj_Kokiri_Signboard_A_01" });
    game.setSounds("soldier", ["Greeting", "Notice", "Happy"]);
    await game.frames(4);
    assert.ok(has("actors.sounds") && has("actors.playSound"));
    const said = (t) => game.logs.some((l) => l.text === t);
    const logs = JSON.stringify(game.logs.map((l) => l.text));
    assert.ok(said('Npc_Soldier keys ["Greeting","Notice","Happy"]'), "the table's order: " + logs);
    assert.ok(said("Obj_Kokiri_Signboard_A_01 keys null"), "no sound events: " + logs);
    assert.ok(said("Obj_Kokiri_Signboard_A_01 plays false"), "nothing to play: " + logs);
    assert.ok(game.logs.some((l) => /^threw ArgumentError: .*"Hey".*sounds\(actor\)/.test(l.text)), logs);
    assert.ok(said("played [true,true,true,true,true,true,true,true,false]"), "8 a second: " + logs);
    const made = game.actorWrites.filter((w) => w.sound);
    assert.deepEqual(made.map((w) => w.key + " " + w.sound), Array(8).fill("soldier Notice"), "each its own write");
    assert.ok(made.every((w) => w.life === undefined && w.position === undefined), "alone");
  },
  "a key at the end of its page": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("many", { file: "Npc_Many" });
    // (51 one-byte keys: the table's last text starts 12 bytes before its page ends, the next page unmapped)
    const keys = [..."abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXY"];
    game.setSounds("many", keys);
    await game.frames(4);
    const logs = JSON.stringify(game.logs.map((l) => l.text));
    assert.ok(game.logs.some((l) => l.text === "Npc_Many plays true"), logs);
    assert.deepEqual(game.actorWrites.filter((w) => w.key === "many").map((w) => w.sound), ["Y"], "made, its key read");
  },
  "an empty table": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("quiet", { file: "Npc_Quiet" });
    game.setSounds("quiet", []);
    await game.frames(1);
    const quiet = actors.list({ file: "Npc_Quiet" })[0];
    assert.deepEqual(actors.sounds(quiet.actor), []);
    assert.equal(actors.playSound(quiet.actor, "Greeting"), false, "nothing to play, no error");
    const link = actors.list({ type: "Player", limit: 1 })[0]?.actor;
    assert.ok(link, "Link listed");
    assert.equal(actors.playSound(link, "Nope"), false, "Link: false whatever the key, no error");
  },
  "eight a second, then more": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("soldier", { file: "Npc_Soldier" });
    game.setSounds("soldier", ["Greeting"]);
    await game.frames(1);
    const soldier = actors.list({ file: "Npc_Soldier" })[0];
    const played = [];
    for (let i = 0; i < 9; i++) played.push(actors.playSound(soldier.actor, "Greeting"));
    assert.deepEqual(played, [true, true, true, true, true, true, true, true, false], "the ninth in the second");
    await game.frames(70);
    assert.equal(actors.playSound(soldier.actor, "Greeting"), true, "a second later");
  },
  "not outside play": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("soldier", { file: "Npc_Soldier" });
    game.setSounds("soldier", ["Greeting"]);
    await game.frames(1);
    const soldier = actors.list({ file: "Npc_Soldier" })[0];
    game.toTitle();
    await game.frames(1);
    assert.equal(actors.playSound(soldier.actor, "Greeting"), false, "on the title");
    assert.equal(actors.playSound(soldier.actor, "Hey"), false, "an unknown key too: nothing is searched");
    assert.throws(() => game.setSounds("nobody", ["A"]), /no actor "nobody"/);
    assert.throws(() => game.setSounds("soldier", ["with space"]), /printable ASCII/);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "played by key").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "eight a second, then more").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "not outside play").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "an empty table").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "a key at the end of its page").status, Status::Passed, "{r:#?}");
}

/// `player.attention()` through the script API: the fake game's Navi (`setAttention`) read as the list's snapshot of
/// that actor with its kind, null when she attends to nothing, outside play and for an actor gone.
#[test]
fn navis_attention_is_read_as_the_lists_actor_and_kind() {
    let s = Scratch::new("navi");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/navi", "name": "N", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read"] }"#,
        ),
    );
    s.write("src/main.js", "");
    s.write(
        "test/t.test.js",
        r#"import player from "longshot/player";
import actors from "longshot/actors";
export default {
  "attends, then not": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("kokiri", { type: "NpcCommon", file: "Npc_Kokiri_Boy", position: { x: 2, y: 0, z: 0 } });
    game.setActor("sign", { file: "Obj_Kokiri_Signboard_A_01" });
    await game.frames(1);
    assert.equal(player.attention(), null, "attends to nothing");
    game.setAttention("kokiri");
    await game.frames(1);
    const a = player.attention();
    assert.equal(a?.target.key, actors.list({ file: "Npc_Kokiri_Boy" })[0].key, "the Kokiri, as the list has it");
    assert.equal(a?.target.file, "Npc_Kokiri_Boy");
    assert.equal(a?.kind, 1, "kind 1 unless given");
    assert.equal(typeof a?.frame, "number");
    assert.equal(player.target(), null, "attending is not locking on");
    game.setAttention("sign", 2);
    await game.frames(1);
    assert.equal(player.attention()?.target.file, "Obj_Kokiri_Signboard_A_01");
    assert.equal(player.attention()?.kind, 2);
    game.setAttention(null);
    await game.frames(1);
    assert.equal(player.attention(), null, "walked away");
    game.setAttention("kokiri");
    game.removeActor("kokiri");
    await game.frames(1);
    assert.equal(player.attention(), null, "an actor the list no longer has");
  },
  "none outside play": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("kokiri", { file: "Npc_Kokiri_Boy" });
    game.setAttention("kokiri");
    await game.frames(1);
    assert.equal(player.attention()?.target.file, "Npc_Kokiri_Boy");
    game.toTitle();
    await game.frames(1);
    assert.equal(player.attention(), null, "no Link on the title");
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    assert.equal(player.attention(), null, "back in play: nothing until Navi attends again");
    game.setAttention("kokiri", 2);
    await game.frames(1);
    assert.equal(player.attention()?.kind, 2);
    assert.throws(() => game.setAttention("nobody"), /no actor "nobody"/);
    assert.throws(() => game.setAttention("kokiri", -1), /the kind/);
    assert.throws(() => game.setAttention("kokiri", Infinity), /finite/);
    assert.throws(() => game.setAttention("kokiri", NaN), /finite/);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "attends, then not").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "none outside play").status, Status::Passed, "{r:#?}");
}

/// `player.setSpeedRate` through the script API: held in play only, 0.25 to 4, one mod's at once (the other's call
/// is ArgumentError naming the holder), changed by its holder, let go by `clearSpeedRate` and by the holder's stop.
/// `actors.materials` and `actors.setMaterialVisible` through the script API: the fake game's models (three materials
/// each, `MATERIALS`) read, one hidden at the actor's next update and held, shown again, and given back when the mod
/// that hid it stops.
#[test]
fn a_material_is_hidden_at_the_actors_update_and_shown_again() {
    let s = Scratch::new("materials");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/materials", "name": "M", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read", "actors.write", "state.read"] }"#,
        ),
    );
    s.write("src/main.js", "");
    s.write(
        "test/t.test.js",
        r#"import actors from "longshot/actors";
const shown = (a) => Object.fromEntries((actors.materials(a) ?? []).map((m) => [m.name, m.visible]));
export default {
  "hidden, held and shown again": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("kokiri", { type: "NpcCommon", file: "Npc_Kokiri_Boy", position: { x: 2, y: 0, z: 0 } });
    await game.frames(1);
    const k = actors.list({ file: "Npc_Kokiri_Boy" })[0].actor;
    assert.deepEqual(shown(k), { Mt_Body: true, Mt_Hair: true, Mt_Face: true });
    assert.equal(actors.setMaterialVisible(k, "Mt_Hair", false), true);
    assert.equal(shown(k).Mt_Hair, true, "made at the actor's next update, not at the call");
    await game.frames(2);
    assert.deepEqual(shown(k), { Mt_Body: true, Mt_Hair: false, Mt_Face: true });
    assert.equal(actors.setMaterialVisible(k, "Mt_None", false), false, "no such material");
    assert.throws(() => actors.setMaterialVisible(k, "a b", false), /printable ASCII/);
    assert.equal(actors.setMaterialVisible(k, "Mt_Hair", true), true);
    await game.frames(2);
    assert.equal(shown(k).Mt_Hair, true, "shown again, as the game had it");
    assert.equal(actors.setMaterialVisible(k, "Mt_Hair", true), false, "not hidden by this mod");
  },
  "Link's too; outside play, false": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    const link = actors.list({ type: "Player", limit: 1 })[0]?.actor;
    assert.ok(link, "Link listed");
    assert.equal(actors.setMaterialVisible(link, "Mt_Face", false), true);
    await game.frames(2);
    assert.equal(shown(link).Mt_Face, false);
    game.toTitle();
    await game.frames(1);
    assert.equal(actors.setMaterialVisible(link, "Mt_Body", false), false, "on the title");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "hidden, held and shown again").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "Link's too; outside play, false").status, Status::Passed, "{r:#?}");
}

/// Hidden materials with mods beside the tested one: a hide asked in the together step (another mod's event) is made at
/// the same frame's actor update, as one asked at `update` is; two mods hide the same material of a live actor, which
/// stays hidden when one stops and is given back when the last stops.
#[test]
fn a_material_hidden_by_two_mods_is_given_back_when_the_last_stops() {
    let s = Scratch::new("materials-owners");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "M", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read", "actors.write", "state.read"] }}"#
        ))
    };
    // (the tested mod: Mt_Face hidden when the stand-in's event is heard, in the together step)
    s.write("t/mod.toml", manifest("local/t"));
    s.write(
        "t/src/main.js",
        r#"import actors from "longshot/actors";
import log from "longshot/log";
import { event } from "longshot/mods";
event("local/fake:hide").on(() => {
  const k = actors.list({ file: "Npc_Kokiri_Boy" })[0]?.actor;
  log.info(`hide ${k !== undefined && actors.setMaterialVisible(k, "Mt_Face", false)}`);
});"#,
    );
    // (two mods beside it: each hides Mt_Hair at its update, once the Kokiri is there)
    let hider = r#"import actors from "longshot/actors";
import { update } from "longshot/game";
let done = false;
update.on(() => {
  const k = done ? undefined : actors.list({ file: "Npc_Kokiri_Boy" })[0]?.actor;
  if (k !== undefined)
    done = actors.setMaterialVisible(k, "Mt_Hair", false);
});"#;
    for id in ["a", "b"] {
        s.write(&format!("{id}/mod.toml"), manifest(&format!("local/{id}")));
        s.write(&format!("{id}/src/main.js"), hider);
    }
    s.write(
        "t/test/t.test.js",
        r#"import actors from "longshot/actors";
const shown = (a) => Object.fromEntries((actors.materials(a) ?? []).map((m) => [m.name, m.visible]));
export default {
  "two owners, and a hide from the together step": async (game, assert) => {
    const fake = game.fakeMod("local/fake", {});
    const a = game.addMod("../a");
    const b = game.addMod("../b");
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setActor("kokiri", { type: "NpcCommon", file: "Npc_Kokiri_Boy", position: { x: 2, y: 0, z: 0 } });
    await game.frames(3);
    const k = actors.list({ file: "Npc_Kokiri_Boy" })[0].actor;
    assert.deepEqual(shown(k), { Mt_Body: true, Mt_Hair: false, Mt_Face: true }, "hidden by both");
    a.stop();
    await game.frames(2);
    assert.equal(shown(k).Mt_Hair, false, "still hidden: the other mod holds it");
    b.stop();
    await game.frames(2);
    assert.equal(shown(k).Mt_Hair, true, "given back when the last owner stops, the actor live");
    fake.emit("hide", {});
    await game.frames(1);
    assert.deepEqual(game.logs.map((l) => l.text), ["hide true"]);
    assert.equal(shown(k).Mt_Face, false, "asked in the together step: made at the same frame's update");
  },
};"#,
    );
    passes(&s, "t");
}

/// `player.setSpeedRate`: a mod's rate held, changed and cleared; several mods' rates multiply, a stopped mod's taken
/// out; a rate for a gait is on only while `player.state().gait` is that one (`game.setGait`), on top of the rates on
/// every path; `player.speeds()` is his own run and sprint.
#[test]
fn links_speed_rates_are_each_mods_own_and_multiply() {
    let s = Scratch::new("speed-rate");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "Speed", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"],
  "settings": [{{ "id": "rate", "type": "slider", "label": "Rate", "min": 0, "max": 500, "step": 5, "default": 100 }}] }}"#
        ))
    };
    // (the tested mod: its Rate setting in percent, 100 a clear, 0 a stop of the other mod's test step)
    s.write("fast/mod.toml", manifest("local/fast"));
    s.write(
        "fast/src/main.js",
        r#"import player from "longshot/player";
import settings, { changed } from "longshot/settings";
import log from "longshot/log";
changed.on(() => {
  const rate = settings.get("rate") / 100;
  try {
    log.info(rate === 1 ? `clear: ${player.clearSpeedRate()}` : `hold ${rate}: ${player.setSpeedRate(rate)}`);
  } catch (e) {
    log.info(`${e.name}: ${e.message}`);
  }
});
"#,
    );
    // (a mod beside it: half speed at its third update in play, after the tested mod's hold, its answer logged)
    s.write("slow/mod.toml", manifest("local/slow"));
    s.write(
        "slow/src/main.js",
        r#"import player from "longshot/player";
import { update, state } from "longshot/game";
import log from "longshot/log";
let n = 0;
update.on(() => {
  if (state().mode !== "play" || ++n !== 3)
    return;
  try { log.info(`slow: ${player.setSpeedRate(0.5)}`); } catch (e) { log.info(`slow: ${e.name}: ${e.message}`); }
});
"#,
    );
    // (a mod beside it: 1.5 while he sprints, held at its first update in play; his speeds, and his gait as it changes)
    s.write("sprint/mod.toml", manifest("local/sprint"));
    s.write(
        "sprint/src/main.js",
        r#"import player from "longshot/player";
import { update, state } from "longshot/game";
import log from "longshot/log";
let held = false;
let last;
update.on(() => {
  if (state().mode !== "play")
    return;
  if (!held) {
    held = true;
    log.info(`sprint: ${player.setSpeedRate(1.5, { gait: "sprint" })}`);
    const s = player.speeds();
    log.info(`speeds ${s.run.toFixed(2)} ${s.sprint.toFixed(2)}`);
  }
  const gait = player.state()?.gait ?? null;
  if (gait !== last) {
    last = gait;
    log.info(`gait ${gait}`);
  }
});
"#,
    );
    s.write(
        "fast/test/t.test.js",
        r#"const said = (game) => game.logs.map((l) => l.text);
export default {
  "held, changed, cleared": async (game, assert) => {
    await game.frames(1);
    game.setSetting("rate", 200);
    await game.frames(2);
    assert.deepEqual(said(game), ["hold 2: false"], "outside play: false");
    assert.equal(game.speedRate, 1);
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setSetting("rate", 250);
    await game.frames(2);
    assert.equal(game.speedRate, 2.5);
    game.setSetting("rate", 25);
    await game.frames(2);
    assert.equal(game.speedRate, 0.25, "the holder changes its rate; below 1 slows him");
    for (const bad of [20, 405]) {
      game.setSetting("rate", bad);
      await game.frames(2);
    }
    assert.equal(game.speedRate, 0.25, "out of bounds changes nothing");
    game.setSetting("rate", 100);
    await game.frames(2);
    assert.equal(game.speedRate, 1, "cleared");
    game.setSetting("rate", 150);
    await game.frames(1);
    game.setSetting("rate", 100);
    await game.frames(2);
    assert.deepEqual(said(game), [
      "hold 2: false", "hold 2.5: true", "hold 0.25: true",
      "ArgumentError: longshot/player setSpeedRate(): the speed rate is from 0.25 to 4, given 0.2",
      "ArgumentError: longshot/player setSpeedRate(): the speed rate is from 0.25 to 4, given 4.05",
      "clear: true", "hold 1.5: true", "clear: true",
    ]);
  },
  "several mods' rates multiply, a stopped mod's taken out": async (game, assert) => {
    const slow = game.addMod("../slow");
    await game.frames(1);
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    game.setSetting("rate", 300);
    await game.frames(4);
    assert.deepEqual(said(game), ["hold 3: true"]);
    assert.deepEqual(slow.logs.map((l) => l.text), ["slow: true"], "another mod's rate: no error");
    assert.equal(game.speedRate, 1.5, "3 x 0.5");
    game.stop();
    await game.frames(1);
    assert.equal(game.speedRate, 0.5, "the stopped mod's rate out, the other's kept");
    slow.stop();
    await game.frames(1);
    assert.equal(game.speedRate, 1);
  },
  "a rate for a gait is on while he moves at it": async (game, assert) => {
    const sprint = game.addMod("../sprint");
    await game.frames(1);
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } }).setGait("run");
    await game.frames(2);
    assert.equal(game.speedRate, 1, "running: the sprint's rate is not on");
    game.setGait("sprint");
    await game.frames(1);
    assert.equal(game.speedRate, 1.5, "sprinting");
    game.setSetting("rate", 200);
    await game.frames(2);
    assert.equal(game.speedRate, 3, "the rate on every path, 2, times the sprint's 1.5");
    game.setGait(null);
    await game.frames(1);
    assert.equal(game.speedRate, 2, "not moving: the rate on every path alone");
    assert.deepEqual(sprint.logs.map((l) => l.text),
      ["sprint: true", "speeds 4.50 5.31", "gait run", "gait sprint", "gait null"]);
    sprint.stop();
    game.stop();
    await game.frames(1);
    assert.equal(game.speedRate, 1);
  },
};"#,
    );
    passes(&s, "fast");
}

/// `items.equipmentChanged`: a mask put on and taken off, a sword changed, boots worn: each told once, with what was
/// worn before; what Link wears when the mod starts to listen is not told, nor a slot set to what it was.
#[test]
fn what_link_wears_is_told_when_it_changes() {
    let s = Scratch::new("equipment-changed");
    s.write(
        "w/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/wear", "name": "Wear", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["items.read"] }"#,
        ),
    );
    s.write(
        "w/src/main.js",
        r#"import { equipmentChanged } from "longshot/items";
import log from "longshot/log";
equipmentChanged.on((e) => log.info(`${e.slot}: ${e.item} (was ${e.was})`));
"#,
    );
    s.write(
        "w/test/t.test.js",
        r#"const said = (game) => game.logs.map((l) => l.text);
export default {
  "each change told once": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } })
      .setEquipment("weapon", "Weapon_Sword_Kokiri")
      .setEquipment("accessory", "Armor_Child_Mask_Bunny", { worn: false });
    await game.frames(2);
    assert.deepEqual(said(game), [], "what he wears as the mod starts to listen is not told");
    game.setEquipment("accessory", "Armor_Child_Mask_Bunny");
    await game.frames(2);
    game.setEquipment("accessory", "Armor_Child_Mask_Bunny", { worn: false }).setEquipment("weapon", "Weapon_Sword_Master");
    await game.frames(2);
    game.setEquipment("boots", "Armor_Adult_HoverBoot").setEquipment("tunic", "Armor_Adult_Normal");
    await game.frames(2);
    game.setEquipment("weapon", "Weapon_Sword_Master");
    await game.frames(2);
    assert.deepEqual(said(game), [
      "accessory: Armor_Child_Mask_Bunny (was null)",
      "weapon: Weapon_Sword_Master (was Weapon_Sword_Kokiri)",
      "accessory: null (was Armor_Child_Mask_Bunny)",
      "boots: Armor_Adult_HoverBoot (was null)",
    ]);
  },
};"#,
    );
    passes(&s, "w");
}

/// `player.blockLockOn` through the script API: a block ends a lock-on that stood and keeps any from starting, from
/// the frame after it is taken, across a map change; released, or its mod stopped, lock-on is the game's again; every
/// mod's blocks stand together; at most 16 a mod.
#[test]
fn a_lock_on_block_keeps_link_from_locking_on_until_it_is_released() {
    let s = Scratch::new("lock-on-block");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "Block", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read", "state.read", "state.write"],
  "settings": [{{ "id": "blocks", "type": "slider", "label": "Blocks", "min": 0, "max": 20, "step": 1,
    "default": 0 }}] }}"#
        ))
    };
    // (each mod holds as many blocks as its Blocks setting says, taking or releasing the difference; its errors logged)
    let main = r#"import player from "longshot/player";
import settings, { changed } from "longshot/settings";
import log from "longshot/log";
const held = [];
changed.on(() => {
  const want = settings.get("blocks");
  try {
    while (held.length < want) held.push(player.blockLockOn());
    while (held.length > want) held.pop().release();
    log.info(`holds ${held.length}`);
  } catch (e) {
    log.info(`${e.name}: ${e.message}`);
  }
});
"#;
    s.write("block/mod.toml", manifest("local/block"));
    s.write("block/src/main.js", main);
    // (a mod beside it holding one block from its start)
    s.write("other/mod.toml", manifest("local/other"));
    s.write(
        "other/src/main.js",
        "import player from \"longshot/player\";\nexport const held = player.blockLockOn();\n",
    );
    s.write(
        "block/test/t.test.js",
        r#"import player from "longshot/player";
const said = (game) => game.logs.map((l) => l.text);
const field = (game) => {
  game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
  game.setActor("baba", { type: "Enemy", file: "Enemy_DekuBaba", position: { x: 3, y: 0, z: 0 } });
};
export default {
  "a lock-on ended, none started, then the game's again": async (game, assert) => {
    field(game);
    game.setTarget("baba");
    await game.frames(1);
    assert.equal(player.target()?.file, "Enemy_DekuBaba", "locked on");
    assert.equal(game.lockOnBlocked, false);
    game.setSetting("blocks", 1);
    await game.frames(2);
    assert.equal(game.lockOnBlocked, true, "held invalid");
    assert.equal(player.target(), null, "the lock-on that stood ended");
    game.setTarget("baba");
    game.setAttention("baba", 3);
    await game.frames(2);
    assert.equal(player.target(), null, "none starts while the block stands");
    assert.equal(player.attention(), null, "and Navi attends to nothing");
    game.setSetting("blocks", 0);
    await game.frames(2);
    assert.equal(game.lockOnBlocked, false, "released: the game's again at Link's next update");
    game.setTarget("baba");
    await game.frames(1);
    assert.equal(player.target()?.file, "Enemy_DekuBaba", "locks on again");
    game.setSetting("blocks", 17);
    await game.frames(2);
    assert.deepEqual(said(game), ["holds 1", "holds 0",
      "LimitError: longshot/player blockLockOn(): a mod holds at most 16 lock-on blocks at once: release one first"]);
    assert.equal(game.lockOnBlocked, true, "the 16 taken stand");
  },
  "across a map; every mod's together; the stop gives it back": async (game, assert) => {
    const other = game.addMod("../other");
    field(game);
    game.setSetting("blocks", 2);
    await game.frames(2);
    assert.equal(game.lockOnBlocked, true);
    game.toTitle();
    await game.frames(1);
    field(game);
    // (a second's frames, more than the block's time: a block not set again in his updates would have run out)
    await game.frames(60);
    assert.equal(game.lockOnBlocked, true, "held across the title and a map");
    game.setSetting("blocks", 0);
    await game.frames(60);
    assert.equal(game.lockOnBlocked, true, "the other mod's block stands");
    game.setSetting("blocks", 1);
    other.stop();
    await game.frames(60);
    assert.equal(game.lockOnBlocked, true, "this mod's stands");
    game.stop();
    await game.frames(2);
    assert.equal(game.lockOnBlocked, false, "the last holder's stop gives it back");
  },
  "a test's own block, as its mod's while the mod runs": async (game, assert) => {
    field(game);
    await game.frames(2);
    const b = player.blockLockOn();
    await game.frames(2);
    assert.equal(game.lockOnBlocked, true, "the test's own block stands");
    b.release();
    await game.frames(2);
    assert.equal(game.lockOnBlocked, false, "released");
    player.blockLockOn();
    await game.frames(2);
    assert.equal(game.lockOnBlocked, true);
    game.stop();
    await game.frames(2);
    assert.equal(game.lockOnBlocked, false, "its mod stopped: the test's block stands no more");
  },
};"#,
    );
    passes(&s, "block");
}

/// `player.preferTarget` through the script API: the game's lock-on takes the preferred actor when it is among its
/// candidates, its own first otherwise; every mod's in load order; cleared or the mod stopped prefers nothing; never a
/// lock-on while a block stands.
#[test]
fn a_preferred_target_is_locked_on_to_only_when_it_is_a_candidate() {
    let s = Scratch::new("lock-on-prefer");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "Prefer", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read", "state.read", "state.write"],
  "settings": [{{ "id": "prefer", "type": "slider", "label": "Prefer", "min": 0, "max": 3, "step": 1,
    "default": 0 }}] }}"#
        ))
    };
    // (each mod prefers the Deku Baba its Prefer setting names, counted from the nearest to x 0; 0 none)
    let main = r#"import player from "longshot/player";
import actors from "longshot/actors";
import settings, { changed } from "longshot/settings";
changed.on(() => {
  const n = settings.get("prefer");
  const babas = [...actors.list({ file: "Enemy_DekuBaba" })].sort((a, b) => a.position.x - b.position.x);
  const a = n === 0 ? undefined : babas[n - 1]?.actor;
  if (a === undefined) player.clearPreferredTarget();
  else player.preferTarget(a);
});
"#;
    s.write("pick/mod.toml", manifest("local/pick"));
    s.write("pick/src/main.js", main);
    s.write("other/mod.toml", manifest("local/other"));
    // (a mod beside it preferring the farthest of three, while there are three)
    s.write(
        "other/src/main.js",
        r#"import player from "longshot/player";
import actors from "longshot/actors";
import { update } from "longshot/game";
update.on(() => {
  const babas = [...actors.list({ file: "Enemy_DekuBaba" })].sort((a, b) => a.position.x - b.position.x);
  if (babas.length === 3) player.preferTarget(babas[2].actor);
});
"#,
    );
    s.write(
        "pick/test/t.test.js",
        r#"import player from "longshot/player";
import actors from "longshot/actors";
export default {
  "the preferred candidate, else the game's first": async (game, assert) => {
    const other = game.addMod("../other");
    const baba = (k, x) => game.setActor(k, { type: "Enemy", file: "Enemy_DekuBaba", position: { x, y: 0, z: 0 } });
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    baba("a", 3);
    baba("b", 5);
    await game.frames(3);
    assert.equal(game.lockOn(["a", "b"]), "a", "nothing preferred: the game's first");
    game.setSetting("prefer", 2);
    await game.frames(1);
    assert.equal(game.lockOn(["a", "b"]), "b", "this mod's preferred candidate");
    for (const bad of [-1, 1.5, 4294967296, "9", null, NaN, Infinity, -Infinity]) {
      assert.throws(() => game.setActor("b", { serial: bad }), /serial, a whole number/, `serial ${bad} refused`);
    }
    // (another actor in b's memory, the list's entry kept: the preference was for the one before, and is not followed)
    game.setActor("b", { serial: 9001 });
    await game.frames(2);
    assert.equal(game.lockOn(["a", "b"]), "a", "another actor where the preferred one was: the game's first");
    const again = async () => {
      game.setSetting("prefer", 0);
      await game.frames(1);
      game.setSetting("prefer", 2);
      await game.frames(1);
    };
    await again();
    assert.equal(game.lockOn(["a", "b"]), "b", "the new one preferred: picked");
    // (one whose serial could not be read when it was preferred: which actor it was cannot be told, never taken)
    game.setActor("b", { serial: 0 });
    await game.frames(2);
    const bOf = () => [...actors.list({ file: "Enemy_DekuBaba" })].find((x) => x.position.x === 5).actor;
    assert.equal(player.preferTarget(bOf()), false, "false for an actor whose serial cannot be read");
    await again();
    assert.equal(game.lockOn(["a", "b"]), "a", "preferred with no serial: not followed");
    game.setActor("b", { serial: 9002 });
    await game.frames(2);
    assert.equal(game.lockOn(["a", "b"]), "a", "nor once a serial reads there: it may be another actor");
    await again();
    assert.equal(game.lockOn(["a", "b"]), "b", "preferred again with its serial: picked");
    // (an actor gone from the list: false, and the preference held before stands; the mod's own cleared meanwhile)
    game.setSetting("prefer", 0);
    game.setActor("g", { type: "Enemy", file: "Enemy_Octarock", position: { x: 20, y: 0, z: 0 } });
    await game.frames(2);
    const gone = actors.list({ file: "Enemy_Octarock" })[0].actor;
    game.removeActor("g");
    await game.frames(5);
    const aOf = () => [...actors.list({ file: "Enemy_DekuBaba" })].find((x) => x.position.x === 3).actor;
    assert.equal(player.preferTarget(aOf()), true, "a listed actor with its serial: true");
    await game.frames(1);
    assert.equal(game.lockOn(["b", "a"]), "a", "the test's preference taken");
    assert.equal(player.preferTarget(gone), false, "an actor gone from the list: false");
    await game.frames(1);
    assert.equal(game.lockOn(["b", "a"]), "a", "and the preference held before stands");
    player.clearPreferredTarget();
    game.setSetting("prefer", 2);
    await game.frames(1);

    // (the other mod prefers the third from now: after this one, though it is first in the load order, added before
    //  the first frame and started first)
    baba("c", 7);
    await game.frames(2);
    assert.equal(game.lockOn(["a", "b", "c"]), "c", "the first mod in load order that is a candidate");
    assert.equal(game.lockOn(["a", "b"]), "b", "then the next mod's");
    assert.equal(game.lockOn(["a", "c"]), "c", "the other mod's alone a candidate");
    await game.frames(1);
    assert.equal(player.target()?.position.x, 7, "and player.target() says so");
    assert.equal(game.lockOn([]), null, "no candidate: no lock-on");

    // (the fake's pick has no candidates while a block stands, as the game's list is emptied)
    const block = player.blockLockOn();
    await game.frames(2);
    assert.equal(game.lockOn(["a", "c"]), null, "never while a block stands");
    block.release();
    await game.frames(2);
    assert.equal(game.lockOn(["a", "c"]), "c");
    // (paused, the attention system does not run: nothing picked, the lock-on left as it was)
    game.setState({ mode: "paused" });
    assert.equal(game.lockOn(["a"]), null, "paused: no pick");
    game.setState({ mode: "play" });
    await game.frames(1);
    assert.equal(player.target()?.position.x, 7, "the lock-on as it was");

    other.stop();
    await game.frames(1);
    assert.equal(game.lockOn(["a", "c"]), "a", "the other mod stopped, and this one's no candidate: the game's first");
    game.setSetting("prefer", 1);
    await game.frames(1);
    assert.equal(game.lockOn(["c", "a"]), "a");
    assert.equal(game.lockOn(["c"]), "c", "not a candidate: the game's first");
    game.setSetting("prefer", 0);
    await game.frames(1);
    assert.equal(game.lockOn(["c", "a"]), "c", "cleared: none");
  },
};"#,
    );
    passes(&s, "pick");
}

/// `player.setAttentionDirection` / `clearAttentionDirection` through the script API: validates finite yaw, updates in
/// place, follows load order across mods, and clears when the mod clears or stops.
#[test]
fn attention_direction_follows_load_order_validation_and_stop_cleanup() {
    let s = Scratch::new("attention-direction");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "Dir", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"],
  "settings": [{{ "id": "yaw", "type": "slider", "label": "Yaw", "min": -180, "max": 180, "step": 15,
    "default": 0 }}, {{ "id": "on", "type": "toggle", "label": "On", "default": true }}] }}"#
        ))
    };
    s.write("main/mod.toml", manifest("local/main"));
    s.write(
        "main/src/main.js",
        r#"import player from "longshot/player";
import settings, { changed } from "longshot/settings";
function apply() {
  if (settings.get("on")) player.setAttentionDirection(settings.get("yaw"));
  else player.clearAttentionDirection();
}
changed.on(apply);
apply();
"#,
    );
    s.write("second/mod.toml", manifest("local/second"));
    s.write(
        "second/src/main.js",
        r#"import player from "longshot/player";
player.setAttentionDirection(120);
"#,
    );
    s.write(
        "main/test/t.test.js",
        r#"import { has, ArgumentError } from "longshot";
import player from "longshot/player";
export default {
  "sets, updates, validates, and respects load order and stop cleanup": async (game, assert) => {
    assert.equal(has("player.setAttentionDirection"), true);
    assert.equal(has("player.clearAttentionDirection"), true);
    // In FakeGame, addMod starts `second` ahead of the mod under test in load order (as preferTarget's test documents).
    const second = game.addMod("../second");
    await game.frames(1);
    assert.ok(Math.abs(game.attentionDirection - 120) < 1e-3, "second precedes main in load order");

    second.stop();
    await game.frames(1);
    assert.ok(Math.abs(game.attentionDirection - 0) < 1e-3, "second stopped: falls back to main's 0");

    game.setSetting("yaw", 90);
    await game.frames(1);
    assert.ok(Math.abs(game.attentionDirection - 90) < 1e-3, "main updated in place to 90");

    game.setSetting("on", false);
    await game.frames(1);
    assert.equal(game.attentionDirection, null, "main cleared: unset");

    for (const bad of [NaN, Infinity, -Infinity]) {
      assert.throws(() => player.setAttentionDirection(bad), ArgumentError, `non-finite ${bad} refused`);
    }

    player.setAttentionDirection(-45);
    await game.frames(1);
    assert.ok(Math.abs(game.attentionDirection - (-45)) < 1e-3, "test mod sets -45");
    player.clearAttentionDirection();
    await game.frames(1);
    assert.equal(game.attentionDirection, null, "test mod cleared: unset");
  },
};"#,
    );
    passes(&s, "main");
}

/// `player.setAttentionScoring` / `clearAttentionScoring` through the script API: validates ranges, updates in place,
/// follows load order across mods, and clears on clear or stop.
#[test]
fn attention_scoring_follows_load_order_validation_and_stop_cleanup() {
    let s = Scratch::new("attention-scoring");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "Score", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"],
  "settings": [{{ "id": "on", "type": "toggle", "label": "On", "default": true }}] }}"#
        ))
    };
    s.write("main/mod.toml", manifest("local/main"));
    s.write(
        "main/src/main.js",
        r#"import player from "longshot/player";
import settings, { changed } from "longshot/settings";
function apply() {
  if (settings.get("on")) player.setAttentionScoring({ angleWeight: 4.0, distanceWeight: 0.35, maxAngle: 65 });
  else player.clearAttentionScoring();
}
changed.on(apply);
apply();
"#,
    );
    s.write("second/mod.toml", manifest("local/second"));
    s.write(
        "second/src/main.js",
        r#"import player from "longshot/player";
player.setAttentionScoring({ angleWeight: 2.0, distanceWeight: 0.5, maxAngle: 90 });
"#,
    );
    s.write(
        "main/test/t.test.js",
        r#"import { has, ArgumentError } from "longshot";
import player from "longshot/player";
export default {
  "sets, updates, validates, and respects load order and stop cleanup": async (game, assert) => {
    assert.equal(has("player.setAttentionScoring"), true);
    assert.equal(has("player.clearAttentionScoring"), true);
    const second = game.addMod("../second");
    await game.frames(1);
    assert.ok(Math.abs(game.attentionScoring.angleWeight - 2.0) < 1e-4, "second precedes main in load order");

    second.stop();
    await game.frames(1);
    assert.ok(Math.abs(game.attentionScoring.angleWeight - 4.0) < 1e-4, "falls back to main");
    assert.ok(Math.abs(game.attentionScoring.distanceWeight - 0.35) < 1e-4, "falls back to main distanceWeight");
    assert.ok(Math.abs(game.attentionScoring.maxAngle - 65) < 1e-4, "falls back to main maxAngle");

    game.setSetting("on", false);
    await game.frames(1);
    assert.equal(game.attentionScoring, null, "main cleared: unset");

    assert.throws(() => player.setAttentionScoring({ angleWeight: -1 }), ArgumentError);
    assert.throws(() => player.setAttentionScoring({ distanceWeight: 99 }), ArgumentError);
    assert.throws(() => player.setAttentionScoring({ maxAngle: 1 }), ArgumentError);

    player.setAttentionScoring({ angleWeight: 6.0, distanceWeight: 0.25, maxAngle: 45 });
    await game.frames(1);
    assert.ok(Math.abs(game.attentionScoring.angleWeight - 6.0) < 1e-4, "test mod sets 6.0");

    player.clearAttentionScoring();
    await game.frames(1);
    assert.equal(game.attentionScoring, null, "test mod cleared: unset");
  },
};"#,
    );
    passes(&s, "main");
}

/// `camera.nudge`, `camera.suppressAutoCenter`, and `camera.lookDelta` through the script API: validates nudge bounds,
/// updates fake camera state, suppresses and cleans up auto-centering on release/stop, and caches lookDelta per frame.
#[test]
fn camera_nudge_suppress_and_look_delta_work_end_to_end() {
    let s = Scratch::new("camera-extensions");
    s.write(
        "main/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/main", "name": "CamExt", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "camera.write", "input.read"],
  "settings": [
    { "id": "supp", "type": "toggle", "label": "Suppress", "default": true },
    { "id": "nudge", "type": "slider", "label": "Nudge", "min": -30, "max": 30, "step": 5, "default": 0 }
  ] }"#,
        ),
    );
    s.write(
        "main/src/main.js",
        r#"import { ArgumentError } from "longshot";
import camera from "longshot/camera";
import { update } from "longshot/game";
import log from "longshot/log";
import settings, { changed } from "longshot/settings";
let held = null;
function syncSupp() {
  if (settings.get("supp")) {
    if (!held) held = camera.suppressAutoCenter();
  } else if (held) {
    held.release();
    held = null;
  }
}
changed.on((ev) => {
  if (!ev || ev.id === "supp" || ev.key === "supp") syncSupp();
  if (!ev || ev.id === "nudge" || ev.key === "nudge") {
    const v = settings.get("nudge");
    if (v !== 0) camera.nudge({ yaw: v });
  }
});
syncSupp();

let validated = false;
update.on(() => {
  if (!validated) {
    validated = true;
    for (const bad of [{ yaw: 40 }, { pitch: -35 }, { yaw: NaN }]) {
      try {
        camera.nudge(bad);
        log.error("expected ArgumentError");
      } catch (e) {
        if (!(e instanceof ArgumentError)) log.error(`wrong error ${e}`);
      }
    }
    log.info("validated");
  }
  const d1 = camera.lookDelta();
  const d2 = camera.lookDelta();
  if (d1 !== d2) log.error("lookDelta not cached in frame");
  if (d1.mouseDx !== 0 || d1.stickActive) {
    log.info(`delta:${d1.mouseDx},${d1.mouseDy},${d1.stickActive},${d1.freeCamera}`);
  }
});
"#,
    );
    s.write(
        "main/test/t.test.js",
        r#"import { has } from "longshot";
export default {
  "nudge, suppressAutoCenter, and lookDelta": async (game, assert) => {
    await game.frames(1);
    assert.equal(has("camera.nudge"), true);
    assert.equal(has("camera.suppressAutoCenter"), true);
    assert.equal(has("camera.lookDelta"), true);
    assert.ok(game.logs.some((l) => l.text === "validated"), "validation in mod passed");
    assert.equal(game.logs.some((l) => l.level === "error"), false);

    assert.equal(game.camera.autoCenterSuppressed, true, "main holds suppressAutoCenter at start");
    game.setSetting("supp", false);
    await game.frames(1);
    assert.equal(game.camera.autoCenterSuppressed, false, "released via setting");

    await game.turnOff();
    game.setSetting("supp", true);
    await game.turnOn();
    await game.frames(1);
    assert.equal(game.camera.autoCenterSuppressed, true, "re-acquired after turnOn");
    await game.turnOff();
    await game.frames(1);
    assert.equal(game.camera.autoCenterSuppressed, false, "turnOff/stop cleaned up suppression");
    await game.turnOn();

    game.camera.set({ position: { x: 0, y: 1.5, z: -5 }, target: { x: 0, y: 1.5, z: 0 } });
    game.setSetting("nudge", 30);
    await game.frames(2);
    assert.equal(game.camera.nudges.length, 1);
    assert.ok(Math.abs(game.camera.nudges[0].yaw - 30) < 1e-4);
    assert.ok(game.camera.view.position.x < -2.4, "rotated camera eye around target by +30 deg");

    game.camera.setLookDelta({ mouseDx: 42, mouseDy: -5, stickActive: true, freeCamera: true, lastManualMs: 20 });
    await game.frames(1);
    assert.ok(game.logs.some((l) => l.text === "delta:42,-5,true,true"), "mod read fake lookDelta cleanly");
  },
};"#,
    );
    passes(&s, "main");
}

/// The rupees' range is the wallet's size, read from the flag `player.state().maxRupees` reads, up to the Giant's
/// Wallet's 1000: both setters take 1000 with it, refuse 501 with the Adult's Wallet and leave the balance (#3516).
#[test]
fn the_rupee_write_range_is_the_wallets_size() {
    let s = Scratch::new("rupee-range");
    s.write(
        "w/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/wallet", "name": "Wallet", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"],
  "settings": [{ "id": "n", "type": "slider", "label": "N", "min": 0, "max": 1100, "step": 1, "default": 0 },
    { "id": "via", "type": "slider", "label": "Via", "min": 0, "max": 2, "step": 1, "default": 2 }] }"#,
        ),
    );
    s.write(
        "w/src/main.js",
        r#"import player from "longshot/player";
import { flags } from "longshot/game";
import settings, { changed } from "longshot/settings";
import log from "longshot/log";
changed.on(() => {
  const n = settings.get("n");
  const v = settings.get("via");
  if (n === 0) return;
  // (via 0: the player setter alone, 1: the flags setter alone, 2: both)
  for (const [i, via, f] of [[0, "player", () => player.set({ rupees: n })], [1, "flags", () => flags.set("PlayerStatus.CurrentRupee", n)]]) {
    if (v !== 2 && v !== i) continue;
    try { log.info(`${via} ${n}: ${f()}`); } catch (e) { log.info(`${via} ${n}: ${e.name}`); }
  }
});"#,
    );
    s.write(
        "w/test/t.test.js",
        r#"const said = (game) => game.logs.map((l) => l.text);
export default {
  "the Giant's Wallet takes 1000 from the player setter": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ rupees: 3, maxRupees: 1000 });
    await game.frames(1);
    game.setSetting("n", 0);
    game.setSetting("via", 0);
    await game.frames(1);
    game.logs.length = 0;
    game.setSetting("n", 1000);
    await game.frames(2);
    assert.equal(game.flag("PlayerStatus.CurrentRupee"), 1000);
    assert.deepEqual(said(game), ["player 1000: true"]);
  },
  "the Giant's Wallet takes 1000 from the flags setter": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ rupees: 7, maxRupees: 1000 });
    await game.frames(1);
    game.setSetting("n", 0);
    game.setSetting("via", 1);
    await game.frames(1);
    game.logs.length = 0;
    game.setSetting("n", 1000);
    await game.frames(2);
    assert.equal(game.flag("PlayerStatus.CurrentRupee"), 1000);
    assert.deepEqual(said(game), ["flags 1000: true"]);
  },
  "the Adult's Wallet refuses 501 and keeps the balance": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ rupees: 3, maxRupees: 500 });
    await game.frames(1);
    game.setSetting("n", 500);
    await game.frames(2);
    assert.equal(game.flag("PlayerStatus.CurrentRupee"), 500);
    game.setSetting("n", 501);
    await game.frames(2);
    assert.equal(game.flag("PlayerStatus.CurrentRupee"), 500, "unchanged");
    assert.deepEqual(said(game).slice(2), ["player 501: ArgumentError", "flags 501: ArgumentError"]);
  },
};"#,
    );
    passes(&s, "w");
}

/// `game.time` is the game's seconds, each frame's dt added: not the wall clock.
#[test]
fn the_fake_games_time_is_its_frames_dt() {
    let s = a_mod(
        "time",
        "",
        r#"export default {
  "time": async (game, assert) => {
    await game.frames(1);
    const t0 = game.time;
    assert.ok(Math.abs(t0 - 1 / 60) < 1e-6, String(t0));
    await game.frames(10, { dt: 1 });
    assert.ok(Math.abs(game.time - t0 - 10) < 1e-6, String(game.time));
  },
};"#,
    );
    assert_eq!(status_of(&run_dir(&s, None), "time").status, Status::Passed);
}

/// `game.press` and `game.hold` hold their buttons through the runner's pad filter, whose draft is sealed: a replay's
/// name (`"A"`) is taken as the PadButton (it threw "object is not extensible" in the filter, every frame), and a name
/// that is no button throws at the call. The mod holds no `input.*`: the filter alone has the controller read.
#[test]
fn a_press_reaches_the_game_through_the_runner_s_pad_filter() {
    let s = a_mod(
        "press",
        "",
        r#"export default {
  "press": async (game, assert) => {
    game.enterMap("test-field");
    game.input.setPad({});
    await game.frames(1);
    game.hold("A", 3);
    await game.frames(2);
    assert.equal(game.input.gameReads.buttons.a, true, JSON.stringify(game.input.gameReads));
    await game.press("dpadLeft", 2);
    assert.equal(game.input.gameReads.buttons.a, false);
    assert.throws(() => game.hold("start"), /"start" is no button/);
    await game.frames(2);
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "press");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A test's own code holds the mod's grants, no more (it held the runner's alone: not the mod's `ui.hud`, and
/// `items.grant` the mod never declared); the runner's setup API holds its own beside them for its calls.
#[test]
fn a_test_holds_the_mod_s_grants_and_the_setup_api_its_own() {
    let s = a_mod(
        "grants",
        "",
        r#"import permissions from "longshot/permissions";
import items from "longshot/items";
export default {
  "grants": async (game, assert) => {
    await game.frames(1);
    assert.equal(permissions.has("ui.hud"), true, "the mod's");
    assert.equal(permissions.has("state.read"), true, "the mod's");
    assert.equal(permissions.has("items.grant"), false, "the runner's alone");
    assert.throws(() => items.grant("bombs", { count: 1 }), /items\.grant/);
    game.input.setPad({});
    await game.press("b", 2);   // (the setup's pad filter: the runner's input.write)
    assert.equal(permissions.has("input.write"), false, "the setup's, given back after its call");
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "grants");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// Willow Woods report, part 4: a grant of a name the game has no pouch content of settles `dropped` when its turn
/// comes, with a line in the log (the game's add finishes having added nothing, as for a pouch with no room, and the
/// grant waited for room for ever); a name the game has (its PouchActorInfo row, or a running mod's content item) whose
/// pouch has no room keeps waiting, and is given once there is room.
#[test]
fn a_grant_of_no_pouch_content_is_dropped_and_a_full_one_waits() {
    let s = Scratch::new("grant-no-such-item");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "content": "src/content.js", "entry": "src/main.js", "permissions": ["content.add", "items.grant"],
  "multiplayer": "all" }"#,
        ),
    );
    s.write(
        "src/content.js",
        r#"import { item } from "longshot/content";
item({ id: "Gem", from: "Item_Bomb" });"#,
    );
    s.write(
        "src/main.js",
        r#"import { grant } from "longshot/items";
import log from "longshot/log";
for (const name of ["Item_NoSuchThing", "Item_Bomb", ":Gem"])
  void grant(name).then((r) => log.info(`${name}: ${r}`));"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "dropped and waiting": async (game, assert) => {
    // (the game's pouch contents: the bomb; the mod's gem is its content's own row)
    game.contentData({ tables: { PouchActorInfo: [{ __RowId: "Item_Bomb" }] } });
    await game.start();
    const gem = game.content.names.Gem;
    game.setNoRoom("Item_Bomb").setNoRoom(gem);
    game.enterMap("test-field");
    const said = (p) => game.logs.map((l) => l.text).filter((t) => t.startsWith(p));
    const all = () => game.logs.concat(game.hostLogs).map((l) => l.text).join("\n");
    await game.frames(30);
    assert.deepEqual(said("Item_NoSuchThing: "), ["Item_NoSuchThing: dropped"], all());
    assert.equal(game.hostLogs.filter((l) => l.text.includes("no pouch content named Item_NoSuchThing")).length, 1, all());
    // (past two of a full pouch's retries: the known names wait)
    await game.frames(700);
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [["Item_Bomb", "queued"], [gem, "queued"]], all());
    assert.deepEqual(said("Item_Bomb: ").concat(said(":Gem: ")), [], all());
    game.setNoRoom("Item_Bomb", false).setNoRoom(gem, false);
    await game.frames(700);
    assert.deepEqual(said("Item_Bomb: ").concat(said(":Gem: ")), ["Item_Bomb: given", ":Gem: given"], all());
  },
  "a content item with no row waits": async (game, assert) => {
    // (no row of the gem's template, so none of the gem: the table says none of it, its declaration that it is one)
    game.contentData({ tables: { PouchActorInfo: [{ __RowId: "Item_Arrow" }] } });
    await game.start();
    const gem = game.content.names.Gem;
    game.enterMap("test-field");
    const all = () => game.logs.concat(game.hostLogs).map((l) => l.text).join("\n");
    await game.frames(700);
    assert.ok(game.hostLogs.some((l) => l.text.includes("no pouch content named Item_NoSuchThing")), all());
    assert.ok(!game.hostLogs.some((l) => l.text.includes(`no pouch content named ${gem}`)), all());
    assert.deepEqual(game.grants.filter((g) => g.item === gem).map((g) => g.state), ["queued"], all());
  },
  "new data asks again": async (game, assert) => {
    // (the bomb's row read while the pouch had no room; then the test's table without it: the answer kept was of the
    // data before)
    game.contentData({ tables: { PouchActorInfo: [{ __RowId: "Item_Bomb" }] } });
    await game.start();
    game.setNoRoom("Item_Bomb");
    game.enterMap("test-field");
    const said = (p) => game.logs.map((l) => l.text).filter((t) => t.startsWith(p));
    const all = () => game.logs.concat(game.hostLogs).map((l) => l.text).join("\n");
    await game.frames(700);
    assert.deepEqual(said("Item_Bomb: "), [], all());
    game.contentData({ tables: { PouchActorInfo: [{ __RowId: "Item_Arrow" }] } });
    game.setNoRoom("Item_Bomb", false);
    await game.frames(700);
    assert.deepEqual(said("Item_Bomb: "), ["Item_Bomb: dropped"], all());
  },
};"#,
    );
    let r = run_dir(&s, None);
    for name in ["dropped and waiting", "a content item with no row waits", "new data asks again"] {
        let t = status_of(&r, name);
        assert_eq!(t.status, Status::Passed, "{t:?}");
    }
}

/// The answers of whether the game has pouch content of a name are kept for a number of names
/// ([`api::services::items::POUCH_ASKED_MAX`]): past them, a name not asked before is still asked, and dropped when
/// the game has none of it (it waited for ever as for a full pouch).
#[test]
fn a_grant_past_the_names_asked_is_still_dropped() {
    let s = Scratch::new("grant-past-asked");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant"], "multiplayer": "all" }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { grant } from "longshot/items";
// (200 waiting at once: a mod's Promises are counted)
let i = 0;
const next = () => { if (i < 1100) void grant(`Item_No${i++}`).then(next); };
for (let k = 0; k < 200; k++) next();"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "every unknown name dropped": { timeout: 8000, run: async (game, assert) => {
    game.contentData({ tables: { PouchActorInfo: [{ __RowId: "Item_Bomb" }] } });
    await game.start();
    game.enterMap("test-field");
    // (each dropped as its turn comes: none left waiting)
    const dropped = () => game.hostLogs.filter((l) => l.text.includes("no pouch content named Item_No")).length;
    const all = () => game.hostLogs.map((l) => l.text).filter((t) => !t.includes("no pouch content")).join("\n");
    // (two gives a name, one a frame: about 2,200 frames)
    await game.waitFor(() => dropped() === 1100, 6000).catch(() => {});
    assert.equal(dropped(), 1100, all());
    assert.deepEqual(game.grants, [], all());
  } },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "every unknown name dropped");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

#[test]
fn the_filter_keeps_the_tests_whose_name_holds_it() {
    let s = a_mod(
        "filter",
        "",
        r#"export default { "one a": (game, assert) => {}, "two": (game, assert) => {}, "one b": () => {} };"#,
    );
    let r = run_dir(&s, Some("one"));
    let names: Vec<&str> = r.tests.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["one a", "one b"]);
    assert!(run_dir(&s, Some("nothing")).tests.is_empty());
}

#[test]
fn custom_equipment_uses_the_mods_content_and_native_selection_state() {
    use ::content::byml::{Dict, Document, Node};
    let mut donor = Dict::new();
    donor.insert("ActorShort", Node::String(b"Item_Test".to_vec()));
    let mut row = Dict::new();
    row.insert("BtnName", Node::String(b"Pa_Original".to_vec()));
    row.insert("Actor", Node::Array(vec![Node::Dict(donor)]));
    let mut table = Dict::new();
    table.insert("ItemArray", Node::Array(vec![Node::Dict(row)]));
    let bytes = Document { big_endian: false, version: 7, root: Some(Node::Dict(table)) }.write().unwrap();
    let s = a_mod(
        "usable-items",
        r#"
import {registerUsable, isSelected, setUsableCount} from "longshot/items";
import {update} from "longshot/game";
import log from "longshot/log";
registerUsable(":First");
setUsableCount(":First", 7);
registerUsable(":First");
update.on(() => log.info(String(isSelected(":First"))));
"#,
        &r#"export default { selection: async (game, assert) => {
    game.romfs.add("UI/Pouch/PouchTable/PouchTable.game__ui__PouchTable.bgyml", BYTES);
    await game.frames(1);
    assert.equal(game.content.error, null);
    const rows = game.content.outputs["patches/pouch.json"].ops;
    assert.deepEqual(rows.map(r => r.path), ["ItemArray/-", "ItemArray/-"]);
    assert.ok(rows[0].value.BtnName !== rows[1].value.BtnName);
    assert.deepEqual(rows.map(r => r.value.Actor[0].ActorShort), [game.content.names.First, game.content.names.Second]);
    assert.deepEqual(game.usableDisplay(":First"), {count: 7, selected: false});
    game.selectUsable(":First", {cancel: true});
    assert.equal(game.usableDisplay(":First").selected, false);
    game.selectUsable(":First");
    game.input.setPad({buttons: {zl: true, zr: true}});
    await game.frames(1);
    assert.equal(game.logs.at(-1).text, "true");
    assert.equal(game.input.gameReads.buttons.zr, false);
    game.selectUsable(null);
    assert.equal(game.input.gameReads.buttons.zl, false);
    game.input.setPad({buttons: {zl: false, zr: false}});
    await game.frames(1);
    game.input.setPad({buttons: {zr: true}});
    assert.equal(game.input.gameReads.buttons.zr, true);
    game.selectUsable(":First");
    game.revoke("input.write");
    await game.frames(1);
    assert.equal(game.usableDisplay(":First"), null);
} }"#
            .replace("BYTES", &serde_json::to_string(&bytes).unwrap()),
    );
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            &MANIFEST
                .replace(
                    "\"state.read\", \"ui.hud\"",
                    "\"state.read\", \"items.read\", \"input.write\", \"content.add\"",
                )
                .replace("\"settings\":", "\"content\": \"src/content.js\", \"multiplayer\": \"all\", \"settings\":"),
        ),
    );
    s.write(
        "src/content.js",
        r#"
import {item} from "longshot/content";
for (const id of ["First", "Second"]) item({id, from: "Item_Test", slot: {id}});
"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "selection").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_test_that_throws_and_one_skipped() {
    let s = a_mod(
        "throws",
        "",
        r#"export default {
  "throws": async () => { throw new TypeError("no such thing"); },
  "skipped": { skip: "not today", run: () => {} },
  "real game only": { game: true, run: () => { throw new Error("ran"); } },
  "says why": (game) => game.skip("the build lacks it"),
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "throws");
    assert_eq!(t.status, Status::Error);
    assert!(t.message.starts_with("TypeError: no such thing"), "{t:?}");
    assert_eq!(status_of(&r, "skipped").status, Status::Skipped);
    assert_eq!(status_of(&r, "skipped").message, "not today");
    assert_eq!(status_of(&r, "real game only").status, Status::Skipped);
    assert_eq!(status_of(&r, "says why").message, "the build lacks it");
}

#[test]
fn a_mod_that_faults_and_one_that_does_not_start() {
    let s = a_mod(
        "faults",
        r#"import { update } from "longshot/game";
update.on(() => { throw new RangeError("out of range"); });"#,
        r#"export default {
  "its faults are seen": async (game, assert) => {
    await assert.rejects(game.frames(2), /the mod threw in game\.update at frame 1: RangeError: out of range/);
    assert.equal(game.faults.length, 1, JSON.stringify(game.faults));
    assert.equal(game.faults[0].name, "RangeError");
    assert.match(game.faults[0].message, /out of range/);
  },
  "a start refused": async (game, assert) => {
    game.revoke("state.read");
    await assert.rejects(game.start(), /PermissionError/);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "its faults are seen").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "a start refused").status, Status::Passed, "{r:#?}");
}

/// A mod the game's loader does not start, the fake game does not start either: one that asks for a permission only
/// Longshot's own mods may hold, and one whose setting is kept under a line of the options file that is Longshot's own.
#[test]
fn a_mod_the_game_refuses_does_not_start() {
    let own_line = r#"{ "id": "memory_budget", "type": "toggle", "label": "M", "default": false, "store": "options" }"#;
    for (name, fields, refusal) in [
        ("system-only", r#""permissions": ["state.read", "mods.inspect"]"#.to_owned(), "only Longshot's built-in mods"),
        ("own-line", format!(r#""permissions": ["state.read"], "settings": [{own_line}]"#), "a key of Longshot's own"),
    ] {
        let s = Scratch::new(name);
        let manifest = format!(
            r#"{{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", {fields} }}"#
        );
        s.write("mod.toml", crate::testing::toml_of(&manifest));
        s.write("src/main.js", "");
        let test = format!(
            r#"export default {{ "refused": async (game, assert) => {{
  await assert.rejects(game.start(), /{refusal}/);
}} }};"#
        );
        s.write("test/t.test.js", &test);
        let r = run_dir(&s, None);
        assert_eq!(status_of(&r, "refused").status, Status::Passed, "{name}: {r:#?}");
    }
}

#[test]
fn changed_on_ids_hears_only_those_settings() {
    let s = Scratch::new("changed-ids");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": [],
  "settings": [{ "id": "a", "type": "toggle", "label": "A" }, { "id": "b", "type": "toggle", "label": "B" },
    { "id": "c", "type": "toggle", "label": "C" }] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import log from "longshot/log";
import { changed } from "longshot/settings";
changed.on("a", ({ id }) => log.info(`one ${id}`));
changed.on(["a", "b"], ({ id }) => log.info(`two ${id}`));
changed.on(({ id }) => log.info(`all ${id}`));
for (const bad of ["nope", ["a", "nope"], [], 3]) {
  try { changed.on(bad, () => {}); log.info("refused none"); } catch (e) { log.info(`refused ${e.name}`); }
}"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "ids": async (game, assert) => {
    await game.frames(1);
    for (const id of ["a", "b", "c"]) game.setSetting(id, true);
    await game.frames(2);
    const said = game.logs.map((l) => l.text);
    assert.deepEqual(said.filter((t) => t.startsWith("one ")), ["one a"], said.join("\n"));
    assert.deepEqual(said.filter((t) => t.startsWith("two ")), ["two a", "two b"], said.join("\n"));
    assert.deepEqual(said.filter((t) => t.startsWith("all ")), ["all a", "all b", "all c"], said.join("\n"));
    assert.deepEqual(said.filter((t) => t.startsWith("refused ")),
      ["refused UnknownNameError", "refused UnknownNameError", "refused ArgumentError", "refused ArgumentError"],
      said.join("\n"));
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "ids").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_content_flag_by_its_id_in_the_mod_and_its_test() {
    let s = a_mod(
        "flag-ids",
        r#"import game, { flagChanged, flags, update } from "longshot/game";
import log from "longshot/log";
flagChanged.on((e) => log.info(`changed ${e.flag} ${e.previous} -> ${e.value}`), { flag: ":Seen" });
let said = false;
update.on(() => {
  if (said || game.state().mode !== "play" || !flags.has(":Seen")) return;
  said = true;
  log.info(`read ${flags.get(":Seen")}, set ${flags.set(":Seen", 1)}, has bad ${flags.has(":9Seen")}`);
});"#,
        r#"export default {
  "the mod's own flag by \":Seen\"": async (game, assert) => {
    game.enterMap("test-field").setFlag(":Seen", false);
    await game.frames(3);
    const said = (p) => game.logs.map((l) => l.text).filter((t) => t.startsWith(p));
    assert.deepEqual(said("read "), ["read 0, set true, has bad false"]);
    assert.equal(said("changed ").length, 1, JSON.stringify(game.logs));
    assert.match(said("changed ")[0], /^changed M[0-9a-f]{8}\.Seen 0 -> 1$/);
    assert.equal(game.flag(":Seen"), 1);
    assert.equal(game.flag(said("changed ")[0].split(" ")[1]), 1, "the same flag by its game name");
    assert.equal(game.flag(":9Seen"), undefined);
  },
};"#,
    );
    // (it writes its flag: state.write, and so says who in a session runs it)
    let manifest = MANIFEST
        .replace(r#"["state.read","#, r#"["state.read", "state.write","#)
        .replace(r#""runtime": "js","#, r#""runtime": "js", "multiplayer": "all","#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the mod's own flag by \":Seen\"").status, Status::Passed, "{r:#?}");
}

/// `player.set({ maxLife })`: Link's heart containers, whole hearts from 1 to 20. A `life` given with it is bounded by
/// the new value, and a lower value takes his life down with it.
#[test]
fn a_mod_sets_link_s_heart_containers() {
    let s = a_mod(
        "heart-containers",
        r#"import { flags, update } from "longshot/game";
import player from "longshot/player";
import actors from "longshot/actors";
import log from "longshot/log";
// (a test asks by flags: Test.Go counts the asks, Test.Max and Test.Life are what it asks for, 0 for left out)
let done = 0;
let octorok = null;
actors.spawned.on((a) => { if (a.type === "Enemy_Octorok") octorok = a.actor; });
update.on(() => {
  const go = flags.get("Test.Go");
  if (go === done) return;
  done = go;
  if (flags.get("Test.Kill")) {
    // (Test.Kill: a life of 0, his defeat)
    try { player.set({ life: 0 }); } catch (e) { log.info(`${e.name}: ${e.message}`); }
    return;
  }
  const changes = {};
  if (flags.get("Test.Max")) changes.maxLife = flags.get("Test.Max");
  if (flags.get("Test.Life")) changes.life = flags.get("Test.Life");
  // (Test.Hits: that many of the mod's actor writes queued first in the same update, hits on the Octorok)
  for (let i = 0; i < flags.get("Test.Hits"); i++) octorok.damage(1, octorok);
  try {
    // (Test.Via: the hearts by their flag, which takes his life down with them as player.set does)
    // (with Test.Life too: his life by its flag after, in the same frame, bounded by the hearts queued before it)
    if (flags.get("Test.Via")) {
      flags.set("PlayerStatus.MaxLife", changes.maxLife);
      if (changes.life) flags.set("PlayerStatus.Life", changes.life);
    } else player.set(changes);
  } catch (e) { log.info(`${e.name}: ${e.message}`); }
});"#,
        r#"// (what a mod reads of his hearts and life in each update: the watcher beside it logs both, "seen <max> <life>")
const watching = (game) => game.addMod("watch");
const seenBy = (w) =>
  w.logs.map((l) => l.text).filter((t) => t.startsWith("seen ")).map((t) => t.slice(5).split(" ").map(Number));
const ask = (game, max, life = 0) =>
  game.setFlag("Test.Max", max).setFlag("Test.Life", life).setFlag("Test.Go", game.flag("Test.Go") + 1);
const start = (game, hearts) =>
  game.enterMap("test-field").setPlayer({ life: hearts, maxLife: hearts }).setFlag("Test.Go", 0).setFlag("Test.Via", 0).setFlag("Test.Kill", 0)
    .setFlag("Test.Hits", 0);
export default {
  "more hearts, filled in the same call: a mod never reads his life above them": async (game, assert) => {
    const w = watching(game);
    start(game, 12);
    await game.frames(1);
    ask(game, 40, 40);
    await game.frames(30);
    const seen = seenBy(w);
    assert.ok(seen.every(([max, life]) => life <= max), JSON.stringify(seen.slice(0, 5)));
    assert.deepEqual(seen.at(-1), [40, 40]);
  },
  "one heart is the least": async (game, assert) => {
    start(game, 12);
    await game.frames(1);
    ask(game, 4, 4);
    await game.frames(10);
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [4, 4]);
  },
  "fewer hearts take his life down with them": async (game, assert) => {
    start(game, 40);
    await game.frames(1);
    ask(game, 16);
    await game.frames(30);
    assert.equal(game.flag("PlayerStatus.MaxLife"), 16);
    assert.equal(game.flag("PlayerStatus.Life"), 16);
  },
  "the hearts by their flag take his life down with them too": async (game, assert) => {
    start(game, 40);
    game.setFlag("Test.Via", 1);
    await game.frames(1);
    ask(game, 16);
    await game.frames(30);
    assert.equal(game.flag("PlayerStatus.MaxLife"), 16);
    assert.equal(game.flag("PlayerStatus.Life"), 16);
  },
  "more hearts by their flag, then filled by the life's in the same frame": async (game, assert) => {
    const w = watching(game);
    start(game, 12);
    game.setFlag("Test.Via", 1);
    await game.frames(1);
    ask(game, 80, 80);
    await game.frames(2);
    assert.deepEqual(seenBy(w).at(-1), [80, 80], "read by a mod the next frame: " + JSON.stringify(seenBy(w).slice(-2)));
  },
  "a life of 0 is his defeat, through his life component, and is not undone": async (game, assert) => {
    start(game, 12);
    game.setFlag("Test.Kill", 1);
    await game.frames(1);
    ask(game, 0);
    await game.frames(10);
    assert.deepEqual(game.logs, [], "nothing thrown");
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [12, 0]);
    await game.turnOff();
    await game.frames(4);
    assert.equal(game.flag("PlayerStatus.Life"), 0, "a defeat stays");
  },
  "a life written alone is kept by the game's copy of his life component, and undone with the mod": async (game, assert) => {
    start(game, 40);
    await game.frames(1);
    ask(game, 0, 8);
    await game.frames(30);
    // (the fake game copies his life component into the flag each frame, as the game does: a flag written alone would
    //  be put back, so 8 held for 30 frames is the component's)
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [40, 8]);
    await game.turnOff();
    await game.frames(4);
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [40, 40], "his life as it was");
  },
  "the mod off after it lowered the hearts: the hearts back first, his life never above them": async (game, assert) => {
    const w = watching(game);
    start(game, 40);
    await game.frames(1);
    ask(game, 16);
    await game.frames(4);
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [16, 16]);
    await game.turnOff();
    await game.frames(6);
    const seen = seenBy(w);
    assert.ok(seen.every(([max, life]) => life <= max), JSON.stringify(seen));
    assert.deepEqual(seen.at(-1), [40, 40], "both as they were");
  },
  "the mod off after the game lowered the hearts it raised: his life put back no higher than them": async (game, assert) => {
    start(game, 12);
    await game.frames(1);
    ask(game, 40, 40);
    await game.frames(4);
    game.setPlayer({ maxLife: 8 });
    await game.frames(1);
    await game.turnOff();
    await game.frames(4);
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [8, 8],
      "the game's hearts kept; his life back down to 12, held to them");
  },
  "the mod off after the game healed him above the hearts it gave back: his life down first, never above them": async (game, assert) => {
    start(game, 12);
    await game.frames(1);
    ask(game, 40);
    await game.frames(4);
    game.setPlayer({ life: 40 });
    await game.frames(2);
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [40, 40], "healed by the game");
    await game.turnOff();
    const seen = [[game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")]];
    for (let i = 0; i < 6; i++) {
      await game.frames(1);
      seen.push([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")]);
    }
    assert.ok(seen.every(([max, life]) => life <= max), JSON.stringify(seen));
    assert.deepEqual(seen.at(-1), [12, 12], "the hearts as they were, his life taken down to them");
  },
  "refused whole when his life cannot be queued, taken with room for it": async (game, assert) => {
    // (fewer hearts bring his life down with them: the call needs 2 of the mod's 64 actor writes a frame)
    start(game, 40);
    game.setActor("o", { type: "Enemy_Octorok", life: 200, maxLife: 200 });
    await game.frames(1);
    game.setFlag("Test.Hits", 63);
    ask(game, 16);
    await game.frames(4);
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [40, 40], "nothing written");
    assert.deepEqual(game.writes.map((w) => [w.flag, w.result]), [["PlayerStatus.MaxLife", "WriteRefusedError"]]);
    game.setFlag("Test.Hits", 62);
    ask(game, 16);
    await game.frames(4);
    assert.deepEqual([game.flag("PlayerStatus.MaxLife"), game.flag("PlayerStatus.Life")], [16, 16], "taken with 62");
  },
  "refused, not clamped: part of a heart, below 1, too many, a life over the new hearts": async (game, assert) => {
    start(game, 12);
    await game.frames(1);
    for (const [max, life] of [[14, 0], [-4, 0], [84, 0], [16, 20]]) {
      ask(game, max, life);
      await game.frames(2);
    }
    assert.equal(game.flag("PlayerStatus.MaxLife"), 12);
    assert.equal(game.logs.length, 4, JSON.stringify(game.logs));
    assert.match(game.logs[0].text, /ArgumentError.*whole number of hearts/);
    assert.deepEqual(game.writes.map((w) => w.result), ["ArgumentError", "ArgumentError", "ArgumentError", "ArgumentError"]);
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#"["state.read","#, r#"["state.read", "state.write", "actors.read", "actors.write","#)
        .replace(r#""runtime": "js","#, r#""runtime": "js", "multiplayer": "all","#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    // (the watcher: what a mod reads of his hearts and life in its update, each frame)
    s.write(
        "watch/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/watch", "name": "Watch", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read"] }"#,
        ),
    );
    s.write(
        "watch/src/main.js",
        r#"import { flags, update } from "longshot/game";
import log from "longshot/log";
update.on(() => log.info(`seen ${flags.get("PlayerStatus.MaxLife")} ${flags.get("PlayerStatus.Life")}`));"#,
    );
    let r = run_dir(&s, None);
    for t in r.tests.iter() {
        assert_eq!(t.status, Status::Passed, "{r:#?}");
    }
    assert_eq!(r.tests.len(), 12, "{r:#?}");
}

/// A counter (an Int flag other than Link's life and magic) written with `flags.set` goes through the game's Int adder
/// (#3766), so the fake game has one: each write is taken, and the test reads the value back, up, down and by a
/// difference past the adder's 32 bits (given in parts, in order).
#[test]
fn a_counter_written_by_the_mod_is_read_back_by_its_test() {
    let s = a_mod(
        "counter",
        r#"import game, { flags, update } from "longshot/game";
import log from "longshot/log";
const steps = new Map([[7, 10], [10, -5], [-5, 2147483647]]);
const done = new Set();
update.on(() => {
  if (game.state().mode !== "play" || !flags.has("Test.Count")) return;
  const now = flags.get("Test.Count");
  if (!steps.has(now) || done.has(now)) return;
  done.add(now);
  try { flags.set("Test.Count", steps.get(now)); log.info(`set ${now} -> ${steps.get(now)}`); }
  catch (e) { log.info(`refused ${e.message}`); }
});"#,
        r#"export default {
  "the counter": async (game, assert) => {
    game.enterMap("test-field").setFlag("Test.Count", 7, { kind: "int" });
    await game.frames(10);
    const said = game.logs.map((l) => l.text).filter((t) => t.startsWith("set ") || t.startsWith("refused "));
    assert.deepEqual(said, ["set 7 -> 10", "set 10 -> -5", "set -5 -> 2147483647"]);
    assert.equal(game.flag("Test.Count"), 2147483647);
  },
};"#,
    );
    // (it writes a flag: state.write, and so says who in a session runs it)
    let manifest = MANIFEST
        .replace(r#"["state.read","#, r#"["state.read", "state.write","#)
        .replace(r#""runtime": "js","#, r#""runtime": "js", "multiplayer": "all","#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the counter").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_list_of_flags_is_told_its_changes_once_a_frame() {
    let s = a_mod(
        "flags-list",
        r#"import { flagChanged, flagsChanged } from "longshot/game";
import log from "longshot/log";
const told = (e) => e.changes.map((c) => `${c.flag} ${c.previous}->${c.value}`).join(", ");
flagsChanged.on((e) => log.info(`list ${told(e)} ${e.changes.every((c) => c.frame === e.frame)}`),
  { flags: ["Test.B", ":Seen", "Test.A", "Test.B"] });
flagsChanged.on((e) => log.info(`other ${told(e)}`), { flags: ["Test.C"] });
flagChanged.on((e) => log.info(`one ${e.flag}`), { flag: "Test.C" });
for (const bad of [[], ["Test.A", ""], ["Nope.Flag"], [3], "Test.A", undefined]) {
  try { flagsChanged.on(() => {}, bad === undefined ? undefined : { flags: bad }); log.info("refused none"); }
  catch (e) { log.info(`refused ${e.name}`); }
}"#,
        r#"// (the content flag's game name: "M", the FNV-1a of the mod's id, "." and its id, as content.flag makes it)
let h = 0x811c9dc5;
for (const c of "local/t") h = Math.imul(h ^ c.charCodeAt(0), 0x01000193) >>> 0;
const SEEN = "M" + h.toString(16).padStart(8, "0") + ".Seen";
export default {
  "a list's changes in one call": async (game, assert) => {
    game.enterMap("test-field").setFlag("Test.A", 0).setFlag("Test.B", 0).setFlag("Test.C", 0).setFlag(":Seen", false);
    await game.frames(2);
    game.setFlag("Test.A", 5).setFlag("Test.B", 1).setFlag(":Seen", true);
    await game.frames(1);
    game.setFlag("Test.C", 2);
    await game.frames(1);
    game.setFlag("Test.A", 6);
    await game.frames(2);
    const said = (p) => game.logs.map((l) => l.text).filter((t) => t.startsWith(p));
    const all = game.logs.map((l) => l.text).join("\n");
    assert.deepEqual(said("list "), [`list Test.B 0->1, ${SEEN} 0->1, Test.A 0->5 true`, "list Test.A 5->6 true"], all);
    assert.deepEqual(said("other "), ["other Test.C 0->2"], all);
    assert.deepEqual(said("one "), ["one Test.C"], "flagChanged beside it, for its own flag alone");
    assert.deepEqual(said("refused "), ["refused ArgumentError", "refused ArgumentError", "refused UnknownNameError",
      "refused ArgumentError", "refused ArgumentError", "refused ArgumentError"], all);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "a list's changes in one call").status, Status::Passed, "{r:#?}");
}

/// `longshot/progress` on the fake game: the catalogue, its lists and its texts, the states read at a save's first call, and
/// `changed` telling only the lines a flag or a placement moved, once a read sees it; beside it, a load's
/// `items.checksReset` and `storage.save.loaded`'s `playthroughId`.
#[test]
fn the_progress_states_follow_the_save_and_tell_their_changes() {
    let s = Scratch::new("progress-states");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/p", "name": "P", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "items.read", "storage"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { update } from "longshot/game";
import { checksReset, granted } from "longshot/items";
import { catalogue, changed, details, lists, states, text } from "longshot/progress";
import { save } from "longshot/storage";
import log from "longshot/log";
const FALL = "heart.gerudo_valley.waterfall", POE = "chest.hyrule_field.north_poe_chest";
const { kinds, rewards, areas, stats, needsWords } = lists();
log.info(`kinds ${kinds.map((k) => k.key).join(",")} ${text(kinds[4].textKey, { language: "en" })} ${rewards.map((r) => r.key).join(",")} ${text(rewards[7].textKey, { language: "fr" })} ${areas[0].key} ${stats.length} ${text(needsWords.find((w) => w.key === "or").textKey, { language: "fr" })}`);
checksReset.on(() => log.info("reset"));
granted.on((e) => log.info(`granted ${e.item} ${e.currentSave} ${e.pendingPlaythroughId}`));
save.loaded.on((e) => log.info(`loaded ${typeof e.playthroughId}`));
// (asked once the test has given the fake game its maps: the first ask resolves the catalogue's placements)
let n = 0, ids = null;
update.on(async () => {
  ++n;
  if (n === 2) {
    log.info(`before ${states()}`);
    const lines = await catalogue(), d = await details();
    ids = lines.map((l) => l.id);
    log.info(`catalogue ${ids.length > 400} ${lines[ids.indexOf(FALL)].placements} ${lines[ids.indexOf(POE)].placements} ${d[ids.indexOf(POE)].test} ${text(POE, { language: "fr" }) !== text(POE, { language: "en" })} ${text("no.such.key")} ${"effects" in lines[0]}`);
    changed.on((e) => {
      const mine = e.lines.filter((l) => l.id === FALL || l.id === POE).map((l) => `${l.id} ${l.previous}->${l.state}`);
      log.info(`changed ${e.lines.length === ids.length ? "all" : "some"} ${mine.join(", ")}`);
    });
  }
  if (n === 6) {
    const st = states();
    log.info(`states ${st.length === ids.length} ${st[ids.indexOf(FALL)]} ${st[ids.indexOf(POE)]}`);
  }
});"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "states and their changes": async (game, assert) => {
    // (made-up placements for the two lines' maps, as the player's game would give them: the Poe chest is the second
    // of its actor there by id; every other map is missing, its lines never done)
    game.contentData({ placements: {
      GerudoValley_Adult: [{ id: "00000000000b0001", actor: "Obj_GerudoValley_Heart_Piece" }],
      HyruleField_Adult: [{ id: "00000000000a0009", actor: "Obj_TBox_A_01" }, { id: "00000000000a0002", actor: "Obj_TBox_A_01" }],
    } });
    game.enterMap("test-field");
    game.saveGame(0);
    game.loadSlot(0);
    await game.frames(90);
    game.setFlag("IsGet.Weapon_Sword_Master", true);
    game.takeItem("Item_Bomb");
    await game.frames(90);
    game.checkPlace("00000000000b0001");
    game.setFlag("IsTreasureBoxOpen.655369", true);
    await game.frames(90);
    // (the slot loaded again: its saved values back, the items' watch told of it, the states told as a whole)
    game.loadSlot(0);
    await game.frames(90);
    const said = (p) => game.logs.map((l) => l.text).filter((t) => t.startsWith(p));
    const all = game.logs.map((l) => l.text).join("\n");
    assert.deepEqual(said("before "), ["before null"], "nothing before the placements are resolved: " + all);
    assert.deepEqual(said("catalogue "), ["catalogue true 00000000000b0001 00000000000a0009 bool IsTreasureBoxOpen.655369 0 true null false"], all);
    assert.deepEqual(said("kinds "), [
      "kinds story,quest,minigame,trade,chest,heart,fairy,bean,poe,skulltula Chests item,heart,skulltula,fairy,rupees,dungeon,upgrade,other Tout le reste KokiriForest 5 ou",
    ], all);
    assert.deepEqual(said("states "), ["states true available locked"], all);
    assert.deepEqual(said("changed "), [
      "changed all heart.gerudo_valley.waterfall null->available, chest.hyrule_field.north_poe_chest null->locked",
      "changed some chest.hyrule_field.north_poe_chest locked->available",
      "changed some heart.gerudo_valley.waterfall available->done, chest.hyrule_field.north_poe_chest available->done",
      "changed all heart.gerudo_valley.waterfall null->available, chest.hyrule_field.north_poe_chest null->locked",
    ], all);
    assert.deepEqual(said("reset"), ["reset", "reset"], "the watch's first places, taken as it went on, and the second load's: " + all);
    assert.deepEqual(said("granted "), ["granted Item_Bomb true null"], "of the playthrough loaded: " + all);
    assert.ok(said("loaded ").includes("loaded string"), all);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "states and their changes").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_listener_without_its_permission_does_not_keep_the_progress_reads_going() {
    // (state.read taken back while changed's listener stays: the game must not read for it, else a change made
    // meanwhile is read and told to no one, and never told once the permission is back)
    let s = a_mod(
        "progress-revoked",
        r#"import { changed } from "longshot/progress";
import log from "longshot/log";
const POE = "chest.hyrule_field.north_poe_chest";
changed.on((e) => {
  const poe = e.lines.find((l) => l.id === POE);
  log.info(`changed ${e.lines.length > 400 ? "all" : "some"}` + (poe ? ` poe ${poe.previous}->${poe.state}` : ""));
});"#,
        r#"export default {
  "a change made while the permission is away is told once it is back": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    game.loadSlot(0);
    await game.frames(120);
    game.revoke("state.read");
    await game.frames(10);
    game.setFlag("IsGet.Weapon_Sword_Master", true);
    await game.frames(150);
    game.grant("state.read");
    await game.frames(150);
    const said = game.logs.map((l) => l.text).filter((t) => t.startsWith("changed "));
    assert.deepEqual(said, ["changed all poe null->locked", "changed some poe locked->available"], game.logs.map((l) => l.text).join("\n"));
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "a change made while the permission is away is told once it is back");
    assert_eq!(t.status, Status::Passed, "{r:#?}");
}

#[test]
fn songs_played_their_filter_and_a_flag_bound_to_how() {
    let s = a_mod(
        "songs",
        r#"import { paused, songPlayed } from "longshot/game";
import log from "longshot/log";
paused.on((e) => log.info(`pause ${e.paused} ${e.frame}`));
songPlayed.on((e) => log.info(`song ${e.song} ${e.source}`));
songPlayed.on((e) => log.info(`frame song ${e.frame}`));
songPlayed.on((e) => log.info(`suns sung ${e.frame > 0}`), { song: "sunsSong", source: "microphone" });"#,
        r#"// (the bound flag's game name: "M", the FNV-1a of the mod's id, "." and its id, as content.flag makes it)
let h = 0x811c9dc5;
for (const c of "local/t") h = Math.imul(h ^ c.charCodeAt(0), 0x01000193) >>> 0;
const SUNG = "M" + h.toString(16).padStart(8, "0") + ".Sung";
export default {
  "songs": async (game, assert) => {
    game.enterMap("test-field").setFlag(SUNG, false, { kind: "bool" });
    await game.frames(1);
    const said = () => game.logs.map((l) => l.text).filter((t) => t.startsWith("song ") || t.startsWith("suns "));
    game.playSong("sunsSong", { source: "microphone" });
    assert.equal(game.flag(SUNG), 1, "set at once, heard");
    await game.frames(1);
    assert.deepEqual(said(), ["song sunsSong microphone", "suns sung true"]);
    game.playSong("preludeOfLight");
    assert.equal(game.flag(SUNG), 0, "set at once, on the buttons");
    game.playSong("sunsSong", { source: "buttons" });
    await game.frames(1);
    assert.deepEqual(said().slice(2), ["song preludeOfLight buttons", "song sunsSong buttons"]);
    assert.throws(() => game.playSong("songOfNothing"), /no song by that name/);
    game.setGamePaused(true);
    game.playSong("sunsSong");
    await game.frames(1);
    const ordered = game.logs.map((l) => l.text).filter((t) => t.startsWith("pause ") || t.startsWith("frame song "));
    const last = ordered.slice(-2);
    assert.equal(last[0].split(" ")[0], "pause");
    assert.equal(last[1].split(" ")[0], "frame");
    assert.equal(last[0].split(" ")[2], last[1].split(" ")[2]);
  },
};"#,
    );
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "content": "src/content.js", "permissions": ["state.read", "content.add"],
  "multiplayer": "all" }"#,
        ),
    );
    s.write(
        "src/content.js",
        r#"import { flag } from "longshot/content";
flag({ id: "Sung", kind: "bool", bind: "ocarina.sung" });"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "songs").status, Status::Passed, "{r:#?}");
}

#[test]
fn boolexp_flags_and_enum_values_by_name() {
    let s = a_mod(
        "exps",
        r#"import { flags, update } from "longshot/game";
import log from "longshot/log";
update.on(() => log.info(`exp ${flags.evaluate("Door_IsAfter_Step01_Exp")} ${flags.enumValue("Step_Door")}`));"#,
        r#"export default {
  "exps": async (game, assert) => {
    game.setGameDataList({
      enums: { Step_Door: ["NotReady", "Ready", "Step01", "Complete"] },
      boolExps: {
        Door_IsAfter_Step01_Exp: [[12, "Step_Door"], [2, "Step01"], [0, "Door_Locked"], [5], [3]],
        Door_IsBefore_Exp: [[11, "Step_Door"], [2, "Ready"]],
        Odd_Exp: [[13, "Count"], [16, 0]],
      },
    });
    game.enterMap("test-field").setFlag("Step_Door", "Ready", { kind: "enum" }).setFlag("Door_Locked", false, { kind: "bool" });
    await game.frames(1);
    game.setFlag("Step_Door", "Complete", { kind: "enum" });
    await game.frames(1);
    game.setFlag("Door_Locked", true, { kind: "bool" });
    await game.frames(1);
    const said = game.logs.map((l) => l.text).filter((t) => t.startsWith("exp "));
    assert.deepEqual(said.slice(-3), ["exp false Ready", "exp true Complete", "exp false Complete"]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "exps").status, Status::Passed, "{r:#?}");
}

#[test]
fn float_flags_by_name() {
    let s = a_mod(
        "float",
        "",
        r#"import { has } from "longshot";
import { flags } from "longshot/game";
export default {
  "float": async (game, assert) => {
    const best = "DreamWorld_TimeTrial.Enemy_DungeonBoss_Gohma.BestTimeFrame";
    game.enterMap("test-field").setFlag(best, 2400.5, { kind: "float" });
    game.setFlag("PlayerStatus.Life", 12, { kind: "int" });
    await game.frames(1);
    assert.ok(has("game.flags.getFloat"));
    assert.equal(flags.kind(best), "floatingPoint");
    assert.ok(flags.exists(best));
    assert.equal(flags.getFloat(best), 2400.5);
    assert.equal(flags.has(best), false);
    assert.deepEqual(flags.getMany([best, "PlayerStatus.Life"]), [null, 12]);
    assert.throws(() => flags.get(best));
    for (const name of ["PlayerStatus.Life", "MissingFloat"]) {
      assert.throws(() => flags.getFloat(name), { name: "UnknownNameError", list: "flags", value: name });
    }
    game.setFlag(best, 0, { kind: "float" });
    await game.frames(1);
    assert.equal(flags.getFloat(best), 0);
    // A finite JS number outside the f32 range becomes infinity in the game's float slot.
    game.setFlag(best, 1e39, { kind: "float" });
    await game.frames(1);
    assert.ok(flags.exists(best));
    assert.equal(flags.getFloat(best), null);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "float").status, Status::Passed, "{r:#?}");
}

#[test]
fn text_flags_by_name() {
    let s = a_mod(
        "text",
        r#"import { flags, update } from "longshot/game";
import log from "longshot/log";
// (a number flag is no text flag: `get` reads it)
const refused = (name) => { try { flags.text(name); return "read"; } catch (e) { return e.name; } };
update.on(() => log.info(`mask "${flags.text("PlayerStatus.EquipHeadArmor")}" ${refused("PlayerStatus.Life")}`));"#,
        r#"export default {
  "text": async (game, assert) => {
    game.enterMap("test-field").setFlag("PlayerStatus.EquipHeadArmor", "", { kind: "text" });
    game.setFlag("PlayerStatus.Life", 12, { kind: "int" });
    await game.frames(1);
    game.setFlag("PlayerStatus.EquipHeadArmor", "Armor_Child_Mask_Bunny", { kind: "text" });
    await game.frames(1);
    const said = game.logs.map((l) => l.text).filter((t) => t.startsWith("mask "));
    assert.deepEqual(said.slice(-2),
      ['mask "" UnknownNameError', 'mask "Armor_Child_Mask_Bunny" UnknownNameError']);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "text").status, Status::Passed, "{r:#?}");
}

#[test]
fn game_paused_precedes_pause_page_and_footer_events() {
    let s = a_mod(
        "pause-page-order",
        r#"import { paused, pauseMenu } from "longshot/game";
import log from "longshot/log";
const page = pauseMenu.addPage({ id: "notes", label: "Notes" });
const button = pauseMenu.addFooterButton(page, { label: "Read" });
paused.on(e => log.info("paused " + e.game));
page.onEnter.on(() => log.info("enter"));
page.onExit.on(() => log.info("exit"));
button.pressed.on(() => log.info("press"));"#,
        r#"export default {
  "pause order": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    game.menu.openPause({ id: "notes" }).pressFooter(0);
    await game.frames(1);
    game.menu.closePause();
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["paused true", "enter", "press", "paused false", "exit"]);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "pause order").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_permission_change_keeps_the_retained_bodys_geometry() {
    let s = a_mod(
        "pause-geometry",
        r#"import { createPausePage, Box, List, h } from "longshot/ui";
import log from "longshot/log";
const page = createPausePage({ id: "notes", label: "Notes" });
const style = { size: { width: 300, height: 240 } };
page.mount(h(Box, { style, onLayout: () => log.info("layout") },
  h(List, { style, count: 100, itemSize: 24, render: () => h(Box, {}), onRange: () => log.info("range") })));
"#,
        r#"export default {
  "geometry": async (game, assert) => {
    game.grant("ui.pausemenu").enterMap("test-field");
    await game.frames(2);
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    game.revoke("ui.pausemenu");
    await game.frames(1);
    game.grant("ui.pausemenu");
    await game.frames(1);
    game.menu.selectPage({ id: "notes" });
    await game.frames(2);
    assert.deepEqual(game.logs.map(l => l.text).sort(), ["layout", "range"]);
  },
};"#,
    );
    let manifest = MANIFEST.replace("ui.hud", r#"ui.hud"], "optionalPermissions": ["ui.pausemenu"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "geometry").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_hiding_from_exit_restores_the_stock_page_on_a_cached_reopen() {
    let s = a_mod(
        "pause-return",
        "",
        r#"import { pauseMenu } from "longshot/game";
export default {
  "return": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const page = pauseMenu.addPage({ id: "notes", label: "Notes" });
    page.onExit.on(() => page.setVisible(false));
    game.menu.openPause("equipment").selectPage(game.menu.pausePages[4]);
    await game.frames(1);
    assert.equal(page.isActive(), true);
    game.setGamePaused(false);
    await game.frames(1);
    assert.equal(game.menu.activePage, null);
    assert.equal(game.menu.pausePages.length, 4);
    game.setGamePaused(true);
    await game.frames(1);
    assert.equal(game.menu.activePage, "equipment");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "return").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_footer_dispatch_stops_when_a_listener_ends_the_visit() {
    let s = a_mod(
        "pause-visit",
        "",
        r#"import { pauseMenu } from "longshot/game";
export default {
  "visit": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const page = pauseMenu.addPage({ id: "notes", label: "Notes" });
    const first = pauseMenu.addFooterButton(page, { label: "First" });
    const second = pauseMenu.addFooterButton(page, { label: "Second" });
    const menu = game.menu, tab = menu.pausePages[4], events = [];
    let close = false;
    first.pressed.on(() => {
      events.push("first");
      if (close)
        game.setGamePaused(false); // The game can keep the screen and its selected page cached.
      else
        menu.selectPage("items").selectPage(tab);
    });
    second.pressed.on(() => events.push("second"));
    menu.openPause(tab).pressFooter(0).pressFooter(1);
    await game.frames(1);
    assert.deepEqual(events, ["first"]);
    menu.pressFooter(1);
    await game.frames(1);
    assert.deepEqual(events, ["first", "second"]);
    close = true;
    menu.pressFooter(0).pressFooter(1);
    await game.frames(1);
    assert.equal(page.isActive(), false);
    assert.deepEqual(events, ["first", "second", "first"]);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "visit").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_body_dispatch_rechecks_the_visit_between_change_and_submit() {
    let s = a_mod(
        "pause-submit",
        "",
        r#"import { createPausePage, Pressable, TextInputBase, Window, h, mount } from "longshot/ui";
export default {
  "submit": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const page = createPausePage({ id: "notes", label: "Notes" });
    const menu = game.menu, tab = menu.pausePages[4], events = [];
    page.mount(h(TextInputBase, {
      label: "Title", value: "",
      onChange(text) {
        events.push(text);
        if (text === "hide") page.setVisible(false);
        if (text === "return") menu.selectPage("items").selectPage(tab);
      },
      onSubmit: () => events.push("submit")
    }));
    mount(h(Window, { title: "Other" }, h(Pressable, { label: "Separate", onPress: () => events.push("window") })),
      { open: true });
    menu.openPause(tab);
    await game.frames(2);
    const input = game.ui.find({ kind: "TextInput", label: "Title" });
    const other = game.ui.find({ kind: "Pressable", label: "Separate" });
    game.ui.submit(input, "hide");
    game.ui.activate(other);
    await game.frames(1);
    assert.deepEqual(events, ["hide", "window"]);
    page.setVisible(true);
    menu.selectPage(tab);
    await game.frames(1);
    game.ui.submit(input, "return");
    await game.frames(1);
    assert.deepEqual(events, ["hide", "window", "return"]);
    game.ui.submit(input, "stay");
    await game.frames(1);
    assert.deepEqual(events, ["hide", "window", "return", "stay", "submit"]);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", r#"ui.window", "ui.pausemenu"#)));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "submit").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_runner_can_mount_and_interact_with_its_own_page() {
    let s = a_mod(
        "pause-runner-body",
        "",
        r#"import { createPausePage, Pressable, h } from "longshot/ui";
export default {
  "runner body": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const page = createPausePage({ id: "notes", label: "Notes" });
    const events = [], style = { size: { width: 180, height: 44 } };
    page.mount(h(Pressable, { style, label: "Read", onPress: () => events.push("body") }));
    game.menu.openPause(game.menu.pausePages[4]);
    await game.frames(2);
    game.ui.click(game.ui.find({ kind: "Pressable", label: "Read" }));
    await game.frames(1);
    assert.deepEqual(events, ["body"]);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "runner body").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_permission_withdraws_controls_and_cancels_pending_events() {
    let s = a_mod(
        "pause-revoke",
        r#"import { pauseMenu } from "longshot/game";
import { createPausePage, Pressable, Window, h, mount, useState } from "longshot/ui";
import log from "longshot/log";
const page = createPausePage({ id: "notes", label: "Notes" });
let setSuffix;
function Body({ label }) {
  const [suffix, change] = useState("");
  setSuffix = change;
  return h(Pressable, { label: label + suffix, onPress: () => log.info("body") });
}
const body = page.mount(h(Body, { label: "Open" }));
function refresh() {
  log.info("window");
  setSuffix(" again");
  body.update(h(Body, { label: "Read" }));
}
mount(h(Window, { title: "Other" }, h(Pressable, { label: "Separate", onPress: refresh })), { open: true });
page.onEnter.on(() => log.info("enter " + body.isMounted));
page.onExit.on(() => log.info("exit"));
page.addFooterButton({ label: "Read", button: "x" }).pressed.on(() => log.info("press"));
const hidden = createPausePage({ id: "private", label: "Private" });
hidden.setVisible(false);
pauseMenu.addButton({ label: "System action" });"#,
        r#"export default {
  "withdraw and restore": async (game, assert) => {
    game.grant("ui.pausemenu").enterMap("test-field");
    await game.frames(2);
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    const body = game.ui.find({ kind: "Pressable", label: "Open" });
    game.ui.activate(body);
    game.ui.activate(game.ui.find({ kind: "Pressable", label: "Separate" }));
    game.menu.pressFooterButton("x");
    game.revoke("ui.pausemenu");
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["enter true", "window"]);
    assert.deepEqual(game.menu.pausePages, ["collection", "equipment", "items", "system"]);
    assert.deepEqual(game.menu.pauseButtons, []);
    assert.deepEqual(game.menu.pauseFooter, []);
    assert.throws(() => game.menu.selectPage({ id: "notes" }), /no visible pause page/);
    game.grant("ui.pausemenu");
    await game.frames(1);
    assert.equal(game.menu.pausePages.length, 5);
    assert.deepEqual(game.menu.pauseButtons, ["System action"]);
    game.menu.selectPage({ id: "notes" });
    assert.equal(game.ui.find({ kind: "Pressable", label: "Read again" }).id, body.id);
    game.ui.activate(body);
    game.menu.pressFooterButton("x");
    await game.frames(1);
    const expected = ["enter true", "window", "body", "enter true", "press"];
    assert.deepEqual(game.logs.map(l => l.text), expected);
    game.ui.activate(body);
    game.menu.pressFooter(0);
    game.revoke("ui.pausemenu").grant("ui.pausemenu");
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), expected);
    assert.deepEqual(game.menu.pauseFooter, []);
    game.menu.closePause();
  },
};"#,
    );
    let manifest = MANIFEST.replace("ui.hud", r#"ui.window"], "optionalPermissions": ["ui.pausemenu"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "withdraw and restore").status, Status::Passed, "{r:#?}");
}

#[test]
fn restoring_a_pause_grant_clears_only_a_previously_delivered_grab() {
    let s = a_mod(
        "pause-revoke-grab",
        r#"import { Box, createPausePage, Pressable, h } from "longshot/ui";
import log from "longshot/log";
const row = label => h(Pressable, { label, autoFocus: label === "First", style: { size: { width: 200, height: 40 } } });
createPausePage({ id: "notes", label: "Notes" }).mount(h(Box, {
  onGrab: i => log.info("grab " + i),
  onReorder: () => log.info("move"),
}, row("First"), row("Second")));"#,
        r#"export default {
  "retained grip": async (game, assert) => {
    game.grant("ui.pausemenu").enterMap("test-field");
    await game.frames(2);
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    const grab = () => game.ui.key(0x20, { ctrl: true });
    const events = () => game.logs.map(l => l.text);
    grab();
    await game.frames(1);
    assert.deepEqual(events(), ["grab 0"]);
    game.ui.nav("down");
    game.revoke("ui.pausemenu");
    await game.frames(3);
    assert.deepEqual(events(), ["grab 0"], "no callbacks while suspended");
    game.grant("ui.pausemenu");
    await game.frames(1);
    assert.deepEqual(events(), ["grab 0", "grab -1"], "reset even on an empty frame");

    game.menu.selectPage({ id: "notes" });
    await game.frames(1);
    grab();
    await game.frames(1);
    game.revoke("ui.pausemenu").grant("ui.pausemenu");
    await game.frames(3);
    const expected = ["grab 0", "grab -1", "grab 0", "grab -1"];
    assert.deepEqual(events(), expected, "a late release must not reset twice");

    game.menu.selectPage({ id: "notes" });
    await game.frames(1);
    grab();
    game.revoke("ui.pausemenu").grant("ui.pausemenu");
    await game.frames(3);
    assert.deepEqual(events(), expected, "a discarded pickup needs no reset");
    game.menu.closePause();
  },
};"#,
    );
    let manifest =
        MANIFEST.replace(r#""permissions": ["state.read", "ui.hud"]"#, r#""optionalPermissions": ["ui.pausemenu"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "retained grip").status, Status::Passed, "{r:#?}");
}

#[test]
fn restarting_the_tested_mod_clears_the_runners_retained_pause_grab() {
    let s = a_mod(
        "pause-runner-grab",
        "",
        r#"import { Box, createPausePage, Pressable, h } from "longshot/ui";
export default {
  "runner grip": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const page = createPausePage({ id: "notes", label: "Notes" });
    const events = [];
    const row = label => h(Pressable, { label, autoFocus: label === "First", style: { size: { width: 200, height: 40 } } });
    page.mount(h(Box, {
      onGrab: i => events.push(i),
      onReorder: () => events.push("move"),
    }, row("First"), row("Second")));
    const tab = game.menu.pausePages[4];
    game.menu.openPause(tab);
    await game.frames(2);
    game.ui.key(0x20, { ctrl: true });
    await game.frames(1);
    assert.deepEqual(events, [0]);
    game.ui.nav("down");
    await game.turnOff();
    await game.frames(3);
    assert.deepEqual(events, [0], "no callbacks while the runner lacks access");
    await game.turnOn();
    await game.frames(2);
    assert.deepEqual(events, [0, -1], "the retained list returns to idle exactly once");
    game.menu.selectPage(tab);
    await game.frames(2);
    assert.deepEqual(events, [0, -1], "reopening the page cannot replay the move");
    game.menu.closePause();
    page.release();
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "runner grip").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_permission_drops_a_press_that_finishes_after_the_grant_returns() {
    let s = a_mod(
        "pause-revoke-late",
        r#"import { createPausePage, Pressable, Window, h, mount } from "longshot/ui";
import log from "longshot/log";
const button = label => h(Pressable, { label, onPress: () => log.info(label) });
createPausePage({ id: "notes", label: "Notes" }).mount(button("Body"));
mount(h(Window, { title: "Other" }, button("Window")), { open: true });"#,
        r#"export default {
  "late input": async (game, assert) => {
    game.grant("ui.pausemenu").enterMap("test-field");
    await game.frames(2);
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    const body = game.ui.find({ kind: "Pressable", label: "Body" });
    game.ui.activate(body);
    game.ui.activate(game.ui.find({ kind: "Pressable", label: "Window" }));
    game.revoke("ui.pausemenu").grant("ui.pausemenu");
    await game.frames(1);
    assert.deepEqual(game.logs, [], "the present is still in flight");
    game.menu.selectPage({ id: "notes" });
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["Window"], "only the independent window's input survives");
    game.ui.activate(body);
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["Window", "Body"]);
  },
};"#,
    );
    let manifest = MANIFEST.replace("ui.hud", r#"ui.window"], "optionalPermissions": ["ui.pausemenu"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    ui::DELAY_NEXT_PRESS.set(true);
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "late input").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_cached_reopen_rejects_late_body_input() {
    let s = a_mod(
        "pause-reopen-late",
        r#"import { createPausePage, Pressable, h } from "longshot/ui";
import log from "longshot/log";
createPausePage({ id: "map", label: "Map" });
const page = createPausePage({ id: "notes", label: "Notes" });
page.mount(h(Pressable, { label: "Read", onPress: () => log.info("body") }));"#,
        r#"const delayed = (previous, close) => async (game, assert) => {
  game.enterMap("test-field");
  await game.frames(2);
  game.menu.openPause({ id: previous ?? "notes" });
  if (previous) await game.frames(1);
  if (previous === "map") game.menu.selectPage({ id: "notes" });
  const body = game.ui.find({ kind: "Pressable", label: "Read" });
  game.ui.activate(body);
  if (close) game.setGamePaused(false);
  await game.frames(1);
  assert.deepEqual(game.logs, []);
  if (close) game.setGamePaused(true);
  await game.frames(1);
  if (close) {
    assert.deepEqual(game.logs, [], "the press from the earlier visit expired");
    game.ui.activate(body);
    await game.frames(1);
  }
  assert.deepEqual(game.logs.map(l => l.text), ["body"]);
};
export default {
  "after entry": delayed("notes", true),
  "before first entry": delayed(null, true),
  "before next entry": delayed("map", true),
  "normal handoff": delayed("map", false),
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    for name in ["after entry", "before first entry", "before next entry", "normal handoff"] {
        ui::DELAY_NEXT_PRESS.set(true);
        let r = run_dir(&s, Some(name));
        assert_eq!(status_of(&r, name).status, Status::Passed, "{r:#?}");
    }
}

#[test]
fn a_fake_footer_click_cancels_a_held_row_before_the_next_confirm() {
    let s = a_mod(
        "pause-footer-grab",
        r#"import { Box, createPausePage, Pressable, h } from "longshot/ui";
import log from "longshot/log";
const page = createPausePage({ id: "notes", label: "Notes" });
const row = label => h(Pressable, { label, autoFocus: label === "First", style: { size: { width: 200, height: 40 } } });
page.mount(h(Box, {
  onGrab: i => log.info("grab " + i),
  onReorder: () => log.info("move"),
}, row("First"), row("Second")));
page.addFooterButton({ label: "Read", button: "a" }).pressed.on(() => log.info("read"));"#,
        r#"export default {
  "footer releases row": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    game.ui.key(0x20, { ctrl: true });
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["grab 0"]);
    game.ui.nav("down");
    game.menu.pressFooter(0).pressFooterButton("a");
    await game.frames(2);
    assert.deepEqual(game.logs.map(l => l.text).sort(), ["grab -1", "grab 0", "read", "read"]);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "footer releases row").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_y_reorders_only_when_the_footer_does_not_claim_it() {
    let s = a_mod(
        "pause-footer-y",
        "",
        r#"import { Box, createPausePage, Pressable, h } from "longshot/ui";
export default {
  "Y priority": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const page = createPausePage({ id: "notes", label: "Notes" });
    const events = [];
    const row = label => h(Pressable, { label, autoFocus: label === "First", style: { size: { width: 200, height: 40 } } });
    page.mount(h(Box, {
      onGrab: i => events.push(i),
      onReorder: () => events.push("move"),
    }, row("First"), row("Second")));
    const action = page.addFooterButton({ label: "Read", button: "y" });
    action.pressed.on(() => events.push("read"));
    game.menu.openPause(game.menu.pausePages[4]);
    await game.frames(2);
    game.menu.pressFooterButton("y");
    await game.frames(2);
    assert.deepEqual(events, ["read"], "a bound Y belongs to the footer");
    action.setEnabled(false);
    game.menu.pressFooterButton("y");
    await game.frames(2);
    assert.deepEqual(events, ["read", 0], "a disabled shortcut leaves Y available for pickup");
    action.release();
    game.menu.pressFooterButton("y");
    await game.frames(2);
    assert.deepEqual(events, ["read", 0, -1], "unbound Y drops the row in place");
    game.menu.closePause();
    page.release();
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "Y priority").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_dropdown_takes_confirm_before_a_footer_shortcut() {
    let s = a_mod(
        "pause-dropdown",
        r#"import { createPausePage, ChoiceBase, h } from "longshot/ui";
import log from "longshot/log";
const page = createPausePage({ id: "notes", label: "Notes" });
const style = { size: { width: 300, height: 60 } };
page.mount(h(ChoiceBase, { style, options: ["One", "Two"], value: 0, onChange: () => log.info("choice") }));
page.addFooterButton({ label: "Unavailable" }).setEnabled(false);
page.addFooterButton({ label: "Read", button: "a" }).pressed.on(() => log.info("footer"));"#,
        r#"export default {
  "dropdown confirm": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    game.ui.click(game.ui.find({ kind: "Choice" }));
    assert.ok(game.ui.dropdown());
    game.ui.nav("down");
    game.menu.pressFooterButton("a");
    await game.frames(2);
    assert.deepEqual(game.logs.map(l => l.text), ["choice"]);
    assert.equal(game.ui.dropdown(), null);
    game.menu.pressFooterButton("a");
    game.menu.pressFooterButton("a");
    game.ui.click(game.ui.find({ kind: "Choice" }));
    assert.ok(game.ui.dropdown());
    game.menu.pressFooter(0).pressFooter(99);
    assert.ok(game.ui.dropdown(), "disabled and missing targets do nothing");
    game.menu.pressFooter(1);
    assert.equal(game.ui.dropdown(), null, "clicking an action closes the dropdown immediately");
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["choice", "footer", "footer", "footer"]);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "dropdown confirm").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_fresh_game_starts_without_the_previous_pause_screen() {
    let s = a_mod(
        "pause-fresh",
        "",
        r#"export default {
  "fresh pause": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    game.menu.openPause("system");
    assert.equal(game.menu.activePage, "system");
    game.fresh().enterMap("test-field");
    await game.frames(1);
    game.setGamePaused(true);
    assert.equal(game.menu.activePage, null);
    assert.throws(() => game.menu.selectPage("items"), /open the pause menu/);
    game.menu.openPause("collection");
    assert.equal(game.menu.activePage, "collection");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "fresh pause").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_body_layout_and_clicks_follow_the_selected_owner() {
    let s = Scratch::new("pause-host");
    for owner in ["one", "two"] {
        let manifest = MANIFEST.replace("ui.hud", "ui.pausemenu").replace("local/t", &format!("local/{owner}"));
        s.write(&format!("{owner}/mod.toml"), crate::testing::toml_of(&manifest));
        s.write(
            &format!("{owner}/src/main.js"),
            format!(
                r#"import {{ createPausePage, Pressable, h }} from "longshot/ui";
import log from "longshot/log";
const page = createPausePage({{ id: "notes", label: "{owner}" }});
const style = {{ size: {{ width: 180, height: 44 }} }};
page.mount(h(Pressable, {{ label: "{owner}", style, onPress: () => log.info("{owner}") }}));"#
            ),
        );
    }
    s.write(
        "one/test/t.test.js",
        r#"export default {
  "selected body": async (game, assert) => {
    const other = game.addMod("../two");
    game.enterMap("test-field");
    await game.frames(2);
    const control = label => game.ui.find({ kind: "Pressable", label });
    const first = control("one"), second = control("two");
    const hidden = node => {
      assert.throws(() => game.ui.layout(node), /not laid out/);
      assert.throws(() => game.ui.click(node), /not drawn/);
      assert.throws(() => game.ui.activate(node), /inactive pause page/);
    };
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    assert.ok(game.ui.layout(first).width > 0, "the first owner's button has space");
    hidden(second);
    game.ui.click(first);
    await game.frames(1);
    game.ui.click(first); // A press still in flight when the visit ends.
    game.menu.selectPage({ owner: "local/two", id: "notes" });
    await game.frames(1);
    hidden(first);
    assert.ok(game.ui.layout(second).width > 0, "the second owner's button has space");
    game.ui.click(second);
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["one"]);
    assert.deepEqual(other.logs.map(l => l.text), ["two"]);
    game.menu.closePause();
    await game.frames(1);
    hidden(second);
    game.menu.openPause({ id: "notes" });
    game.ui.activate(first);
    game.menu.selectPage({ owner: "local/two", id: "notes" });
    game.ui.activate(second);
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["one"], "the first visit ended before delivery");
    assert.deepEqual(other.logs.map(l => l.text), ["two", "two"]);
  },
};"#,
    );
    passes(&s, "one");
}

#[test]
fn pause_permission_changes_also_apply_to_the_test_runners_controls() {
    let s = a_mod(
        "pause-runner",
        "",
        r#"import { pauseMenu } from "longshot/game";
import permissions from "longshot/permissions";
export default {
  "runner controls": async (game, assert) => {
    game.grant("ui.pausemenu").enterMap("test-field");
    await game.frames(2);
    const page = pauseMenu.addPage({ id: "runner", label: "Runner" });
    const action = pauseMenu.addFooterButton(page, { label: "Read", button: "x" });
    const button = pauseMenu.addButton({ label: "Runner action" });
    const events = [];
    action.pressed.on(() => events.push("press"));
    page.onExit.on(() => events.push("exit"));
    const menu = game.menu;
    const tab = menu.pausePages[4];
    menu.openPause(tab);
    await game.frames(1);
    menu.pressFooterButton("x");
    game.revoke("ui.pausemenu");
    await game.frames(1);
    assert.equal(permissions.has("ui.pausemenu"), false);
    assert.deepEqual(events, []);
    assert.deepEqual(menu.pausePages, ["collection", "equipment", "items", "system"]);
    assert.deepEqual(menu.pauseButtons, []);
    assert.equal(menu.activePage, "items");

    game.grant("ui.pausemenu");
    await game.frames(1);
    assert.deepEqual(menu.pausePages[4], tab);
    assert.deepEqual(menu.pauseButtons, ["Runner action"]);
    menu.selectPage(tab);
    await game.frames(1);
    menu.pressFooter(0);
    game.revoke("ui.pausemenu").grant("ui.pausemenu");
    await game.frames(1);
    assert.deepEqual(events, []);
    assert.equal(menu.activePage, "items");
    assert.deepEqual(menu.pauseButtons, ["Runner action"]);
    menu.selectPage(tab).pressFooterButton("x");
    await game.frames(1);
    assert.deepEqual(events, ["press"]);
    menu.pressFooter(0);
    await game.turnOff();
    assert.equal(permissions.has("ui.pausemenu"), false);
    assert.deepEqual(events, ["press"], "the runner lost access before its press could arrive");
    assert.deepEqual(menu.pausePages, ["collection", "equipment", "items", "system"]);
    assert.deepEqual(menu.pauseButtons, []);
    await game.turnOn();
    assert.equal(permissions.has("ui.pausemenu"), true);
    assert.deepEqual(menu.pausePages[4], tab);
    assert.deepEqual(menu.pauseButtons, ["Runner action"]);
    menu.selectPage(tab).pressFooterButton("x");
    await game.frames(1);
    assert.deepEqual(events, ["press", "press"]);
    menu.closePause();
    button.release();
    page.release();
  },
};"#,
    );
    let manifest = MANIFEST.replace("ui.hud", r#"ui.hud"], "optionalPermissions": ["ui.pausemenu"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "runner controls").status, Status::Passed, "{r:#?}");
}

#[test]
fn pause_permission_allows_updating_only_an_existing_body_while_suspended() {
    let s = a_mod(
        "pause-suspended",
        r#"import permissions from "longshot/permissions";
import { createPausePage, Text, h } from "longshot/ui";
import log from "longshot/log";
const notes = createPausePage({ id: "notes", label: "Notes" });
const empty = createPausePage({ id: "empty", label: "Empty" });
const body = notes.mount(h(Text, {}, "First"));
permissions.changed.on(({ granted }) => {
  if (granted) return;
  body.update(h(Text, {}, "Latest"));
  try { empty.mount(h(Text, {}, "Denied")); } catch (e) { log.info(e.name); }
});
notes.onEnter.on(() => log.info("mounted " + body.isMounted));"#,
        r#"export default {
  "retained body": async (game, assert) => {
    game.grant("ui.pausemenu").enterMap("test-field");
    await game.frames(2);
    game.revoke("ui.pausemenu");
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["PermissionError"]);
    assert.deepEqual(game.menu.pausePages, ["collection", "equipment", "items", "system"]);
    game.grant("ui.pausemenu");
    await game.frames(1);
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    assert.deepEqual(game.logs.map(l => l.text), ["PermissionError", "mounted true"]);
    assert.equal(game.ui.findAll({ kind: "Text", text: "Latest" }).length, 1);
    game.menu.closePause();
  },
};"#,
    );
    let manifest =
        MANIFEST.replace(r#""permissions": ["state.read", "ui.hud"]"#, r#""optionalPermissions": ["ui.pausemenu"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "retained body").status, Status::Passed, "{r:#?}");
}

#[test]
fn jsx_pause_actions_recover_after_a_shortcut_conflict() {
    let s = a_mod(
        "pause-retry",
        r#"import { createPausePage, PauseMenu, h } from "longshot/ui";
import log from "longshot/log";
const page = createPausePage({ id: "retry", label: "Retry" });
const manual = page.addFooterButton({ label: "Manual", button: "y" });
const one = { label: "One", button: "x", onPress: () => log.info("one") };
const two = { label: "Two", button: "y", onPress: () => log.info("two") };
const body = page.mount(h(PauseMenu, {}));
page.onEnter.on(() => body.update(h(PauseMenu, { actions: [one, two] })));
manual.pressed.on(() => body.update(h(PauseMenu, { actions: [one] })));"#,
        r#"export default {
  "retry": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const menu = game.menu;
    menu.openPause({ id: "retry" });
    await assert.rejects(game.frames(3), /already has a footer button/);
    assert.deepEqual(menu.pauseFooter.map(a => a.label), ["Manual"]);
    menu.pressFooterButton("y");
    await game.frames(2);
    assert.deepEqual(menu.pauseFooter.map(a => a.label), ["Manual", "One"]);
    menu.pressFooterButton("x");
    await game.frames(2);
    assert.deepEqual(game.logs.map(l => l.text), ["one"]);
  },
};"#,
    );
    let manifest = MANIFEST.replace("ui.hud", "ui.pausemenu");
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "retry").status, Status::Passed, "{r:#?}");
}

#[test]
fn jsx_pause_actions_follow_the_latest_render_after_permission_returns() {
    let s = a_mod(
        "pause-regrant",
        r#"import { createPausePage, PauseMenu, h } from "longshot/ui";
import permissions from "longshot/permissions";
import log from "longshot/log";
const page = createPausePage({ id: "notes", label: "Notes" });
const one = { key: 1, label: "One", button: "x", onPress: () => log.info("one") };
const two = { key: 2, label: "Two", button: "y", onPress: () => log.info("two") };
const body = page.mount(h(PauseMenu, { actions: [one, two] }));
permissions.changed.on(({ granted }) => {
  if (!granted) body.update(h(PauseMenu, { actions: [two, one] }));
});"#,
        r#"export default {
  "regrant": async (game, assert) => {
    game.grant("ui.pausemenu").enterMap("test-field");
    await game.frames(2);
    game.revoke("ui.pausemenu");
    await game.frames(2);
    game.grant("ui.pausemenu");
    await game.frames(2);
    const menu = game.menu;
    menu.openPause({ id: "notes" });
    await game.frames(1);
    assert.deepEqual(menu.pauseFooter.map(a => a.label), ["Two", "One"]);
    menu.pressFooter(0).pressFooterButton("x");
    await game.frames(2);
    assert.deepEqual(game.logs.map(l => l.text), ["two", "one"]);
  },
};"#,
    );
    let manifest =
        MANIFEST.replace(r#""permissions": ["state.read", "ui.hud"]"#, r#""optionalPermissions": ["ui.pausemenu"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "regrant").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_ui_pause_page_owns_its_mount_and_delegates_to_the_native_page() {
    let s = a_mod(
        "pause-page-ui",
        r#"import { createPausePage, Text, h } from "longshot/ui";
import log from "longshot/log";
const options = { id: "journal", label: "Journal" };
const page = createPausePage(options, { before: "items" });
options.id = "changed";
const body = page.mount(h(Text, {}, "First entry"));
const action = page.addFooterButton({ label: "Read" });
action.setLabel("Details");
action.setEnabled(true);
action.setVisible(true);
action.pressed.on(() => log.info("pressed"));
page.setLabel("Log");
page.setVisible(true);
page.onEnter.on(() => log.info("enter " + page.isActive()));
page.onExit.on(() => {
  log.info("exit " + page.isActive());
  page.release();
  log.info("mounted " + body.isMounted);
  const replacement = createPausePage({ id: "journal", label: "New" });
  replacement.mount(h(Text, {}, "New entry"));
  page.release();
});"#,
        r#"import { createPausePage, Text, h, mount } from "longshot/ui";
export default {
  "body and actions": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    game.menu.openPause({ id: "journal" });
    await game.frames(1);
    assert.equal(game.menu.activePage.label, "Log");
    assert.equal(game.menu.pauseFooter[0].label, "Details");
    game.menu.pressFooter(0);
    await game.frames(1);
    game.menu.selectPage("items");
    await game.frames(2);
    assert.deepEqual(game.logs.map(l => l.text), ["enter true", "pressed", "exit false", "mounted false"]);
    game.menu.selectPage({ id: "journal" });
    await game.frames(1);
    assert.equal(game.menu.activePage.label, "New");
    assert.deepEqual(game.menu.pauseFooter, []);
    game.menu.closePause();
  },
  "release before first flush": async (game, assert) => {
    await game.start();
    const options = { id: "notes", label: "Notes" };
    const page = createPausePage(options);
    const text = h(Text, {}, "Hello");
    assert.throws(() => page.mount(null), /element/);
    const body = page.mount(text);
    assert.throws(() => page.mount(text), { name: "LimitError" });
    assert.throws(() => mount(text, { surface: "pause", id: options.id }), { name: "LimitError" });
    body.unmount();
    const next = page.mount(text);
    const enter = page.onEnter;
    page[Symbol.dispose]();
    assert.equal(next.isMounted, false);
    const fresh = createPausePage(options);
    const freshBody = fresh.mount(text);
    page.release();
    assert.equal(freshBody.isMounted, true);
    assert.throws(() => page.mount(text), { name: "StaleHandleError" });
    assert.throws(() => enter.on(() => {}), { name: "StaleHandleError" });
    assert.throws(() => page.addFooterButton({ label: "Old" }), { name: "StaleHandleError" });
    fresh.release();
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "body and actions").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "release before first flush").status, Status::Passed, "{r:#?}");
}

#[test]
fn releasing_a_pause_page_frees_its_footer_subscriptions() {
    let s = a_mod(
        "pause-release",
        "export {};",
        &r#"import { createPausePage } from "longshot/ui";
export default {
  "release child listeners": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const make = () => createPausePage({ id: "notes", label: "Notes" });
    const keep = createPausePage({ id: "other", label: "Other" });
    let presses = 0;
    keep.addFooterButton({ label: "Still here" }).pressed.on(() => ++presses);
    // Cross the script host's subscription limit cumulatively, keeping only one batch live.
    for (let n = 0; n < SUBSCRIPTION_LIMIT; n += 64) {
      const page = make();
      for (const label of ["First", "Second"]) {
        const action = page.addFooterButton({ label });
        for (let i = 0; i < 32; ++i) action.pressed.on(() => { throw new Error("stale action"); });
      }
      page.release();
      await game.frames(1);
    }
    game.menu.openPause(game.menu.pausePages[4]);
    await game.frames(1);
    game.menu.pressFooter(0);
    await game.frames(1);
    assert.equal(presses, 1);
    game.menu.closePause();
    keep.release();
  },
};"#
        .replace("SUBSCRIPTION_LIMIT", &script::limits::SUBSCRIPTIONS.to_string()),
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "release child listeners").status, Status::Passed, "{r:#?}");
}

#[test]
fn flags_settings_and_the_ui_as_the_mod_wrote_it() {
    let s = a_mod(
        "ui",
        r#"import { update } from "longshot/game";
import player from "longshot/player";
import { Text, mount, styles, useGame, useSetting } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
const s = styles({ ok: { color: "$ink" }, low: { color: "$danger" } });
function Hearts() {
  const life = useGame(() => player.state()?.life ?? null);
  const [warnAt] = useSetting("warn_at");
  if (life === null) return null;
  return jsx(Text, { style: life <= warnAt * 4 ? s.low : s.ok, children: `${life / 4} hearts` });
}
mount(jsx(Hearts, {}), { surface: "hud", region: "top-left" });"#,
        r#"export default {
  "the HUD": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ life: 8, maxLife: 12 });
    await game.frames(1);
    assert.equal(game.ui.text(), "2 hearts");
    assert.deepEqual(game.ui.look("2 hearts").color, game.ui.color("$ink"));
    game.setSetting("warn_at", 2);
    await game.frames(2);
    assert.deepEqual(game.ui.look("2 hearts").color, game.ui.color("$danger"));
  },
  "flags": async (game, assert) => {
    game.setFlag("Test.Bool", true).setFlag("Test.Int", 7).setFlag("Test.Text", "hello");
    assert.equal(game.flag("Test.Int"), 7);
    assert.equal(game.flag("Test.Text"), "hello");
    assert.equal(game.flag("Test.None"), undefined);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the HUD").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "flags").status, Status::Passed, "{r:#?}");
}

/// `game.ui.reachable()` goes into a `focusEnter` row to count its controls: a button there that takes no focus (in an
/// inert Box) is missed though its neighbours are reached, a Slider's value and a List's item are not changed, and the row
/// is left again.
#[test]
fn reachable_counts_the_controls_of_an_enter_row_the_focus_gets_to() {
    let s = a_mod(
        "enter-row",
        r#"import { Box, List, Pressable, Text, Window, mount } from "longshot/ui";
import { Choice, Field, Slider } from "longshot/ui/kit";
import { jsx, jsxs } from "longshot/ui/jsx-runtime";
import log from "longshot/log";
const button = (name) => jsx(Pressable, { focusKey: name, onPress: () => log.info(name), children: jsx(Text, { children: name }) });
const changed = () => log.info("changed");
mount(jsxs(Window, { title: "W", children: [
  button("over"),
  jsx(Field, { label: "Row", enter: true, children: [
    jsx(Choice, { focusKey: "choice", options: ["a", "b"], value: 0, onChange: changed }),
    jsx(Slider, { focusKey: "slider", min: 0, max: 10, step: 1, value: 5, onChange: changed }),
    jsx(List, { focusKey: "list", count: 3, itemSize: 20, selected: 0, onChange: changed, style: { size: { width: 80, height: 60 } },
      render: (i) => jsx(Text, { children: `item ${i}` }) }),
    jsx(Box, { inert: true, children: button("inert") }),
    button("last"),
  ] }),
  button("under"),
] }), { open: true });"#,
        r#"export default {
  "the row": async (game, assert) => {
    await game.frames(3);
    game.ui.click(game.ui.find({ focusKey: "over" }).id);   // (the window given the focus)
    await game.frames(2);
    const before = game.logs.length;
    const { reached, missed } = game.ui.reachable({ focusKeyOnly: true });
    const keys = (nodes) => nodes.map((n) => n.props.focusKey).sort();
    assert.deepEqual([keys(reached), keys(missed)], [["choice", "last", "list", "over", "slider", "under"], ["inert"]]);
    assert.equal(game.ui.focused().entered, null, "the row left");
    await game.frames(2);
    assert.equal(game.logs.length, before, "nothing pressed or changed");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("\"ui.hud\"", "\"ui.window\"")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the row").status, Status::Passed, "{r:#?}");
}

/// The kit's `Link` in a row starts its label where the rows beside it start theirs, in a theme whose spacing is its own
/// too, and adds no fill to the focused row's.
#[test]
fn a_links_label_lines_up_with_the_rows_beside_it_in_any_theme() {
    let s = a_mod(
        "link-inset",
        r#"import { Window, mount } from "longshot/ui";
import { Choice, Field, Link } from "longshot/ui/kit";
import { jsx, jsxs } from "longshot/ui/jsx-runtime";
mount(jsxs(Window, { title: "W", children: [
  jsx(Link, { label: "A link", focusKey: "link", onPress: () => {} }),
  jsx(Field, { label: "A choice", children: jsx(Choice, { options: ["a", "b"], value: 0, onChange: () => {} }) }),
] }), { open: true });"#,
        r#"export default {
  "the labels": async (game, assert) => {
    for (const theme of [0, 1, 2, 3]) {
      game.ui.theme(theme);
      await game.frames(40);   // (a theme's colours ease in)
      const row = game.ui.find({ focusKey: "link" }), link = row.id;
      const label = game.ui.findAll({ kind: "Text" }, { within: row })[0];
      assert.equal(game.ui.layout(label.id).x, game.ui.layout("A choice").x, `theme ${theme}: the labels' start`);
      game.ui.click(link);   // (the window given the focus, then the keys' look)
      game.ui.nav("up");
      await game.frames(1);
      assert.equal(game.ui.focused().control, link, "the link focused");
      await game.frames(40);
      assert.equal(game.ui.look(link).background[3], 0, `theme ${theme}: the row's fill alone`);
    }
  },
};"#,
    );
    let manifest = MANIFEST
        .replace("\"ui.hud\"", "\"ui.window\"")
        .replace("\"settings\":", "\"themes\": [\"themes/tight.theme.toml\"], \"settings\":");
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    s.write("themes/tight.theme.toml", "name = \"Tight\"\n[sizes]\nspace = [0, 3, 6, 9, 12, 18, 24, 36, 48]\n");
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the labels").status, Status::Passed, "{r:#?}");
}

/// #4048: the kit's `Field` draws its `behind` across the row inside its edge, first (under its label and control), and
/// takes no room of the row's: its label and control are where a plain Field's are.
#[test]
fn a_fields_behind_fills_its_row_and_keeps_the_kits_layout() {
    let s = a_mod(
        "field-behind",
        r#"import { Text, Window, mount } from "longshot/ui";
import { Choice, Field } from "longshot/ui/kit";
import { jsx, jsxs } from "longshot/ui/jsx-runtime";
const choice = () => jsx(Choice, { options: ["a", "b"], value: 0, onChange: () => {} });
const fill = jsx(Text, { style: { size: { width: "100%", height: "100%" } }, children: "BEHIND" });
mount(jsxs(Window, { title: "W", children: [
  jsx(Field, { label: "Tinted row", behind: fill, children: choice() }),
  jsx(Field, { label: "Plain row", children: choice() }),
] }), { open: true });"#,
        r#"export default {
  "behind": async (game, assert) => {
    await game.frames(3);
    const label = game.ui.find("Tinted row"), plain = game.ui.find("Plain row");
    assert.equal(game.ui.layout(label.id).x, game.ui.layout(plain.id).x, "its label where a plain row's starts");
    const [a, b] = game.ui.findAll({ kind: "Choice" }).map((n) => game.ui.layout(n.id));
    assert.deepEqual([a.x, a.width], [b.x, b.width], "its control where a plain row's is");
    const row = game.ui.layout(label.parent), fill = game.ui.layout(game.ui.find("BEHIND").id);
    assert.ok(fill.x >= row.x && fill.x <= row.x + 2.5 && fill.x + fill.width <= row.x + row.width + 0.5
      && fill.width >= row.width - 4.5 && fill.height >= row.height - 4.5,
      `across the row inside its edge: ${JSON.stringify([fill, row])}`);
    const kids = game.ui.nodes().filter((n) => n.parent === label.parent);
    assert.equal(kids[0].kind, "Box", "drawn first, under the label and the control");
    assert.equal(game.ui.text(kids[0]), "BEHIND");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("\"ui.hud\"", "\"ui.window\"")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "behind").status, Status::Passed, "{r:#?}");
}

/// `notify()` from a script: drawn in the engine's tree, replaced by its key, gone after its time.
#[test]
fn a_scripts_notice_is_drawn_replaced_and_gone() {
    let s = a_mod(
        "notify",
        r#"import { notify } from "longshot/ui";
import { update } from "longshot/game";
let n = 0;
update.on(() => {
  n += 1;
  if (n === 1) notify("first\nline", { key: "k", seconds: 1 });
  if (n === 10) notify("second", { key: "k", seconds: 1 });
});"#,
        r#"export default {
  "a notice": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ life: 8, maxLife: 12 });
    await game.frames(3);
    assert.match(game.ui.text(), /first line/);
    await game.frames(12);
    assert.match(game.ui.text(), /second/);
    assert.ok(!game.ui.text().includes("first"), "replaced");
    await game.frames(120);
    assert.ok(!game.ui.text().includes("second"), "gone");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "a notice").status, Status::Passed, "{r:#?}");
}

/// A kept element is not looked at again (its Canvas not drawn again); a new one is. A canvas's flat path and its fill's
/// fillTo, and a text's shadow, reach the draw list; a `d` kept past its onDraw adds nothing to another canvas's.
#[test]
fn a_kept_element_is_not_drawn_again_and_the_draw_lists_keep_their_parts() {
    let s = a_mod(
        "canvas-kept",
        r##"import { Box, Canvas, mount } from "longshot/ui";
import { every } from "longshot/time";
import { jsx } from "longshot/ui/jsx-runtime";
globalThis.draws = 0;
let kept = null;
const still = jsx(Canvas, { style: { size: { width: 40, height: 20 } }, onDraw: (d) => {
  globalThis.draws++;
  kept = d;
  d.path({ points: [0, 0, 10, 0, 10, 10], closed: true, fill: "#ff0000", fillTo: "#ff000000" });
  d.text("drawn " + globalThis.draws, { x: 1, y: 2, shadow: "#000000" });
} });
let n = 0;
const root = mount(jsx(Box, { children: [still] }), { surface: "hud", region: "top-left" });
every(0.001, () => {
  n++;
  const moving = jsx(Canvas, { style: { size: { width: 40, height: 20 } }, onDraw: (d) => {
    if (kept) kept.rect({ x: 0, y: 0, w: 1, h: 1 });   // (the other canvas's d: adds nothing here)
    d.line({ x1: 0, y1: 0, x2: n % 40, y2: 1 });
  } });
  root.update(jsx(Box, { children: [still, moving] }));
});"##,
        r##"export default {
  "kept": async (game, assert) => {
    await game.frames(10);
    const [a, b] = game.ui.findAll({ kind: "Canvas" });
    const first = game.ui.canvas(a), second = game.ui.canvas(b);
    assert.equal(first.length, 2);
    assert.deepEqual(first[0].points, [[0, 0], [10, 0], [10, 10]]);
    assert.deepEqual(first[0].fillTo, game.ui.color("#ff000000"));
    assert.deepEqual(first[1].shadow, game.ui.color("#000000"));
    assert.equal(first[1].text, "drawn 1", "the kept Canvas drawn once");
    assert.deepEqual(second.map((c) => c.op), ["line"], "the kept d drew nothing here");
  },
};"##,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "kept").status, Status::Passed, "{r:#?}");
}

/// `useHost`: a render whose deps changed never returns the old deps' value (undefined until the next frame's read); an event fired between a
/// render that changed the events and their subscription is not lost; a read that fires its own event does not loop.
#[test]
fn use_host_never_gives_the_old_deps_value_and_loses_no_event_while_it_resubscribes() {
    let s = a_mod(
        "use-host",
        r#"import { Text, mount, useHost, useSetting } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
function event() {
  const fs = new Set();
  return { on(f) { fs.add(f); return { off() { fs.delete(f); } }; }, fire() { for (const f of [...fs]) f(); } };
}
const a = event(), b = event(), loud = event();
let data = 0, fired = false, wrong = 0;
function Show() {
  const [at] = useSetting("warn_at");
  const v = useHost(() => "v" + at, a, [at]);
  if (v !== undefined && v !== "v" + at) wrong++;   // (undefined while the new deps' read is pending)
  // (warn_at 3: the events change, and one fires in that render, before the effect subscribes)
  const d = useHost(() => data, at === 3 ? b : a);
  if (at === 3 && !fired) { fired = true; data = 5; b.fire(); }
  // (a read that fires its own event each time)
  useHost(() => { loud.fire(); return 0; }, loud);
  return jsx(Text, { children: `${at} ${wrong} ${d}` });
}
mount(jsx(Show, {}), { surface: "hud", region: "top-left" });"#,
        r#"export default {
  "useHost": async (game, assert) => {
    await game.frames(2);
    const shown = game.ui.text();
    game.setSetting("warn_at", 2);
    await game.frames(2);
    assert.equal(game.ui.text(), "2 0 0", "the new deps' value, never the old one's (was " + shown + ", now " + game.ui.text() + ")");
    game.setSetting("warn_at", 3);
    await game.frames(3);
    assert.equal(game.ui.text(), "3 0 5", "the event fired before the subscription is read");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "useHost").status, Status::Passed, "{r:#?}");
}

/// The kit's Section (`longshot/ui/kit`) cuts its rows to their height as the mod last heard it (#3229): it follows
/// a row taken away and put back; its rows shorter, then as tall again, at two presents before the mod's next frame
/// (a row's `hover` style; the mod hears both sizes in one batch of events), it is as tall as its rows again, its last
/// row shown whole; and one made shut opens to its rows' height. (In the menu, rows mounted and unmounted above
/// Sharpness, the last row of its section, as the Upscaler changed.)
#[test]
fn a_section_whose_rows_shrink_and_grow_back_between_two_frames_of_the_mod_shows_its_last_row_whole() {
    let s = a_mod(
        "section-two-sizes",
        r#"import { Pressable, Text, mount, styles, useState } from "longshot/ui";
import { Column, Section } from "longshot/ui/kit";
import { jsx } from "longshot/ui/jsx-runtime";
const st = styles({ row: { size: { height: 40 }, hover: { size: { height: 30 } } } });
const row = (label, onPress) =>
  jsx(Pressable, { style: st.row, label, onPress, children: jsx(Text, { children: label }) }, label);
// (First pressed takes Middle away, pressed again puts it back: rows unmounted and mounted, as the Upscaler's are)
function Rows() {
  const [gone, setGone] = useState(false);
  const rows = [row("First", () => setGone(!gone)), gone ? null : row("Middle"), row("Last")];
  return jsx(Section, { title: "Rows", children: rows });
}
mount(jsx(Column, { children: [
  jsx(Rows, {}, "rows"),
  jsx(Section, { title: "Later", id: "later", shut: true, children: [row("Hidden")] }, "later"),
] }), { surface: "settings" });"#,
        r#"export default {
  "its last row whole": async (game, assert) => {
    game.ui.host("local/t");
    await game.frames(10);
    // (the section: its title, then the box that cuts its rows to their height, the rows' box in it)
    const node = (id) => game.ui.nodes().find((n) => n.id === id);
    // (a section's title, then the box that cuts its rows to their height, the rows' box in it)
    const cutOf = (label) => {
      const title = game.ui.find({ kind: "Pressable", label });
      const kids = node(title.parent).children;
      return kids.slice(kids.findIndex((k) => k.id === title.id) + 1).find((k) => k.kind === "Box");
    };
    const height = (id) => game.ui.layout(node(id)).height;
    const cut = cutOf("Rows"), rows = cut.children[0].id, tall = height(rows);
    const first = game.ui.find({ kind: "Pressable", label: "First" });
    assert.equal(height(cut.id), tall, "opened: as tall as its rows");
    // (a row taken away, then put back: followed)
    game.ui.press(first);
    await game.frames(30);
    const short = height(rows);
    assert.ok(short < tall, `a row fewer: ${short} of ${tall}`);
    assert.equal(height(cut.id), short, `as short as its rows: ${height(cut.id)} of ${short}`);
    game.ui.press(first);
    await game.frames(30);
    assert.equal(height(cut.id), tall, `as tall as its rows after: ${height(cut.id)} of ${tall}`);
    game.ui.hover(null);
    await game.frames(5);
    // (two presents, no frame of the mod's between: the first row hovered, then not)
    game.ui.hover(first);
    const between = height(rows);
    game.ui.hover(null);
    assert.ok(between < tall && height(rows) === tall, `the rows shorter, then as tall again: ${tall} ${between} ${height(rows)}`);
    await game.frames(30);
    assert.equal(height(cut.id), tall, `as tall as its rows again: ${height(cut.id)} of ${tall}`);
    const last = game.ui.layout(game.ui.find({ kind: "Pressable", label: "Last" })), box = game.ui.layout(node(cut.id));
    assert.ok(last.y + last.height <= box.y + box.height + 0.5, `the last row inside: ${JSON.stringify([last, box])}`);
    // (made shut: no rows; opened: as tall as its rows)
    game.ui.press(game.ui.find({ kind: "Pressable", label: "Later" }));
    await game.frames(30);
    const later = cutOf("Later");
    assert.ok(later.children.length === 1 && height(later.children[0].id) > 0, "opened: its rows there");
    assert.equal(height(later.id), height(later.children[0].id), "opened: as tall as its rows");
  },
};"#,
    );
    // (a settings page needs ui.settings)
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""ui.hud"]"#, r#""ui.hud", "ui.settings"]"#)));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "its last row whole").status, Status::Passed, "{r:#?}");
}

#[test]
fn the_debug_key_opens_and_closes_the_debug_page() {
    let s = a_mod(
        "debug-key",
        r#"import { Text, Window, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
mount(jsx(Window, { title: "Dbg", children: jsx(Text, { children: "inside" }) }), { surface: "debug" });"#,
        r#"export default {
  "its key toggles the page": async (game, assert) => {
    await game.frames(1);
    assert.throws(() => game.ui.pressDebugKey(), /unset until the player sets one/);
    assert.throws(() => game.ui.setDebugKey(""), /a key's name/);
    game.ui.setDebugKey("F9");
    assert.equal(game.ui.debugPage().open, false);
    game.ui.pressDebugKey();
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, true);
    game.ui.pressDebugKey();
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, false);
  },
};"#,
    );
    // (a Window needs ui.settings: the debug page's mod asks for it)
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""ui.hud"]"#, r#""ui.hud", "ui.settings"]"#)));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "its key toggles the page").status, Status::Passed, "{r:#?}");
}

/// `game.ui.maps()` lists under each map root its own anchors only, a mod's two roots each with theirs; and no map is
/// read while no root asks for it (the minimap up, no root for it: no view).
#[test]
fn each_map_root_lists_its_own_anchors() {
    let s = a_mod(
        "map-roots",
        r#"import { Box, MapAnchor, Text, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
const one = (x) => jsx(Box, { children: jsx(MapAnchor, { at: { page: "Field", xz: [x, 0] }, children: jsx(Text, { children: "a" }) }) });
globalThis.a = mount(one(10), { surface: "map", map: "pause" });
globalThis.b = mount(one(20), { surface: "map", map: "pause" });"#,
        r#"export default {
  "own anchors": async (game, assert) => {
    game.map.minimap("Field");
    await game.frames(2);
    assert.equal(game.ui.maps().minimap, null, "the minimap up, no root for it: not read");
    game.map.open("Field");
    await game.frames(2);
    const m = game.ui.maps();
    assert.equal(m.roots.length, 2);
    const xs = m.roots.map((r) => r.anchors.map((a) => Math.round(a.x)));
    assert.deepEqual(xs.map((x) => x.length), [1, 1], `one each: ${JSON.stringify(m.roots)}`);
    assert.deepEqual(xs.flat().sort(), [650, 660]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "own anchors").status, Status::Passed, "{r:#?}");
}

/// #4048: a map root that is itself a `MapAnchor` or a `MapSide` is drawn as one inside a Box is: the anchor centred
/// on its spot, the side docked inside the map's area, each as large as what it holds; `game.ui.maps()` gives the box
/// each is drawn in.
#[test]
fn a_map_root_that_is_an_anchor_or_a_side_is_drawn_where_its_map_puts_it() {
    let s = a_mod(
        "map-root-anchor",
        r#"import { MapAnchor, MapSide, Text, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
mount(jsx(MapAnchor, { at: { page: "Field", xz: [10, 0] }, children: jsx(Text, { children: "a" }) }), { surface: "map" });
mount(jsx(MapSide, { children: jsx(Text, { children: "side" }) }), { surface: "map" });"#,
        r#"export default {
  "drawn where the map puts it": async (game, assert) => {
    game.map.open("Field");
    await game.frames(2);
    const m = game.ui.maps();
    const [a] = m.roots.flatMap((r) => r.anchors);
    const [side] = m.roots.flatMap((r) => r.sides);
    assert.ok(a && a.box && side, `an anchor and a side drawn: ${JSON.stringify(m.roots)}`);
    const mid = [a.box.x + a.box.width / 2, a.box.y + a.box.height / 2];
    assert.deepEqual(mid.map(Math.round), [Math.round(a.x), Math.round(a.y)], `centred on its spot: ${JSON.stringify(a)}`);
    assert.ok(a.box.width < 100, `as wide as its text, not the screen: ${a.box.width}`);
    const c = m.pause.clip;
    assert.ok(side.box.width < 200 && side.box.x >= c.x && side.box.x + side.box.width <= c.x + c.width
      && side.box.y >= c.y, `inside the map's area: ${JSON.stringify(side.box)} ${JSON.stringify(c)}`);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "drawn where the map puts it").status, Status::Passed, "{r:#?}");
}

/// A map root (`surface: "map"`) mounts with `ui.hud`, its MapAnchors' props checked as they render, and shows on the
/// fake game's pause map with its anchors on their spots; `game.ui.maps()` lists it, hidden while no map is up (its anchors placed once the fake game has a map up).
#[test]
fn a_map_root_mounts_and_is_listed_hidden_while_no_map_is_up() {
    let s = a_mod(
        "map-root",
        r#"import { Box, MapAnchor, MapSide, Text, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
const panel = jsx(Box, { children: [
  jsx(MapAnchor, { at: { page: "Field", xz: [10, -4] }, floor: 1, children: jsx(Text, { children: "here" }) }, "a"),
  jsx(MapAnchor, { marker: { layer: "notes", id: 3 }, offset: [0, -24], children: jsx(Text, { children: "note" }) }, "b"),
  jsx(MapAnchor, { at: { pos: { x: 1, y: 2, z: 3 } }, children: jsx(Text, { children: "Link" }) }, "c"),
  jsx(MapSide, { side: "left", children: jsx(Text, { children: "side" }) }, "d"),
] });
globalThis.handle = mount(panel, { surface: "map", map: "both" });"#,
        r#"import { MapAnchor, Box, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
import { has } from "longshot";
export default {
  "the map root": async (game, assert) => {
    await game.frames(2);
    const m = game.ui.maps();
    assert.equal(m.roots.length, 1, "one map root");
    // (the fake game's map screens are down until a test puts one up)
    if (!m.pause && !m.minimap) {
      assert.equal(m.roots[0].on, null, "no map up: hidden");
      assert.deepEqual(m.roots[0].anchors, [], "and nothing placed");
    }
    assert.equal(game.ui.findAll({ kind: "MapAnchor" }).length, 3, "its anchors in the tree");
    assert.ok(has("ui.surface.map") && has("ui.surface.minimap"), "the fake game draws the map surfaces");
    // (the pause map up on Field, 1 px a metre from (640, 360): the root on it, its two anchors with a spot placed (the
    //  marker's layer is none of the mod's), the point of the world on the page pageAt gives)
    game.map.places({ "*": { page: "Field" } });
    game.map.open("Field");
    await game.frames(2);
    const up = game.ui.maps();
    assert.ok(up.pause && !up.pause.round, "the pause map up");
    assert.equal(up.roots[0].on, "pause");
    const at = up.roots[0].anchors.map((a) => [Math.round(a.x), Math.round(a.y)]).sort();
    assert.deepEqual(at, [[641, 363], [650, 356]], `each on its spot: ${JSON.stringify(up.roots[0].anchors)}`);
    game.map.open(null);
    await game.frames(2);
    assert.equal(game.ui.maps().roots[0].on, null, "the map closed: hidden");
    // (what an anchor refuses, as it renders)
    assert.throws(() => MapAnchor({ at: { page: "Field", xz: [0, 0] }, marker: { layer: "a", id: "b" } }), /one of them/);
    assert.throws(() => MapAnchor({ at: { xz: [0, 0] } }), /give its page/);
    assert.throws(() => MapAnchor({ at: { page: "Field", xz: [0, 0] }, floor: 1.5 }), /whole number/);
    assert.throws(() => mount(jsx(Box, {}), { surface: "hud", map: "pause" }), /surface "map"/);
    assert.throws(() => mount(jsx(Box, {}), { surface: "map", map: "world" }), /"pause"/);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the map root").status, Status::Passed, "{r:#?}");
}

/// `game.ui.wheel` turns the mouse wheel as the renderer gives it to the UI: over a node it scrolls the Scroll under
/// it, a notch's fling gliding about 100 virtual px; a fraction is a touchpad's move, followed at once; with no target it
/// turns where the pointer was left, and it says why when the pointer is off the picture or the notches are none.
#[test]
fn the_wheel_scrolls_the_scroll_under_the_pointer() {
    let s = a_mod(
        "wheel",
        r#"import { Scroll, Text, Window, mount, styles } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
const st = styles({ box: { size: { height: 200 } } });
const lines = Array.from({ length: 60 }, (_, i) => jsx(Text, { children: `Line ${i}` }, i));
mount(jsx(Window, { title: "W", children: jsx(Scroll, { style: st.box, children: lines }) }), { open: true });"#,
        r#"export default {
  "the wheel": async (game, assert) => {
    await game.frames(2);
    const box = game.ui.find({ kind: "Scroll" });
    const at = () => game.ui.scroll(box).offset;
    assert.equal(at(), 0, "at the top");
    // (two notches over a line of it, given with the next frame: a fling, which glides 100 px a notch)
    game.ui.wheel("Line 1", 1);
    game.ui.wheel(null, 1);   // (the same place before the frame: they add up)
    assert.equal(at(), 0, "nothing until the next frame's present");
    await game.frames(60);
    assert.ok(Math.abs(at() - 200) < 1, `two notches down: ${at()}`);
    // (half a unit where the pointer is: a touchpad's move, 20 px at once, then its glide reckoned over the frame's
    //  dt (1/60 s): half of half its speed, 15 px more)
    game.ui.wheel(null, 0.5);
    await game.frames(1);
    assert.ok(Math.abs(at() - 220) < 1, `a touchpad's half unit, with the frame that takes it: ${at()}`);
    await game.frames(60);
    assert.ok(Math.abs(at() - 235) < 1, `a touchpad's half unit and its glide: ${at()}`);
    // (up, the default one notch, over the Scroll itself)
    game.ui.wheel(box, -1);
    await game.frames(60);
    assert.ok(Math.abs(at() - 135) < 1, `a notch up: ${at()}`);
    game.ui.wheel(box, -100);
    await game.frames(60);
    assert.equal(at(), 0, "never past the top");
    // (what it refuses: no notches, not a number, a fraction the UI takes as whole notches, two places in one frame)
    assert.throws(() => game.ui.wheel(box, 0), /not 0/);
    assert.throws(() => game.ui.wheel(box, null), /a number/);
    assert.throws(() => game.ui.wheel(box, 1.0005), /0\.001/);
    // (more than 0.001 as given, less once in f32, as the UI gets it)
    assert.throws(() => game.ui.wheel(box, 64.001001), /0\.001/);
    // (a turn at another place before the frame is refused and moves nothing: the pointer stays where the first
    //  one turned, and the wheel there adds to it)
    game.ui.wheel(box, 1);
    assert.throws(() => game.ui.wheel("Line 1", 1), /another place/);
    game.ui.wheel(null, 1);
    await game.frames(60);
    assert.ok(Math.abs(at() - 200) < 1, `the two turns over the Scroll, the refused one not: ${at()}`);
    // (the pointer off the picture: moved off it, or a drag that ended there)
    game.ui.hover(null);
    assert.throws(() => game.ui.wheel(null), /off the picture/);
    game.ui.move(game.ui.window("W"), -3000, 0);
    assert.throws(() => game.ui.wheel(null), /off the picture/);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""ui.hud"]"#, r#""ui.hud", "ui.window"]"#)));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the wheel").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_test_file_that_does_not_load_is_one_error() {
    let s = a_mod("no-load", "", "export default { oops: () => {} ");
    let r = run_dir(&s, None);
    assert_eq!(r.tests.len(), 1, "{r:#?}");
    assert_eq!(r.tests[0].status, Status::Error);
}

#[test]
fn the_command_prints_each_test_and_its_json_has_each_result() {
    let s = a_mod("json", "", r#"export default { "passes": () => {}, "fails": (g, assert) => assert.equal(1, 2) };"#);
    let dir = s.path().to_string_lossy().into_owned();
    let b = FakeBuilder::new("test-text");
    let (r, text) = b.run(&["test", &dir]);
    assert!(r.is_err(), "a failure fails the command");
    assert!(text.contains("ok - test/t.test.js: passes"), "{text}");
    assert!(text.contains("not ok - test/t.test.js: fails"), "{text}");
    assert!(text.contains("1 passed, 1 failed"), "{text}");
    let mut b = FakeBuilder::new("test-json");
    b.output = OutputMode::Json;
    let (_, text) = b.run(&["test", &dir, "--filter", "pass"]);
    let doc: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON document");
    assert_eq!(doc["ok"], true, "{doc}");
    let t = &doc["result"]["tests"][0];
    assert_eq!(
        (t["name"].as_str(), t["file"].as_str(), t["ok"].as_bool()),
        (Some("passes"), Some("test/t.test.js"), Some(true))
    );
    assert!(t["error"].is_null() && t["ms"].is_u64());
    assert_eq!(doc["result"]["passed"], 1);
}

#[test]
fn tests_are_found_in_test_tests_and_beside_the_sources() {
    let s = Scratch::new("find");
    for f in ["test/a.test.ts", "test/deep/b.test.js", "tests/c.test.mjs", "src/d.test.ts", "src/main.ts", "test/x.ts"]
    {
        s.write(f, "");
    }
    s.write("test/.hidden/e.test.ts", "");
    s.write("node_modules/f.test.ts", "");
    assert_eq!(find_tests(s.path()), ["src/d.test.ts", "test/a.test.ts", "test/deep/b.test.js", "tests/c.test.mjs"]);
}

#[test]
fn a_write_to_an_actor_is_made_at_its_next_update() {
    let s = Scratch::new("writes");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/w", "name": "W", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "actors.read", "actors.write"] }"#,
        ),
    );
    s.write("src/main.js", r#"import actors from "longshot/actors";
import log from "longshot/log";
actors.spawned.on((a) => { log.info("spawned " + a.type); try { log.info("set " + a.actor.setLife(3)); } catch (e) { log.info("threw " + e); } });"#);
    s.write(
        "test/t.test.js",
        r#"export default {
  "the write": async (game, assert) => {
    game.enterMap("f").setActor("a", { type: "Enemy_Octorok", life: 8, maxLife: 8 });
    await game.frames(4);
    assert.ok(game.logs.some((l) => l.text === "set true"), JSON.stringify(game.logs));
    assert.deepEqual(game.actorWrites, [{ key: "a", life: 3 }]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the write").status, Status::Passed, "{r:#?}");
}

/// One example's tests with its log, for a diagnosis: `MT_EXAMPLE=<name> cargo test -p modtool one_example -- --ignored
/// --nocapture`.
#[test]
#[ignore = "a diagnosis: names its example in MT_EXAMPLE"]
fn one_example() {
    let Some(name) = std::env::var_os("MT_EXAMPLE") else { return };
    let r = run(&examples().join(name), None, true, &mut |l| eprintln!("{l}")).expect("a run");
    for t in &r.tests {
        eprintln!("{}", line(t));
    }
}

/// The examples' folder.
fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/modding/examples")
}

/// The tests the examples' own tests and the other system mods' are split into, by the mod (the `k`th of the sorted
/// folders in shard `k % n`): one game runs at a time in a process, so the mods of one test ran one after another, and
/// that test was the slowest of all.
const EXAMPLE_SHARDS: usize = 6;
const SYSTEM_MOD_SHARDS: usize = 6;

/// Of `dirs`, shard `i`'s of `n` (the `k`th in shard `k % n`).
fn shard_of(dirs: Vec<PathBuf>, i: usize, n: usize) -> Vec<PathBuf> {
    dirs.into_iter().enumerate().filter(|(k, _)| k % n == i).map(|(_, d)| d).collect()
}

/// Every example mod's own tests, on the fake game, shard `i` of [`EXAMPLE_SHARDS`] of them: each must pass.
fn every_example_passes_its_tests(i: usize) {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(examples())
        .expect("the examples")
        .flatten()
        .map(|e| e.path())
        .filter(|p| api::manifest::file::has(p) && p.join("test").is_dir())
        .collect();
    dirs.sort();
    assert!(dirs.len() >= 30, "the examples: {dirs:?}");
    let dirs = shard_of(dirs, i, EXAMPLE_SHARDS);
    // (beside the other tests: an example's tests that time their script CPU are TIMED's, run alone by
    // every_example_passes_its_timed_tests; a read of cpuScale here fails: each example's thread refuses it. The examples
    // run side by side, a thread each, as every_system_mod_passes_its_tests runs the system mods: a run's state is its
    // thread's)
    let untimed = |t: &str| !timed(t);
    let results: Vec<(Vec<String>, usize)> = std::thread::scope(|scope| {
        let handles: Vec<_> = dirs
            .iter()
            .map(|d| {
                scope.spawn(move || {
                    super::cpu_ref::refuse();
                    let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let mut failed = Vec::new();
                    let mut passed = 0;
                    match super::run_picked(d, None, false, &mut |_| {}, Some(&untimed)) {
                        Ok(r) => {
                            for t in r.tests.iter().filter(|t| t.status.failed()) {
                                failed.push(format!(
                                    "{name}: {}: {}: {}",
                                    t.file,
                                    t.name,
                                    t.message.lines().take(8).collect::<Vec<_>>().join(" | ")
                                ));
                            }
                            passed += r.counts().0;
                        }
                        Err(e) => failed.push(format!("{name}: {e}")),
                    }
                    (failed, passed)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("an example's test thread")).collect()
    });
    let passed: usize = results.iter().map(|r| r.1).sum();
    let failed: Vec<String> = results.into_iter().flat_map(|r| r.0).collect();
    assert!(failed.is_empty(), "{passed} passed, {} failed:\n{}", failed.len(), failed.join("\n"));
}

/// The examples' timed tests (TIMED's), alone, as a COST_TIMED mod's: each must pass, and at least one is found.
#[test]
fn every_example_passes_its_timed_tests() {
    let found = std::cell::Cell::new(0);
    let pick = |t: &str| {
        let is = timed(t);
        found.set(found.get() + usize::from(is));
        is
    };
    let mut failed = Vec::new();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(examples())
        .expect("the examples")
        .flatten()
        .map(|e| e.path())
        .filter(|p| api::manifest::file::has(p) && p.join("test").is_dir())
        .collect();
    dirs.sort();
    for d in &dirs {
        let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match super::run_picked(d, None, false, &mut |_| {}, Some(&pick)) {
            Ok(r) => {
                failed.extend(r.tests.iter().filter(|t| t.status.failed()).map(|t| {
                    format!("{name}: {}: {}", t.name, t.message.lines().take(8).collect::<Vec<_>>().join(" | "))
                }))
            }
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    if found.get() == 0 {
        failed.push("no example test is in TIMED: take its entry out".to_owned());
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The system mods whose tests time their own script CPU (cost ceilings times cpuScale, cpu_ref.rs), and the shards
/// their other tests run in. Such a mod's timed tests (TIMED) are a test of their own, which .config/nextest.toml runs
/// with the machine to itself; its other tests are split into that many tests, which run beside the rest (the menu's
/// walk every page and control, minutes in one process). every_system_mod_passes_its_tests leaves these mods out.
const COST_TIMED: [(&str, usize); 4] = [("menu", 16), ("mod-inspector", 3), ("fps-counter", 4), ("progress", 1)];

/// The tests of COST_TIMED's mods and of the examples that time their own script CPU (they read game.cpuScale), by the
/// start of their name: a test that reads it in a shard or beside the other examples fails, naming this list.
const TIMED: [&str; 7] = [
    "cost: ",
    "a redraw of 64 bars and the line costs under 0.2 ms of script", // (docs/modding/examples/sparkline)
    "speed: a tab switched to is drawn whole",
    "a held scroll, an open dropdown, the pointer moving and typing cost the script almost nothing",
    "every frame well under the script budget",
    "cost: opened with many mods",
    "in play, the corner panel always shown and the marks on, a second's work stays far under a callback's 5 ms",
];

fn timed(test: &str) -> bool {
    TIMED.iter().any(|t| test.starts_with(t))
}

/// The fewest tests a system mod must pass (the floors its own test had before they ran side by side); any other mod at
/// least one, unless every test of it needs the real game (grass's).
fn passed_floor(name: &str) -> usize {
    match name {
        "menu" | "mods-tab" | "crt" | "colour-vision" | "colour-adjust" | "area-names" | "mod-inspector"
        | "fps-counter" | "benchmark" | "controller-speaker" | "progress" => 5,
        "skip-title" => 4,
        _ => 1,
    }
}

/// A system mod's own tests on the fake game: what failed (empty: it passed). `LONGSHOT_COST_REPORT=1`: each cost test's
/// measured ms, its log line, printed passed or not.
fn system_mod_failures(dir: &Path) -> Vec<String> {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    system_mod_picked_failures(dir, None, passed_floor(&name))
}

/// [`system_mod_failures`] of the tests `pick` takes, `floor` of them at least passed.
fn system_mod_picked_failures(dir: &Path, pick: Option<&dyn Fn(&str) -> bool>, floor: usize) -> Vec<String> {
    let report = std::env::var_os("LONGSHOT_COST_REPORT").is_some_and(|v| v == "1");
    let mut cost = |l: &str| {
        if l.contains("[test info]") && l.contains(" cost: ") {
            println!("{}", l.trim_start());
        }
    };
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let r = match super::run_picked(dir, None, report, &mut cost, pick) {
        Ok(r) => r,
        Err(e) => return vec![format!("{name}: {e}")],
    };
    let mut failed: Vec<String> = r
        .tests
        .iter()
        .filter(|t| t.status.failed())
        .map(|t| format!("{name}: {}: {}", t.name, t.message.lines().take(12).collect::<Vec<_>>().join(" | ")))
        .collect();
    if r.tests.is_empty() {
        failed.push(format!("{name}: no test found"));
    }
    // (runner.js skips a test that needs the real game as "real game only": a mod with only those, grass, passes none)
    let game_only =
        !r.tests.is_empty() && r.tests.iter().all(|t| t.status == Status::Skipped && t.message == "real game only");
    if !r.tests.is_empty() && !game_only && r.counts().0 < floor {
        failed.push(format!("{name}: {} passed, fewer than {floor}: {:?}", r.counts().0, r.counts()));
    }
    failed
}

fn system_mods() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods")
}

/// A COST_TIMED mod's timed tests (TIMED's), alone: each of them it has must pass.
fn system_mod_timed_tests_pass(name: &str) {
    let want = std::cell::Cell::new(0);
    let pick = |t: &str| {
        let is = timed(t);
        want.set(want.get() + usize::from(is));
        is
    };
    let mut failed = system_mod_picked_failures(&system_mods().join(name), Some(&pick), 1);
    if want.get() == 0 {
        failed.push(format!("{name}: none of its tests is in TIMED: take it out of COST_TIMED"));
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The known slow tests of COST_TIMED's mods (besides TIMED's), by the start of their name, with their rough time in
/// ms (a dev PC's, Cargo.toml's opt-levels); any other counts SHARD_COST_DEFAULT. The shards are split by these costs,
/// not by count: a slow test dealt into a shard with its share of the others made that shard the slowest test of all.
/// A test missing here only unbalances the shards, it never drops out of them.
const SHARD_COST: [(&str, &str, u32); 14] = [
    ("menu", "search: finds mods and what they hold", 2_500),
    ("menu", "every tab and page: the keys light a labelled row whole", 6_000),
    ("menu", "a section's title clicked toggles it", 3_300),
    ("menu", "compact: the card is a quarter of the screen wide", 3_300),
    ("menu", "layout: every tab draws its rows", 2_700),
    ("menu", "keys and pad reach every control of every tab and page", 1_900),
    ("menu", "layout: every page a link opens draws its rows", 1_850),
    ("menu", "the Bindings page: every control", 1_600),
    ("menu", "each tab and sub-page keeps its own scroll", 1_500),
    ("menu", "Page Up and Page Down go by sections", 1_350),
    ("menu", "a tab or page switched to is the page before", 1_200),
    ("menu", "every page a link opens has the header", 1_150),
    ("fps-counter", "every text whole in its Canvas", 13_000),
    ("fps-counter", "the graph's columns by their frames' times", 1_150),
];
const SHARD_COST_DEFAULT: u32 = 300;

fn shard_cost(name: &str, test: &str) -> u32 {
    SHARD_COST.iter().find(|(m, t, _)| *m == name && test.starts_with(t)).map_or(SHARD_COST_DEFAULT, |c| c.2)
}

/// Each test's shard among `n`, by cost: the costliest first, each into the shard with the least so far (the lowest
/// such): the same for every shard's run, since it depends on the names alone.
fn shards_by_cost(name: &str, tests: &[String], n: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..tests.len()).collect();
    order.sort_by_key(|&k| std::cmp::Reverse(shard_cost(name, &tests[k])));
    let (mut load, mut of) = (vec![0u64; n], vec![0; tests.len()]);
    for k in order {
        let s = (0..n).min_by_key(|&s| load[s]).expect("a shard");
        load[s] += u64::from(shard_cost(name, &tests[k]));
        of[k] = s;
    }
    of
}

/// Shard `i` of a COST_TIMED mod's other tests (of those TIMED leaves, [`shards_by_cost`]'s `i`th), beside the other
/// tests: a read of cpuScale fails there. Each shard must pass at least one, and the shards together the mod's floor.
fn system_mod_shard_passes(name: &str, i: usize) {
    let n = COST_TIMED.iter().find(|(m, _)| *m == name).map(|(_, n)| *n).expect("a COST_TIMED mod");
    super::cpu_ref::refuse();
    let dir = system_mods().join(name);
    // (the names first, in a run that picks none)
    let names = std::cell::RefCell::new(Vec::new());
    let list = |t: &str| {
        if !timed(t) {
            names.borrow_mut().push(t.to_owned());
        }
        false
    };
    let listed = super::run_picked(&dir, None, false, &mut |_| {}, Some(&list));
    let names = names.into_inner();
    let mine: std::collections::HashSet<&str> =
        shards_by_cost(name, &names, n).iter().zip(&names).filter(|(s, _)| **s == i).map(|(_, t)| t.as_str()).collect();
    let pick = |t: &str| mine.contains(t);
    let mut failed = system_mod_picked_failures(&dir, Some(&pick), 1);
    if let Err(e) = listed {
        failed.push(format!("{name}: listing its tests: {e}"));
    }
    // (the shards' floors together: at least the mod's own, with as many shards as tests at least)
    let floor = passed_floor(name);
    if names.len() < floor.max(n) {
        failed.push(format!("{name}: {} tests besides TIMED's, fewer than {}", names.len(), floor.max(n)));
    }
    // (a renamed test's cost line would be stale unseen)
    for (_, t, _) in SHARD_COST.iter().filter(|c| c.0 == name) {
        if !names.iter().any(|x| x.starts_with(t)) {
            failed.push(format!("{name}: no test starts with SHARD_COST's {t:?}: rename or drop it"));
        }
    }
    // (two tests of one name would both be picked by the shard of either)
    let unique: std::collections::HashSet<&String> = names.iter().collect();
    if unique.len() != names.len() {
        failed.push(format!("{name}: two of its tests have one name"));
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The cost split deals every test to exactly one shard, none empty, and keeps a slow test apart from the others.
#[test]
fn the_shards_by_cost_cover_each_test_once() {
    for (name, n) in COST_TIMED {
        let mut tests: Vec<String> = (0..40).map(|k| format!("test {k}")).collect();
        tests.extend(SHARD_COST.iter().filter(|c| c.0 == name).map(|c| format!("{} (and more)", c.1)));
        let of = shards_by_cost(name, &tests, n);
        assert_eq!(of.len(), tests.len());
        for s in 0..n {
            assert!(of.contains(&s), "{name}: shard {s} empty");
        }
        assert!(of.iter().all(|&s| s < n));
    }
    // (the heaviest alone in its shard when the rest fill the others)
    let tests: Vec<String> =
        ["search: finds mods and what they hold", "a", "b", "c"].iter().map(|t| (*t).to_owned()).collect();
    let of = shards_by_cost("menu", &tests, 2);
    assert!(of[1..].iter().all(|&s| s != of[0]), "{of:?}");
}

/// Every other system mod's own tests (`game/mods/<mod>/test/`), on the fake game, side by side, shard `i` of
/// [`SYSTEM_MOD_SHARDS`] of them: each must pass (tests that need the real game are skipped).
fn every_system_mod_passes_its_tests(i: usize) {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(system_mods())
        .expect("game/mods")
        .flatten()
        .map(|e| e.path())
        .filter(|p| api::manifest::file::has(p) && p.join("test").is_dir())
        .collect();
    dirs.sort();
    // (the count of game/mods' folders with a test/ when this was written: a mod's tests can't drop out unseen)
    assert!(dirs.len() >= 23, "the system mods with tests: {dirs:?}");
    for (name, _) in COST_TIMED {
        assert!(dirs.iter().any(|d| d.ends_with(name)), "{name}: no game/mods/{name}/test (COST_TIMED)");
    }
    dirs.retain(|d| !COST_TIMED.iter().any(|(n, _)| d.ends_with(n)));
    let dirs = shard_of(dirs, i, SYSTEM_MOD_SHARDS);
    let failed: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = dirs
            .iter()
            .map(|d| {
                scope.spawn(move || {
                    super::cpu_ref::refuse();
                    system_mod_failures(d)
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("a mod's test thread")).collect()
    });
    assert!(failed.is_empty(), "{} failed:\n{}", failed.len(), failed.join("\n"));
}

/// The Insert menu (`game/mods/menu`): its cost tests, alone.
#[test]
fn the_menu_passes_its_timed_tests() {
    system_mod_timed_tests_pass("menu");
}

/// The mod inspector's cost test, alone.
#[test]
fn the_mod_inspector_passes_its_timed_tests() {
    system_mod_timed_tests_pass("mod-inspector");
}

/// The FPS counter's cost test, alone.
#[test]
fn the_fps_counter_passes_its_timed_tests() {
    system_mod_timed_tests_pass("fps-counter");
}

/// Progress's cost test (a second's work of the corner panel and the labels), alone.
#[test]
fn the_progress_passes_its_timed_tests() {
    system_mod_timed_tests_pass("progress");
}

/// COST_TIMED's shards, a test each: the menu's parity with the C++ menu's every row, the mod inspector's window over
/// stand-ins' numbers (`game.fakeMod`, `game.modStats`, `game.controls`), the FPS counter's levels over the fake
/// renderer's statistics (`game.frameStats`), Progress's window, corner panel and labels over `longshot/progress`.
macro_rules! shards {
    ($($test:ident: $name:literal, $i:literal;)*) => {$(
        #[test]
        fn $test() {
            system_mod_shard_passes($name, $i);
        }
    )*};
}

shards! {
    the_menu_passes_its_tests_0: "menu", 0;
    the_menu_passes_its_tests_1: "menu", 1;
    the_menu_passes_its_tests_2: "menu", 2;
    the_menu_passes_its_tests_3: "menu", 3;
    the_menu_passes_its_tests_4: "menu", 4;
    the_menu_passes_its_tests_5: "menu", 5;
    the_menu_passes_its_tests_6: "menu", 6;
    the_menu_passes_its_tests_7: "menu", 7;
    the_menu_passes_its_tests_8: "menu", 8;
    the_menu_passes_its_tests_9: "menu", 9;
    the_menu_passes_its_tests_10: "menu", 10;
    the_menu_passes_its_tests_11: "menu", 11;
    the_menu_passes_its_tests_12: "menu", 12;
    the_menu_passes_its_tests_13: "menu", 13;
    the_menu_passes_its_tests_14: "menu", 14;
    the_menu_passes_its_tests_15: "menu", 15;
    the_mod_inspector_passes_its_tests_0: "mod-inspector", 0;
    the_mod_inspector_passes_its_tests_1: "mod-inspector", 1;
    the_mod_inspector_passes_its_tests_2: "mod-inspector", 2;
    the_fps_counter_passes_its_tests_0: "fps-counter", 0;
    the_fps_counter_passes_its_tests_1: "fps-counter", 1;
    the_fps_counter_passes_its_tests_2: "fps-counter", 2;
    the_fps_counter_passes_its_tests_3: "fps-counter", 3;
    the_progress_passes_its_tests_0: "progress", 0;
}

/// The examples' and the other system mods' shards, a test each.
macro_rules! mod_shards {
    ($($test:ident: $f:ident, $i:literal;)*) => {$(
        #[test]
        fn $test() {
            $f($i);
        }
    )*};
}

mod_shards! {
    every_example_passes_its_tests_0: every_example_passes_its_tests, 0;
    every_example_passes_its_tests_1: every_example_passes_its_tests, 1;
    every_example_passes_its_tests_2: every_example_passes_its_tests, 2;
    every_example_passes_its_tests_3: every_example_passes_its_tests, 3;
    every_example_passes_its_tests_4: every_example_passes_its_tests, 4;
    every_example_passes_its_tests_5: every_example_passes_its_tests, 5;
    every_system_mod_passes_its_tests_0: every_system_mod_passes_its_tests, 0;
    every_system_mod_passes_its_tests_1: every_system_mod_passes_its_tests, 1;
    every_system_mod_passes_its_tests_2: every_system_mod_passes_its_tests, 2;
    every_system_mod_passes_its_tests_3: every_system_mod_passes_its_tests, 3;
    every_system_mod_passes_its_tests_4: every_system_mod_passes_its_tests, 4;
    every_system_mod_passes_its_tests_5: every_system_mod_passes_its_tests, 5;
}

/// Every shard of COST_TIMED is a test above: a mod's shards can't grow unseen past its tests.
#[test]
fn every_shard_is_a_test() {
    let src = include_str!("tests.rs");
    for (name, n) in COST_TIMED {
        let ours = src.matches(&format!(": \"{name}\", ")).count();
        assert_eq!(ours, n, "{name}: {n} shards in COST_TIMED, {ours} in shards!");
    }
    for (f, n) in
        [("every_example_passes_its_tests", EXAMPLE_SHARDS), ("every_system_mod_passes_its_tests", SYSTEM_MOD_SHARDS)]
    {
        // (each of the shards 0..n registered once: a shard missing or twice drops its mods' tests unseen)
        let ours = src.matches(&format!(": {f}, ")).count();
        assert_eq!(ours, n, "{f}: {n} shards, {ours} in mod_shards!");
        for i in 0..n {
            let at = src.matches(&format!(": {f}, {i};")).count();
            assert_eq!(at, 1, "{f}: shard {i} {at} times in mod_shards!");
        }
    }
}

/// The pause menu button (`game/mods/menu-button`): its text in the game's language (#3735).
#[test]
fn the_pause_menu_button_passes_its_tests() {
    let r = run(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/menu-button"), None, false, &mut |_| {})
        .expect("a run");
    let failed: Vec<String> =
        r.tests.iter().filter(|t| t.status.failed()).map(|t| format!("{}: {}", t.name, t.message)).collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert_eq!(r.counts().0, 2, "its tests ran: {:?}", r.counts());
}

/// The test of a made-up mod (`dir`'s mod.toml and src/main.js beside its other files) run alone: it must pass.
fn passes(s: &Scratch, dir: &str) {
    let r = run(&s.path().join(dir), None, false, &mut |_| {}).expect("a run");
    let failed: Vec<String> =
        r.tests.iter().filter(|t| t.status.failed()).map(|t| format!("{}: {}", t.name, t.message)).collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(r.counts().0 >= 1, "its tests ran: {r:#?}");
}

#[test]
fn a_stand_in_answers_throws_hears_emits_and_stops() {
    let s = Scratch::new("stand-in");
    s.write(
        "t/mod.toml",
        crate::testing::toml_of(r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js", "entry": "src/main.js",
  "permissions": ["state.read"], "dependencies": ["local/fake"] }"#),
    );
    s.write(
        "t/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import { event, emit } from "longshot/mods";
import { twice, boom, later } from "mod:local/fake";
let n = 0;
event("local/fake:pong").on((d) => log.info(`pong ${JSON.stringify(d)}`));
update.on(() => {
  n += 1;
  if (n === 1) {
    twice(21).then((v) => log.info(`twice ${v}`));
    boom().then(() => log.info("no throw"), (e) => log.info(`boom ${e.message}`));
    later(1).then((v) => log.info(`later ${v}`));
    emit("ping", { n });
  }
  if (n === 5)
    twice(1).then(() => log.info("answered"), (e) => log.info(`refused ${e.message}`));
});"#,
    );
    s.write(
        "t/test/t.test.js",
        r#"export default {
  "a stand-in": async (game, assert) => {
    const fake = game.fakeMod("local/fake", { exports: {
      twice(n) { return n * 2; },
      boom() { throw new Error("no"); },
      async later(n) { return n + 1; },
    } });
    fake.on("local/t:ping", () => {});
    assert.equal(fake.running, false, "not before the game starts");
    assert.deepEqual(fake.manifest.exports, ["twice", "boom", "later"]);
    await game.frames(1);
    assert.equal(fake.running, true);
    fake.emit("pong", { hi: 1 });
    await game.frames(3);
    fake.stop();
    await game.frames(2);
    // (the async export's answer may come at the next frame, with the stand-in's event: their order is not the test's)
    assert.deepEqual(game.logs.map((l) => l.text).sort(), ["twice 42", "boom local/fake's boom threw: Error: no",
      "later 2", "pong {\"hi\":1}", "refused local/fake is not running (not installed, off, failed or stopped)"].sort());
    assert.deepEqual(fake.calls.map((c) => [c.caller, c.name, c.args]),
      [["local/t", "twice", [21]], ["local/t", "boom", []], ["local/t", "later", [1]]]);
    assert.deepEqual(fake.heard, [{ name: "local/t:ping", data: { n: 1 }, from: "local/t" }]);
    assert.equal(fake.running, false);
    assert.equal(game.mod("local/fake"), fake);
    assert.equal(game.mod("local/none"), null);
    assert.throws(() => game.fakeMod("local/late", {}), /before the game starts/);
  },
};"#,
    );
    passes(&s, "t");
}

#[test]
fn an_added_mod_runs_before_the_mod_that_needs_it_and_off_keeps_that_one_off() {
    let s = Scratch::new("added");
    s.write(
        "t/mod.toml",
        crate::testing::toml_of(r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js", "entry": "src/main.js",
  "dependencies": ["local/lib"] }"#),
    );
    s.write(
        "t/src/main.js",
        r#"import log from "longshot/log";
import { hello } from "mod:local/lib";
hello("t").then((v) => log.info(v));"#,
    );
    s.write(
        "lib/mod.toml",
        crate::testing::toml_of(r#"{ "id": "local/lib", "name": "Lib", "version": "1.0.0", "api": "0.1", "runtime": "js", "entry": "src/main.js",
  "exports": ["hello"] }"#),
    );
    s.write(
        "lib/src/main.js",
        r#"import log from "longshot/log";
import { caller } from "longshot/mods";
export function hello(who) { return `hello ${who}, from ${caller()}`; }
log.info("lib up");"#,
    );
    s.write(
        "t/test/t.test.js",
        r#"export default {
  "beside it": async (game, assert) => {
    const lib = game.addMod("../lib");
    assert.equal(lib.id, "local/lib");
    assert.equal(lib.started, false);
    await game.frames(2);
    assert.deepEqual(lib.logs.map((l) => l.text), ["lib up"]);
    assert.deepEqual(game.logs.map((l) => l.text), ["hello t, from local/t"]);
    assert.ok(lib.started && !lib.stopped);
    assert.equal(game.mod("local/lib"), lib);
    lib.stop();
    await game.frames(1);
    assert.ok(lib.stopped);
  },
  "switched off": async (game, assert) => {
    game.addMod("../lib", { off: true });
    await assert.rejects(game.start(), /a mod it needs is off \(local\/lib\)/);
  },
  "an option the fake game lacks": async (game, assert) => {
    assert.throws(() => game.addMod("../lib", { dev: true }), /not in the fake game yet/);
  },
};"#,
    );
    passes(&s, "t");
}

#[test]
fn a_system_mod_inspects_the_mods_beside_it_and_its_controls_are_listed() {
    let s = Scratch::new("inspect");
    s.write(
        "insp/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "system/insp", "name": "Insp", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "mods.inspect", "mods.control"],
  "system": { "enabled": "with-mods", "required": false } }"#,
        ),
    );
    s.write(
        "insp/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import { inspect, logs, restart, setEnabled, reload } from "longshot/mods";
let n = 0;
update.on(() => {
  n += 1;
  if (n !== 2)
    return;
  const s = inspect();
  // (a line each: a log line is cut at 239 bytes)
  log.info(JSON.stringify({ total: s.totalMs, native: s.nativeMs, running: s.running, faults: s.faults,
    fault: s.budget.frameFaultMs }));
  for (const m of s.mods)
    log.info(JSON.stringify([m.id, m.name, m.state, m.system, m.frameMs, m.budgetUsed, m.canRestart, m.canReload,
      m.claims, m.native]));
  log.info(JSON.stringify(logs("mooki/b")));
  setEnabled("mooki/a", false);
  restart("mooki/b");
  reload("mooki/a");
});"#,
    );
    s.write(
        "insp/test/t.test.js",
        r#"export default {
  "inspect() and the controls": async (game, assert) => {
    assert.equal(game.system, true);
    game.fakeMod("mooki/a", { name: "A" });
    const b = game.fakeMod("mooki/b", {});
    game.modStats("mooki/a", { frameMs: 2, native: { frameMs: 0.5, sitesMs: 0.25 }, claims: ["camera"] });
    game.modStats("mooki/b", { faults: 2, logs: [{ frame: 7, level: "warn", text: "b1" }] });
    assert.throws(() => game.modStats("mooki/none", {}), /no mod of this game's/);
    assert.throws(() => game.modStats("mooki/a", { speed: 1 }), /no number "speed"/);
    await game.frames(1);
    b.stop();
    await game.frames(2);
    const [snap, ...rest] = game.logs.map((l) => l.text).filter((t) => /^[[{]/.test(t)).map((t) => JSON.parse(t));
    const mods = rest.slice(0, 3), blog = rest[3];
    const native = { frameMs: 0.5, averageMs: 0, maxMs: 0, sitesMs: 0.25, siteCalls: 0, totalMs: 0, on: true };
    const { fault, ...totals } = snap;
    assert.deepEqual(totals, { total: 2, native: 0.75, running: 2, faults: 2 });
    assert.ok(fault > 2, "the frame fault budget is over A's 2 ms");
    // (A's share: its 2 ms of the frame fault budget, script's limits.rs MOD_FRAME_FAULT_NS, as inspect() gives it)
    const share = Math.round((2 / fault) * 10000) / 10000;
    assert.deepEqual(mods, [
      ["system/insp", "Insp", "running", true, 0, 0, false, false, [], null],
      ["mooki/a", "A", "running", false, 2, share, false, false, ["camera"], native],
      ["mooki/b", "mooki/b", "stopped", false, 0, 0, true, false, [], null]]);
    assert.deepEqual(blog, [{ frame: 7, level: "warn", text: "b1" }]);
    assert.deepEqual(game.controls, [{ op: "setEnabled", id: "mooki/a", on: false }, { op: "restart", id: "mooki/b" }]);
  },
};"#,
    );
    passes(&s, "insp");
}

/// `longshot/stats`' `modTime()` is the mod's own script time with no permission, null at the first read (the view is
/// made from it on); `mods()` needs `mods.inspect`, and a system mod holding it reads every running mod's.
#[test]
fn a_mod_reads_its_own_time_and_a_system_mod_every_mods() {
    let s = a_mod(
        "mod-time",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import stats from "longshot/stats";
let n = 0;
update.on(() => {
  n += 1;
  if (n !== 1 && n !== 3)
    return;
  log.info(JSON.stringify(stats.modTime()));
  try { stats.mods(); log.info("mods: read"); } catch (e) { log.info(`mods: ${e.name}`); }
});"#,
        r#"export default {
  "its own time": async (game, assert) => {
    game.modStats("local/t", { frameMs: 1.5, averageMs: 1.25, maxMs: 3 });
    await game.frames(3);
    const lines = game.logs.map((l) => l.text);
    assert.deepEqual(lines.filter((t) => t.startsWith("mods:")), ["mods: PermissionError", "mods: PermissionError"]);
    const times = lines.filter((t) => !t.startsWith("mods:")).map((t) => JSON.parse(t));
    assert.deepEqual(times, [null, { id: "local/t", frameMs: 1.5, averageMs: 1.25, maxMs: 3 }]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert!(r.tests.iter().all(|t| !t.status.failed()) && !r.tests.is_empty(), "{r:#?}");

    let s = Scratch::new("mods-time");
    s.write(
        "insp/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "system/insp", "name": "Insp", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "mods.inspect"], "system": { "enabled": "with-mods", "required": false } }"#,
        ),
    );
    s.write(
        "insp/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import stats from "longshot/stats";
update.on(() => log.info(JSON.stringify(stats.mods().map((m) => [m.id, m.frameMs]))));"#,
    );
    s.write(
        "insp/test/t.test.js",
        r#"export default {
  "every running mod's time": async (game, assert) => {
    game.fakeMod("mooki/a", {});
    game.modStats("mooki/a", { frameMs: 2 });
    await game.frames(2);
    const got = game.logs.map((l) => JSON.parse(l.text));
    // (a mod holding mods.inspect has the view made every frame: its first read is filled)
    assert.deepEqual(got, [[["system/insp", 0], ["mooki/a", 2]], [["system/insp", 0], ["mooki/a", 2]]]);
  },
};"#,
    );
    passes(&s, "insp");
}

/// `items.grant`'s `show`: once each item is given the game's pickup window shows it, one at a time, each asked once
/// the window shows nothing (the fake window, as the game's, drops a request it takes while it shows an item); a
/// grant without it shows none; a rupee shows one though its pouch count never moves (it goes to the wallet); none is
/// asked until the game has been in play a moment (out of an event), counted from the window queued; a map's load lets go of the windows waiting, and
/// the window left in it while it showed (its fields stay as they were, through a load longer than a request's wait) is
/// asked anyway once seen stuck; a reward made as a save is loaded shows, while the play before's waiting window does
/// not; a mod stopped, or whose `items.grant` is taken back (its `items.read` kept), takes its windows still waiting with
/// it, also when switched on again at once. The rupee's two go to
/// the wallet, not the pouch.
#[test]
fn a_grant_with_show_puts_up_the_pickup_window_one_at_a_time() {
    let s = Scratch::new("grant-show");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "items.read", "storage"], "multiplayer": "all",
  "settings": [{ "id": "items", "type": "text", "label": "Items" }, { "id": "onLoad", "type": "text", "label": "On load" }] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { grant, granted, held } from "longshot/items";
import log from "longshot/log";
import settings, { changed } from "longshot/settings";
import { save } from "longshot/storage";
// (a listener, so items.read alone keeps the items watched once items.grant is taken back)
granted.on(() => {});
const give = (list) => {
  for (const item of list.split(" "))
    void grant(item.replace("!", ""), { count: 2, show: !item.endsWith("!") }).catch(() => {});
};
changed.on(() => {
  const items = settings.get("items");
  if (items === "?held") log.info(`held ${JSON.stringify(held("Obj_Rupee_Red"))}`);
  else if (items) give(items);
});
// (a reward made as a save is loaded: its window is the new playthrough's)
save.loaded.on(() => {
  const items = settings.get("onLoad");
  if (items) give(items);
});"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "each shown in turn": async (game, assert) => {
    game.enterMap("test-field");
    game.setPlayer({ rupees: 3, maxRupees: 500 });
    game.saveGame(0);
    await game.frames(1);
    game.setSetting("items", "Item_Bomb Item_Arrow Item_Seed! Obj_Rupee_Red");
    await game.frames(600);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb", "Item_Arrow", "Obj_Rupee_Red"], "the third had no show");
    const [a, b] = game.pickUpWindows.map((w) => w.frame);
    // (the second waits for the first's timers to run out (the fake window's 10 frames), then its own wait (12))
    assert.ok(b - a >= 10 + 12, `${a} then ${b}`);
    assert.deepEqual(game.grants.map((g) => g.state), ["given", "given", "given", "given"]);
    // (two red rupees went to the wallet, at the fake game's 20 each; the pouch holds none)
    assert.equal(game.player().rupees, 3 + 40, "the wallet took them");
    game.setSetting("items", "?held");
    await game.frames(1);
    assert.ok(game.logs.some((l) => l.text === "held 0"), JSON.stringify(game.logs.map((l) => l.text)));
  },
  "a reward made as a save is loaded shows; the play before's waiting window does not": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    await game.frames(1);
    game.setSetting("items", "Item_Bomb Item_Arrow");
    for (let i = 0; i < 200 && game.pickUpWindows.length === 0; i++) await game.frames(1);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"], "the first shows, the second waits");
    // (both in the save now: the load gives neither again, and the reward is the frame's one grant; the list emptied
    // first, as each setting's change gives it)
    game.saveGame(0);
    game.setSetting("items", "");
    game.setSetting("onLoad", "Item_Seed");
    await game.frames(1);
    game.loadSlot(0);
    await game.frames(300);
    const got = game.pickUpWindows.map((w) => w.item);
    assert.deepEqual(got, ["Item_Bomb", "Item_Seed"], `the arrow's went with its play: ${JSON.stringify(game.pickUpWindows)}`);
  },
  "a window waits until the game has been in play a moment": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    await game.frames(100);
    game.setState({ mode: "movie" });
    game.setSetting("items", "Item_Bomb");
    await game.frames(100);
    assert.deepEqual(game.pickUpWindows, [], "none in an event");
    game.setState({ mode: "play" });
    await game.frames(40);
    assert.deepEqual(game.pickUpWindows, [], "none in the first frames of play");
    await game.frames(100);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"]);
    assert.deepEqual(game.grants.map((g) => g.state), ["given"], "given at once, shown later");
  },
  "the settling counts from the window queued, not from play before it": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    await game.frames(200);
    game.setSetting("items", "Item_Bomb");
    await game.frames(40);
    assert.deepEqual(game.pickUpWindows, [], "long in play, yet asked only 60 settled frames after it was queued");
    await game.frames(100);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"]);
  },
  "a map left mid-window: the windows waiting go, and the next map's still show": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    await game.frames(1);
    game.setSetting("items", "Item_Bomb Item_Arrow");
    for (let i = 0; i < 200 && game.pickUpWindows.length === 0; i++) await game.frames(1);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"], "the first shows");
    // (left while it shows: the fake window, as the game's, stops with its timers part way, and stays so through a
    // load longer than a request's wait)
    game.setState({ mode: "loading" });
    await game.frames(60);
    game.enterMap("test-forest");
    game.setSetting("items", "Item_Seed");
    await game.frames(300);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb", "Item_Seed"], "the arrow went with its map");
    assert.deepEqual(game.grants.map((g) => g.state), ["given", "given", "given"], "each given");
  },
  "a mod switched off takes its waiting windows": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    await game.frames(1);
    game.setSetting("items", "Item_Bomb Item_Arrow");
    for (let i = 0; i < 200 && game.pickUpWindows.length === 0; i++) await game.frames(1);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"]);
    game.stop();
    await game.frames(300);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"], "the second went with its mod");
  },
  "items.grant taken back while a window waits, items.read kept: the window never shows": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    await game.frames(1);
    game.setSetting("items", "Item_Bomb Item_Arrow");
    for (let i = 0; i < 200 && game.pickUpWindows.length === 0; i++) await game.frames(1);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"], "the first shows, the second waits");
    // (the fake window's timers reach 0 ten frames after it showed: the arrow would be asked at that frame's step.
    // Taken back just before it, as the loader applies a player's change before the items' step)
    await game.frames(9);
    game.revoke("items.grant");
    await game.frames(300);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"], "the arrow's window went with the permission");
  },
  "a mod switched off and on again before its window's wait ran out: the old window stays gone": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    await game.frames(1);
    game.setSetting("items", "Item_Bomb Item_Arrow");
    for (let i = 0; i < 200 && game.pickUpWindows.length === 0; i++) await game.frames(1);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"]);
    await game.turnOff();
    await game.turnOn();
    await game.frames(300);
    assert.deepEqual(game.pickUpWindows.map((w) => w.item), ["Item_Bomb"], "the arrow's went with the stop");
  },
};"#,
    );
    let r = run_dir(&s, None);
    for t in &r.tests {
        assert!(!t.status.failed(), "{}: {}", t.name, t.message);
    }
    assert_eq!(r.tests.len(), 8, "{r:#?}");
}

/// The journal must undo the named keys the gift added, not the requested bomb or the generic key the pouch saw.
#[test]
fn stopping_before_a_save_takes_back_the_named_keys_a_gift_gave_for_a_grant() {
    let s = Scratch::new("grant-dungeon-gift");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "state.write"], "multiplayer": "all",
  "claims": ["items.rewards"], "settings": [{ "id": "go", "type": "text", "label": "Go" }] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { rewards } from "longshot/rules";
import { grant } from "longshot/items";
import settings, { changed } from "longshot/settings";
changed.on(() => {
  if (settings.get("go") === "rule")
    rewards.add({ where: { gives: "Item_Bomb" }, give: { item: "Item_Dungeon_SmallKey_ForestTemple", count: 2 } });
  else void grant("Item_Bomb", { key: "gift", show: true });
});"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "two keys for one bomb, stopped before saving": async (game, assert) => {
    const held = "DungeonInfo.ForestTemple.SmallKeyNum", total = "DungeonInfo.ForestTemple.SmallKeyTotalNum";
    game.enterMap("test-field");
    game.setFlag(held, 2, { kind: "int" }).setFlag(total, 4, { kind: "int" });
    game.setHeld("Item_Bomb", 7);
    game.saveGame(0);
    await game.frames(2);
    game.setSetting("go", "rule");
    await game.frames(2);
    game.setSetting("go", "grant");
    await game.frames(5);
    assert.deepEqual(game.grants.map((g) => [g.item, g.count, g.state]), [["Item_Bomb", 1, "given"]]);
    assert.deepEqual([game.flag(held), game.flag(total)], [4, 6], "two keys added");
    await game.frames(195);
    const windows = game.pickUpWindows.map((w) => w.item);
    await game.turnOff();
    await game.frames(5);
    assert.deepEqual([game.flag(held), game.flag(total)], [2, 4], "only the gift taken back");
    assert.deepEqual(game.grants.map((g) => g.state), ["queued"], "the journal returned the grant");
    assert.deepEqual(windows, [], "a dungeon item has no pickup window");
  }
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(r.tests.len(), 1, "{r:#?}");
    assert_eq!(r.tests[0].status, Status::Passed, "{r:#?}");
    // Read the thread's pouch while the mod is still off. Turning it on can replay the queued grant.
    assert_eq!(world::held("Item_Bomb"), 7);
}

/// `items.grant`'s queue per save slot: a grant made while slot 0 is played waits while slot 1 is, and is given once
/// slot 0 is loaded again; one made on a new game not saved yet takes the slot of the first save.
#[test]
fn a_grant_follows_the_save_slot_it_was_made_in() {
    let s = Scratch::new("grant-slot");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "state.read"], "multiplayer": "all",
  "settings": [{ "id": "key", "type": "text", "label": "Key" }] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { update } from "longshot/game";
import { grant, pending } from "longshot/items";
import log from "longshot/log";
import settings, { changed } from "longshot/settings";
changed.on(() => void grant("Item_Bomb", { key: settings.get("key") }));
let last = -1;
update.on(() => {
  const n = pending();
  if (n !== last) log.info(`pending ${n}`);
  last = n;
});"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "a grant waits for its slot": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    game.setState({ mode: "movie" });
    await game.frames(1);
    game.setSetting("key", "a");
    await game.frames(1);
    assert.deepEqual(game.grants.map((g) => [g.key, g.slot, g.state]), [["a", 0, "queued"]]);
    game.saveGame(1);
    game.loadSlot(1);
    await game.frames(3);
    assert.deepEqual(game.grants.map((g) => [g.key, g.slot, g.state]), [["a", 0, "queued"]], "not in slot 1");
    game.loadSlot(0);
    await game.frames(3);
    assert.deepEqual(game.grants.map((g) => [g.key, g.slot, g.state]), [["a", 0, "given"]], "given in slot 0");
    // (1 while slot 0 is played, 0 in slot 1, and still 0 in slot 0: it is given in the frame its slot is back)
    assert.deepEqual(game.logs.map((l) => l.text).filter((t) => t.startsWith("pending")),
      ["pending 0", "pending 1", "pending 0"]);
  },
  "a grant of no slot takes the first save's": async (game, assert) => {
    game.enterMap("test-field");
    game.setState({ mode: "movie" });
    await game.frames(1);
    game.setSetting("key", "b");
    await game.frames(1);
    assert.deepEqual(game.grants.map((g) => [g.key, g.slot]), [["b", null]]);
    game.saveGame(3);
    await game.frames(2);
    assert.deepEqual(game.grants.map((g) => [g.key, g.slot]), [["b", 3]]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    for t in &r.tests {
        assert!(!t.status.failed(), "{}: {}", t.name, t.message);
    }
    assert_eq!(r.tests.len(), 2, "{r:#?}");
}

/// A grant a mod's test makes itself is its mod's: given while the mod runs, its Promise settled, and in the mod's
/// queue. (The tests call as `tests:<id>`: the grant was queued for that id, which never runs, so it waited for ever,
/// never given, its Promise never settled.)
#[test]
fn a_grant_a_test_makes_is_given_as_its_mod_s() {
    let s = Scratch::new("grant-from-test");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "items.read"], "multiplayer": "all" }"#,
        ),
    );
    s.write("src/main.js", "export {};");
    s.write(
        "test/t.test.js",
        r#"import items from "longshot/items";
export default {
  "the test's grant is given": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    let result = null;
    items.grant("Item_Bomb", { key: "t" }).then((r) => { result = r; });
    assert.equal(items.pending(), 1, "the mod's pending grant");
    await game.frames(3);
    assert.deepEqual(game.grants.map((g) => [g.item, g.key, g.state]), [["Item_Bomb", "t", "given"]]);
    assert.equal(result, "given");
    assert.equal(items.pending(), 0);
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "the test's grant is given");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// Ammunition past its bag waits: the game's add of it is taken (its add site says added, its action finishes) and its
/// count does not move, so the grant waits for room and is given once there is some. Another item the game takes
/// with nothing moved is given, and ammunition with room for fewer is given what fits. (The grant settled `given`,
/// with `granted` fired, though Link got nothing; only a name the game's add never reached waited.)
#[test]
fn ammunition_past_its_bag_waits_for_room() {
    let s = Scratch::new("grant-past-the-bag");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/b", "name": "B", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "items.read"], "multiplayer": "all" }"#,
        ),
    );
    s.write("src/main.js", "export {};");
    s.write(
        "test/t.test.js",
        r#"import items from "longshot/items";
export default {
  "past the bag": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    const seen = [];
    items.granted.on((e) => seen.push(`${e.item} x${e.count}`));
    const got = {};
    const ask = (label, item, count) => void items.grant(item, { count }).then((r) => { got[label] = r; });
    const all = () => JSON.stringify({ got, seen, grants: game.grants, logs: game.hostLogs.map((l) => l.text) });
    // (a full bag of bombs: the game takes the add and adds nothing)
    game.setHeld("Item_Bomb", 7).setMost("Item_Bomb", 7);
    ask("bomb", "Item_Bomb", 1);
    // (past two of a full bag's retries)
    await game.frames(700);
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [["Item_Bomb", "queued"]], all());
    assert.equal(got.bomb, undefined, all());
    assert.deepEqual(seen, [], all());
    assert.equal(items.pending(), 1, all());
    assert.equal(items.held("Item_Bomb"), 7, all());
    assert.equal(game.hostLogs.filter((l) => l.text.includes("no room for 1 Item_Bomb")).length, 1, all());
    // (a bomb used: room for one)
    game.setHeld("Item_Bomb", 6);
    await game.frames(400);
    assert.equal(got.bomb, "given", all());
    assert.deepEqual(seen, ["Item_Bomb x1"], all());
    assert.equal(items.held("Item_Bomb"), 7, all());
    // (a second Boomerang: no ammunition, the game takes it as its own pickup, nothing to wait for)
    game.setHeld("Item_Boomerang", 1).setMost("Item_Boomerang", 1);
    ask("boomerang", "Item_Boomerang", 1);
    await game.frames(5);
    assert.equal(got.boomerang, "given", all());
    // (room for 2 of the 5 asked: what fits is added, and the grant is given)
    game.setHeld("Item_Bomb", 5);
    ask("five", "Item_Bomb", 5);
    await game.frames(5);
    assert.equal(got.five, "given", all());
    assert.deepEqual(seen.slice(-1), ["Item_Bomb x2"], all());
    assert.equal(items.held("Item_Bomb"), 7, all());
    assert.equal(items.pending(), 0, all());
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "past the bag");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A grant of ammunition at its most that a gift (`rules.rewards`) names is still given to the game's action: the gift
/// may give another item in its place, with room.
#[test]
fn full_ammunition_a_gift_names_is_still_given() {
    let s = Scratch::new("grant-full-gift");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/f", "name": "F", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "items.read", "state.write"], "multiplayer": "all",
  "claims": ["items.rewards"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { rewards } from "longshot/rules";
rewards.add({ where: { gives: "Item_Bomb" }, give: { item: "Item_Arrow_Normal", count: 5 } });"#,
    );
    s.write(
        "test/t.test.js",
        r#"import items from "longshot/items";
export default {
  "arrows for a bomb": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    game.setHeld("Item_Bomb", 7).setMost("Item_Bomb", 7);
    let got;
    void items.grant("Item_Bomb").then((r) => { got = r; });
    await game.frames(5);
    const all = JSON.stringify({ got, grants: game.grants, logs: game.hostLogs.map((l) => l.text) });
    assert.equal(got, "given", all);
    assert.equal(items.held("Item_Arrow_Normal"), 5, all);
    assert.equal(items.held("Item_Bomb"), 7, all);
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "arrows for a bomb");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A grant a gift gives ammunition in place of, with no room for that ammunition, waits for its room: the gift's add
/// is taken and adds none, as the grant's own would (Willow Woods' report: given, with nothing added).
#[test]
fn ammunition_a_gift_gives_waits_for_its_room() {
    let s = Scratch::new("grant-gift-past-the-bag");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/q", "name": "Q", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "items.read", "state.write"], "multiplayer": "all",
  "claims": ["items.rewards"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { rewards } from "longshot/rules";
rewards.add({ where: { gives: "Item_Bomb" }, give: { item: "Item_Arrow_Normal", count: 5 } });"#,
    );
    s.write(
        "test/t.test.js",
        r#"import items from "longshot/items";
export default {
  "arrows for a bomb, the quiver full": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const seen = [];
    items.granted.on((e) => seen.push(`${e.item} x${e.count}`));
    game.setHeld("Item_Arrow_Normal", 9).setMost("Item_Arrow_Normal", 9);
    let got;
    void items.grant("Item_Bomb").then((r) => { got = r; });
    const all = () => JSON.stringify({ got, seen, grants: game.grants, logs: game.hostLogs.map((l) => l.text) });
    // (past two of a full quiver's retries)
    await game.frames(700);
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [["Item_Bomb", "queued"]], all());
    assert.equal(got, undefined, all());
    assert.deepEqual(seen, [], all());
    assert.equal(items.held("Item_Arrow_Normal"), 9, all());
    assert.equal(game.hostLogs.filter((l) => l.text.includes("no room for Item_Arrow_Normal (given for 1 Item_Bomb)")).length, 1, all());
    // (two arrows shot: room for 2 of the gift's 5)
    game.setHeld("Item_Arrow_Normal", 7);
    await game.frames(400);
    assert.equal(got, "given", all());
    assert.deepEqual(seen, ["Item_Arrow_Normal x2"], all());
    assert.equal(items.held("Item_Arrow_Normal"), 9, all());
    assert.equal(items.held("Item_Bomb"), 0, all());
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "arrows for a bomb, the quiver full");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A grant whose gift is of its own item (a count) while another gift names another item, with no room: the gift the
/// game picks (the later of two with no map) gives the grant's own ammunition, so the grant waits for its room as it
/// would with no gift (it was given, with nothing added).
#[test]
fn a_gift_of_the_same_ammunition_waits_for_its_room() {
    let s = Scratch::new("grant-same-gift-past-the-bag");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/r", "name": "R", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "items.read", "state.write"], "multiplayer": "all",
  "claims": ["items.rewards"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { rewards } from "longshot/rules";
rewards.add({ where: { gives: "Item_Arrow_Normal" }, give: { item: "Item_DekuSeed", count: 5 } });
rewards.add({ where: { gives: "Item_Arrow_Normal" }, give: { item: "Item_Arrow_Normal", count: 10 } });"#,
    );
    s.write(
        "test/t.test.js",
        r#"import items from "longshot/items";
export default {
  "ten arrows for an arrow, the quiver full": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const seen = [];
    items.granted.on((e) => seen.push(`${e.item} x${e.count}`));
    game.setHeld("Item_Arrow_Normal", 9).setMost("Item_Arrow_Normal", 9);
    let got;
    void items.grant("Item_Arrow_Normal").then((r) => { got = r; });
    const all = () => JSON.stringify({ got, seen, grants: game.grants, logs: game.hostLogs.map((l) => l.text) });
    await game.frames(700);
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [["Item_Arrow_Normal", "queued"]], all());
    assert.equal(got, undefined, all());
    assert.deepEqual(seen, [], all());
    assert.equal(items.held("Item_Arrow_Normal"), 9, all());
    assert.equal(items.held("Item_DekuSeed"), 0, all());
    // (three arrows shot: room for 3 of the gift's 10)
    game.setHeld("Item_Arrow_Normal", 6);
    await game.frames(400);
    assert.equal(got, "given", all());
    assert.deepEqual(seen, ["Item_Arrow_Normal x3"], all());
    assert.equal(items.held("Item_Arrow_Normal"), 9, all());
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "ten arrows for an arrow, the quiver full");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// As above with the map's own gift of the grant's ammunition over a gift for every map of another item (BeanBot F6 on
/// #4072): the gift site picks the map's, whatever order they were added in, so the grant's own ammunition has no
/// room and the grant waits for it.
#[test]
fn a_maps_gift_of_the_same_ammunition_over_another_waits_for_its_room() {
    let s = Scratch::new("grant-map-gift-past-the-bag");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/r", "name": "R", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "items.read", "state.write"], "multiplayer": "all",
  "claims": ["items.rewards"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { rewards } from "longshot/rules";
rewards.add({ where: { gives: "Item_Arrow_Normal", map: "KokiriForest_Child" }, give: { item: "Item_Arrow_Normal", count: 10 } });
rewards.add({ where: { gives: "Item_Arrow_Normal" }, give: { item: "Item_DekuSeed", count: 5 } });"#,
    );
    s.write(
        "test/t.test.js",
        r#"import items from "longshot/items";
export default {
  "the map's gift of arrows, the quiver full": async (game, assert) => {
    game.enterMap("KokiriForest_Child");
    await game.frames(2);
    const seen = [];
    items.granted.on((e) => seen.push(`${e.item} x${e.count}`));
    game.setHeld("Item_Arrow_Normal", 9).setMost("Item_Arrow_Normal", 9);
    let got;
    void items.grant("Item_Arrow_Normal").then((r) => { got = r; });
    const all = () => JSON.stringify({ got, seen, grants: game.grants, logs: game.hostLogs.map((l) => l.text) });
    await game.frames(700);
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [["Item_Arrow_Normal", "queued"]], all());
    assert.equal(got, undefined, all());
    assert.deepEqual(seen, [], all());
    assert.equal(items.held("Item_DekuSeed"), 0, all());
    // (three arrows shot: room for 3 of the map gift's 10)
    game.setHeld("Item_Arrow_Normal", 6);
    await game.frames(400);
    assert.equal(got, "given", all());
    assert.deepEqual(seen, ["Item_Arrow_Normal x3"], all());
    assert.equal(items.held("Item_Arrow_Normal"), 9, all());
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "the map's gift of arrows, the quiver full");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A grant of a name the game has no pouch content of, which a gift gives ammunition in place of, with no room for
/// that ammunition: it waits for its room, as no table is asked of the ammunition that had no room, nor of the grant's
/// name (which has no row: dropped).
#[test]
fn a_gift_of_ammunition_for_a_name_with_no_row_waits_for_its_room() {
    let s = Scratch::new("grant-gift-no-row-past-the-bag");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant", "items.read", "state.write"], "multiplayer": "all",
  "claims": ["items.rewards"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { rewards } from "longshot/rules";
rewards.add({ where: { gives: "Item_ApToken" }, give: { item: "Item_Arrow_Normal", count: 5 } });"#,
    );
    s.write(
        "test/t.test.js",
        r#"import items from "longshot/items";
export default {
  "arrows for a token, the quiver full": async (game, assert) => {
    // (the game's pouch contents: arrows; no token)
    game.contentData({ tables: { PouchActorInfo: [{ __RowId: "Item_Arrow_Normal" }] } });
    await game.start();
    game.enterMap("test-field");
    await game.frames(2);
    const seen = [];
    items.granted.on((e) => seen.push(`${e.item} x${e.count}`));
    game.setHeld("Item_Arrow_Normal", 9).setMost("Item_Arrow_Normal", 9);
    let got;
    void items.grant("Item_ApToken").then((r) => { got = r; });
    const all = () => JSON.stringify({ got, seen, grants: game.grants, logs: game.hostLogs.map((l) => l.text) });
    await game.frames(700);
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [["Item_ApToken", "queued"]], all());
    assert.equal(got, undefined, all());
    assert.deepEqual(seen, [], all());
    assert.ok(!game.hostLogs.some((l) => l.text.includes("no pouch content named Item_ApToken")), all());
    const room = "no room for Item_Arrow_Normal (given for 1 Item_ApToken)";
    assert.equal(game.hostLogs.filter((l) => l.text.includes(room)).length, 1, all());
    // (two arrows shot: room for 2 of the gift's 5)
    game.setHeld("Item_Arrow_Normal", 7);
    await game.frames(400);
    assert.equal(got, "given", all());
    assert.deepEqual(seen, ["Item_Arrow_Normal x2"], all());
    assert.equal(items.held("Item_Arrow_Normal"), 9, all());
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "arrows for a token, the quiver full");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// The setup API's `game.give` gives its item though the mod lacks `items.grant`: the runner's setup holds it, and its
/// grant is given while the mod's tests run. (Its setup held `items.grant` only for the call that queued the grant, so
/// the frame's give never counted the mod: the grant waited for ever, never given, its Promise never settled.)
#[test]
fn game_give_is_given_though_the_mod_lacks_items_grant() {
    let s = Scratch::new("give-without-grant");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/n", "name": "N", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": [], "multiplayer": "all" }"#,
        ),
    );
    s.write("src/main.js", "export {};");
    s.write(
        "test/t.test.js",
        r#"export default {
  "game.give's item is given": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    let result = null;
    game.give("Item_Bomb", 2).then((r) => { result = r; });
    await game.frames(3);
    assert.deepEqual(game.grants.map((g) => [g.item, g.count, g.state]), [["Item_Bomb", 2, "given"]]);
    assert.equal(result, "given");
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "game.give's item is given");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// The setup API's grant is given though the mod lacks `items.grant`, but no other grant of the mod's is: one the mod
/// queued before its `items.grant` was taken back stays queued. (Every queued grant of the mod's was given while its
/// tests ran.)
#[test]
fn game_give_gives_its_own_grant_alone() {
    let s = Scratch::new("give-own-alone");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/o", "name": "O", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.grant"], "multiplayer": "all",
  "settings": [{ "id": "key", "type": "text", "label": "Key" }] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { grant } from "longshot/items";
import settings, { changed } from "longshot/settings";
changed.on(() => void grant("Item_Arrow", { key: settings.get("key") }));"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "game.give's alone": async (game, assert) => {
    game.enterMap("test-field");
    game.setState({ mode: "movie" });
    await game.frames(1);
    game.setSetting("key", "old");
    await game.frames(1);
    game.revoke("items.grant");
    await game.frames(1);
    let result = null;
    game.give("Item_Bomb").then((r) => { result = r; });
    game.setState({ mode: "play" });
    await game.frames(4);
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [["Item_Arrow", "queued"], ["Item_Bomb", "given"]]);
    assert.equal(result, "given");
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "game.give's alone");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A test run whose files throw as they load leaves no runner behind: its setup's grants reach nothing after, and a
/// grant its files made as they loaded goes with it (as when a run ends), never given. (The mod runs first, holding
/// `items.grant`, as in the game, where a mod's tests start once it runs.)
#[test]
fn a_runner_that_did_not_start_is_gone() {
    let s = a_mod(
        "runner-fails",
        "export {};",
        r#"import items from "longshot/items";
items.grant("Item_Bomb", { key: "at-load" });
throw new Error("at load");"#,
    );
    let text =
        api::manifest::file::read(s.path(), usize::MAX).expect("read").expect("a mod.toml").json().expect("json");
    let manifest = Arc::new(api::manifest::parse(&text, api::manifest::Reader::Player).expect("a manifest"));
    let _one = ONE_GAME.lock().unwrap_or_else(PoisonError::into_inner);
    let root = std::fs::canonicalize(s.path()).expect("the folder");
    let mut session = session::Session::new(&root, manifest);
    let grants = api::perms::Grants::from_names(["items.grant"]);
    session.services_mut().perms.get_mut().started("local/t", grants);
    let r = session.run(find_tests(s.path()), None, 0, &mut |_| {});
    let why = r.expect_err("the runner failed to start");
    assert!(why.contains("at load"), "its files threw, after their grant: {why}");
    assert_eq!(session.services().grants_of("local/t"), [], "the failed run's grant is gone");
    let perms = session.services().perms.borrow();
    assert!(!perms.delivers("tests:local/t", api::bindings::Permission::ItemsGrant), "no runner left");
}

/// A Promise of `game.give`'s is the runner's: the mod turned off and on again before it is given, it is still
/// settled. (The mod's stop let go of every Promise of its queue's, the runner's too.)
#[test]
fn game_give_s_promise_outlives_the_mod_s_stop() {
    let s = a_mod(
        "give-turn-off",
        "export {};",
        r#"export default {
  "settled after a restart": async (game, assert) => {
    game.enterMap("test-field");
    game.setState({ mode: "movie" });
    await game.frames(1);
    let result = null;
    game.give("Item_Bomb").then((r) => { result = r; });
    await game.turnOff();
    await game.turnOn();
    game.setState({ mode: "play" });
    await game.frames(4);
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [["Item_Bomb", "given"]]);
    assert.equal(result, "given");
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "settled after a restart");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A test's `game.give(":id")` names an item of its mod's content, as the mod's own `items.grant(":id")` does.
#[test]
fn game_give_takes_the_mod_s_own_item() {
    let s = a_mod(
        "give-own-item",
        "export {};",
        r#"export default {
  "its own item": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(game.content.error, null);
    const result = await game.give(":Seven");
    assert.equal(result, "given");
    assert.deepEqual(game.grants.map((g) => [g.item, g.state]), [[game.content.names.Seven, "given"]]);
  },
};"#,
    );
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            &MANIFEST
                .replace("\"state.read\", \"ui.hud\"", "\"content.add\"")
                .replace("\"settings\":", "\"content\": \"src/content.js\", \"multiplayer\": \"all\", \"settings\":"),
        ),
    );
    s.write("src/content.js", r#"import { item } from "longshot/content"; item({ id: "Seven", from: "Item_Test" });"#);
    let r = run_dir(&s, None);
    let t = status_of(&r, "its own item");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A content module reads the mod's settings, as in the game (`settings.get` in it is no ContextError), and its stage
/// runs at a game's start: a later start (`game.fresh()`) runs it again when a setting marked `restart` changed, and
/// keeps what it declared otherwise (docs/modding/content.md: what it declares is kept by its files and its restart
/// settings), a setting it reads that is not marked restart too. As the game's loader: a setting the test gives before
/// the start is the player's stored value; at a new game's start a save's setting and a run's have their defaults; a
/// module that threw, or a start without a permission the mod requires, keeps nothing (the next game's start runs it
/// again, and its declarations are gone from the mod's names); a start in the same game (turnOff, turnOn) does not.
#[test]
fn the_content_module_reads_its_settings_and_runs_again_when_a_restart_setting_changed() {
    let s = a_mod(
        "content-settings",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import log from "longshot/log";
import settings from "longshot/settings";
let n = 0;
update.on(() => {
  if (++n === 1) {
    log.info(`heart_protection ${settings.get("system/cheats:heart_protection")}`);
    log.info(`movement_speed ${settings.get("system/cheats:movement_speed")}`);
  }
  if (n !== 2) return;
  // (an own id the mod declared reads its game name's row, none here; one it did not is read as it is written)
  read.row("ActorInfo", ":Seed1").then((row) => log.info(row === null ? "Seed1 declared" : "Seed1 not declared"), () => {});
});"#,
        r#"const ids = (game) => Object.keys(game.content.names).sort().join(",");
const said = (game, text) => game.logs.some((l) => l.text === text);
export default {
  "content reads settings": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(game.content.error, null);
    assert.equal(ids(game), "Mode1,Pick1,Seed1,Warn1");
    game.setSetting("seed", 3);
    game.setSetting("warn_at", 5);
    await game.frames(1);
    assert.equal(ids(game), "Mode1,Pick1,Seed1,Warn1", "the stage runs at the game's start only");
    game.fresh().enterMap("test-field");
    await game.frames(1);
    assert.equal(game.content.error, null);
    assert.equal(ids(game), "Mode1,Pick1,Seed3,Warn5", "a restart setting changed: the module ran again");
    game.setSetting("warn_at", 7);
    await game.frames(1);
    game.fresh().enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Mode1,Pick1,Seed3,Warn5", "no restart setting changed: what it declared is kept");
  },
  "a setting given before the start": async (game, assert) => {
    game.setSetting("seed", 2);
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(game.content.error, null);
    assert.equal(ids(game), "Mode1,Pick1,Seed2,Warn1", "the player's stored value, read at the stage");
    assert.equal(game.setting("seed"), 2);
  },
  "a new game's start: a save's setting and a run's at their defaults": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    game.setSetting("pick", 4);
    game.setSetting("mode", 6);
    game.setSetting("seed", 3);
    await game.frames(1);
    assert.equal(game.setting("pick"), 4, "set in play");
    game.fresh().enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Mode1,Pick1,Seed3,Warn1", "the module ran again, at the title: no save open, a new run");
  },
  "a module that threw keeps nothing, and runs again at the next game's start": async (game, assert) => {
    game.contentData({ tables: { ActorInfo: [{ __RowId: ":Seed1" }] } });
    game.enterMap("test-field");
    await game.frames(3);
    assert.ok(said(game, "Seed1 declared"), JSON.stringify(game.logs.map((l) => l.text)));
    game.setSetting("seed", 3);
    game.setSetting("warn_at", 9);
    game.fresh().enterMap("test-field");
    await game.frames(3);
    assert.match(game.content.error, /no warn 9/);
    assert.ok(said(game, "Seed1 not declared"), "its earlier declarations are gone");
    game.setSetting("warn_at", 2);
    game.fresh().enterMap("test-field");
    await game.frames(1);
    assert.equal(game.content.error, null, "a setting not marked restart changed: the module that threw ran again");
    assert.equal(ids(game), "Mode1,Pick1,Seed3,Warn2");
  },
  "a required permission revoked: no content; granted again: it runs": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Mode1,Pick1,Seed1,Warn1");
    game.fresh().revoke("content.read").enterMap("test-field");
    await game.frames(1);
    assert.match(game.content.error ?? "", /content\.read/, "it waits for the grant, its module not run");
    game.fresh().enterMap("test-field");
    await game.frames(1);
    assert.equal(game.content.error, null);
    assert.equal(ids(game), "Mode1,Pick1,Seed1,Warn1");
  },
  "a system mod's run setting given before the start is kept at the new game's start": async (game, assert) => {
    const cheats = game.systemMod("cheats");
    cheats.setSetting("heart_protection", true);
    game.enterMap("test-field");
    await game.frames(2);
    assert.ok(said(game, "heart_protection true"), "the first start");
    game.fresh().enterMap("test-field");
    cheats.setSetting("heart_protection", true);
    await game.frames(2);
    assert.ok(said(game, "heart_protection true"), "after fresh()");
  },
  "a system mod's setting given before the start reads as given (cheats' movement_speed)": async (game, assert) => {
    game.systemMod("cheats").setSetting("movement_speed", 2);
    game.enterMap("test-field");
    await game.frames(2);
    assert.ok(said(game, "movement_speed 2"), JSON.stringify(game.logs.map((l) => l.text)));
  },
  "started switched off and turned on: a system mod's run setting given before the start is kept": async (game, assert) => {
    game.systemMod("cheats").setSetting("movement_speed", 2);
    game.switches["local/t"] = false;
    game.enterMap("test-field");
    await game.frames(1);
    await game.turnOn();
    await game.frames(2);
    assert.ok(said(game, "movement_speed 2"), JSON.stringify(game.logs.map((l) => l.text)));
  },
  "a setting given after fresh() is refused at once when it is no setting or not one of its values": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    game.fresh().enterMap("test-field");
    assert.throws(() => game.setSetting("no_such", 1), /not one of/, "the mod's, no such setting");
    assert.throws(() => game.setSetting("seed", "five"), /not one of/, "the mod's, not one of its values");
    const cheats = game.systemMod("cheats");
    assert.throws(() => cheats.setSetting("movement_speed", "fast"), /not one of/, "a system mod's");
    cheats.setSetting("movement_speed", 2);
    await game.frames(2);
    assert.ok(said(game, "movement_speed 2"), "a good one is still set at the new game's start");
  },
  "turned off and on in the same game: the stage is not run again": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    await game.turnOff();
    game.setSetting("seed", 5);
    await game.turnOn();
    await game.frames(1);
    assert.equal(ids(game), "Mode1,Pick1,Seed1,Warn1", "the game's start only: a restart setting waits for it");
    game.fresh().enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Mode1,Pick1,Seed5,Warn1");
  },
};"#,
    );
    let manifest = r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "content": "src/content.js", "multiplayer": "all",
  "permissions": ["state.read", "content.add", "content.read", "settings.read"], "dependencies": ["system/cheats"],
  "reads": ["system/cheats:heart_protection", "system/cheats:movement_speed"],
  "settings": [
    { "id": "warn_at", "type": "slider", "label": "Warn at", "min": 1, "max": 10, "step": 1, "default": 1 },
    { "id": "seed", "type": "slider", "label": "Seed", "min": 1, "max": 10, "step": 1, "default": 1, "restart": true },
    { "id": "pick", "type": "slider", "label": "Pick", "min": 1, "max": 10, "step": 1, "default": 1, "scope": "save" },
    { "id": "mode", "type": "slider", "label": "Mode", "min": 1, "max": 10, "step": 1, "default": 1, "store": "run" }
  ] }"#;
    s.write("mod.toml", crate::testing::toml_of(manifest));
    s.write(
        "src/content.js",
        r#"import { item } from "longshot/content";
import settings from "longshot/settings";
if (settings.get("warn_at") === 9) throw new Error("no warn 9");
for (const k of ["seed", "warn_at", "pick", "mode"]) {
  const name = k === "warn_at" ? "Warn" : k[0].toUpperCase() + k.slice(1);
  item({ id: `${name}${settings.get(k)}`, from: "Item_Test" });
}"#,
    );
    let r = run_dir(&s, None);
    let failed: Vec<String> =
        r.tests.iter().filter(|t| t.status != Status::Passed).map(|t| format!("{}: {}", t.name, t.message)).collect();
    assert_eq!(r.tests.len(), 10, "{r:#?}");
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The settings a test gives the system mods before the start are the player's stored values, as the profile's are:
/// each is kept whatever locks its row as the game starts (audio's Mute in background, locked while gameplay's Pause in
/// background is on), as the player's own Mods tab change is refused only while the row shows locked.
#[test]
fn a_system_mods_setting_given_before_the_start_is_kept_though_its_row_locks_as_the_game_starts() {
    let s = a_mod(
        "start-settings-locked",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import settings from "longshot/settings";
let n = 0;
update.on(() => {
  if (++n === 1) log.info(`mute ${settings.get("system/audio:mute_in_background")}`);
});"#,
        r#"export default {
  "both given before the first start": async (game, assert) => {
    game.systemMod("gameplay").setSetting("pause_in_background", true);
    game.systemMod("audio").setSetting("mute_in_background", true);
    game.enterMap("test-field");
    await game.frames(2);
    assert.ok(game.logs.some((l) => l.text === "mute true"), JSON.stringify(game.logs.map((l) => l.text)));
  },
  "given before a new game's start, the lock's setting kept from the last": async (game, assert) => {
    game.systemMod("gameplay").setSetting("pause_in_background", true);
    game.enterMap("test-field");
    await game.frames(2);
    game.fresh().enterMap("test-field");
    game.systemMod("audio").setSetting("mute_in_background", true);
    await game.frames(2);
    assert.ok(game.logs.some((l) => l.text === "mute true"), JSON.stringify(game.logs.map((l) => l.text)));
  },
};"#,
    );
    let manifest = r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "settings.read"],
  "dependencies": ["system/gameplay", "system/audio"], "reads": ["system/audio:mute_in_background"] }"#;
    s.write("mod.toml", crate::testing::toml_of(manifest));
    let r = run_dir(&s, None);
    let failed: Vec<String> =
        r.tests.iter().filter(|t| t.status != Status::Passed).map(|t| format!("{}: {}", t.name, t.message)).collect();
    assert_eq!(r.tests.len(), 2, "{r:#?}");
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// `content.read` answers with the content stage's layers over the test's `contentData`, as the game reads the files
/// the mods' layers serve (docs/modding/content.md, "Testing in the fake game"): a placement `change()`d, a new actor's
/// rows and components (its copied actor's, changed), a changed game actor's own rows and components.
#[test]
fn content_reads_see_the_content_stage_s_changes_rows_and_components() {
    let s = a_mod(
        "content-layers",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import log from "longshot/log";
let n = 0;
update.on(async () => {
  if (++n !== 2) return;
  const places = await read.placements("Map_A", { param: "Drop__DropActor" });
  const said = (ps) => ps.map((p) => [p.id.slice(-2), p.actor, p.params.Drop__DropActor].join(" ")).join(", ");
  log.info(`read places ${said(places)}`);
  log.info(`read pots ${said(await read.placements("Map_A", { actor: "Obj_Pot" }))}`);
  const others = (await read.placements("Map_A")).filter((p) => ["c2", "c3"].includes(p.id.slice(-2)));
  log.info(`read others ${JSON.stringify(others.map((p) => ({ id: p.id.slice(-2), actor: p.actor, params: p.params })))}`);
  const reads = {
    redLife: read.component(":Red", "Life"),
    redInfo: read.row("ActorInfo", ":Red"),
    redGame: read.row("GameActorInfo", ":Red"),
    keeseLife: read.component("Enemy_Keese", "LifeRef"),
    keeseInfo: read.row("ActorInfo", "Enemy_Keese"),
    octorokLife: read.component("Enemy_Octorok", "Life"),
    octorokInfo: read.row("ActorInfo", "Enemy_Octorok"),
    halfLife: read.component(":Half", "Life"),
    badLife: read.component(":Bad", "Life"),
    goneLife: read.component(":Gone", "Life"),
    blueInfo: read.row("ActorInfo", ":Blue"),
    batInfo: read.row("ActorInfo", ":Bat"),
    deepInfo: read.row("ActorInfo", ":Deep"),
    slashLife: read.component(":Slash", "Life"),
    fracLife: read.component(":Frac", "Life"),
    clampLife: read.component(":Clamp", "Life"),
    zoraLife: read.component("Enemy_Zora", "Life"),
    zedLife: read.component(":Zed", "Life"),
    lendLife: read.component(":Lend", "Life"),
    dropLife: read.component(":Drop", "Life"),
    emptyLife: read.component(":Empty", "Life"),
    escLife: read.component(":Esc", "Life"),
    oddLife: read.component("Enemy_Odd", "LifeRef"),
    oddFlag: read.component("Enemy_Odd", "Flag"),
    twinRef: read.component("Enemy_Twin", "LifeRef"),
    twinLife: read.component("Enemy_Twin", "Life"),
  };
  for (const [k, p] of Object.entries(reads)) log.info(`read ${k} ${JSON.stringify(await p)}`);
  log.info("read done");
});"#,
        r#"const FILE = "Banc/TestMap/Map_A_Dynamic.bcett.byml.zs";
const OTHER = "Banc/TestMap/Map_A_Static.bcett.byml.zs";
export default {
  "layered reads": async (game, assert) => {
    game.contentData({
      tables: {
        ActorInfo: [
          { __RowId: "Enemy_Octorok", ActorName: "Enemy_Octorok", Speed: 1, Weight: 3 },
          { __RowId: "Enemy_Keese", Speed: 2 },
        ],
        GameActorInfo: [{ __RowId: "Enemy_Octorok", Anims: [{ Frame: 1 }, { Frame: 9 }] }],
      },
      components: {
        Enemy_Octorok: { LifeRef: { LifeParameters: { MaxLife: 4, Regen: 0, Kind: "strong" } } },
        Enemy_Keese: { LifeRef: { LifeParameters: { MaxLife: 1 } } },
        Enemy_Big: { LifeRef: { LifeParameters: { MaxLife: 2000000000 } } },
        Enemy_Zora: { LifeRef: { LifeParameters: { MaxLife: 3 } } },
        Enemy_Tilde: { LifeRef: { LifeParameters: { "A/B": 1, "C~D": 2 } } },
        Enemy_Odd: { LifeRef: { LifeParameters: { MaxLife: 7 } }, Flag: 3 },
        Enemy_Twin: { Life: 3, LifeRef: { LifeParameters: { MaxLife: 8 } } },
      },
      placements: { Map_A: [
        { id: "00000000000000a1", actor: "Obj_Chest", file: FILE, params: { Drop__DropActor: "Item_One" } },
        { id: "00000000000000b1", actor: "Obj_Chest", file: FILE, params: { Drop__DropActor: "Item_Two" } },
        { id: "00000000000000a1", actor: "Obj_Chest", file: OTHER, params: { Drop__DropActor: "Item_Three" } },
        { id: "00000000000000c2", actor: "Obj_Grass", file: FILE, params: { Scale: 0.123456789, Big: 2 ** 40 } },
        { id: "00000000000000c3", actor: "Obj_Rock", file: FILE },
      ] },
    });
    game.enterMap("test-field");
    await game.waitFor(() => game.logs.some((l) => l.text === "read done"), 60);
    assert.equal(game.content.error, null);
    const red = game.content.names.Red;
    const line = (k) => game.logs.find((l) => l.text.startsWith(`read ${k} `)).text.slice(`read ${k} `.length);
    const said = (k) => JSON.parse(line(k));
    assert.equal(line("places"), "a1 Obj_Pot Item_Two, b1 Obj_Chest Item_Two, a1 Obj_Chest Item_Three",
      "change(): its actor and parameter, in its file only; a number set into a text parameter refused, as the game");
    assert.equal(line("pots"), "a1 Obj_Pot Item_Two", "the actor filter reads the changed actor");
    assert.deepEqual(said("redLife"), { LifeParameters: { MaxLife: 12, Regen: 0, Kind: "strong" } },
      "a new actor's component: its copy's, changed");
    assert.deepEqual(said("redInfo"), { __RowId: red, ActorName: red, Speed: 7, Weight: 6 },
      "a new actor's row: its copy's, its ActorName its own, set (a relative value changes the copy's number)");
    assert.deepEqual(said("redGame"), { __RowId: red, Anims: [{ Frame: 1 }, { Frame: 3 }] }, "a path into the row");
    assert.deepEqual(said("keeseLife"), { LifeParameters: { MaxLife: 2 } }, "a changed game actor's component, $mul");
    assert.deepEqual(said("keeseInfo"), { __RowId: "Enemy_Keese", Speed: 5 }, "a changed game actor's row");
    assert.deepEqual(said("octorokLife"), { LifeParameters: { MaxLife: 4, Regen: 0, Kind: "strong" } }, "the copied actor: as it was");
    assert.deepEqual(said("octorokInfo"), { __RowId: "Enemy_Octorok", ActorName: "Enemy_Octorok", Speed: 1, Weight: 3 });
    assert.equal(line("halfLife"), '{"LifeParameters":{"Kind":"strong","MaxLife":6,"Regen":0}}',
      "$mul on a whole number: 5.5 rounded away from zero, a whole number still");
    assert.equal(said("badLife"), null, "$mul on a text refuses the op, and the actor's pack is not made");
    assert.equal(said("goneLife"), null, "$add where there is nothing refuses the pack too");
    assert.equal(said("blueInfo"), null, "a row copied from a row the table lacks is not added");
    assert.deepEqual(said("batInfo"), { __RowId: game.content.names.Bat, Speed: 5, Weight: 1 },
      "a row copied from one changed before it: as the table is at that point of the patch");
    assert.equal(said("deepInfo"), null, "a copied row whose override goes through a number is not added");
    assert.deepEqual(said("slashLife"), { LifeParameters: { Kind: "strong", MaxLife: 9, Regen: 0 } }, "a path's leading /");
    assert.equal(said("fracLife"), null, "a fraction set into a whole number refuses the pack");
    assert.deepEqual(said("clampLife"), { LifeParameters: { MaxLife: 2147483647 } }, "$mul clamped to an int's range");
    assert.deepEqual(said("zoraLife"), { LifeParameters: { MaxLife: 30 } });
    assert.deepEqual(said("zedLife"), { LifeParameters: { MaxLife: 3 } },
      "a pack made before its donor's change (its spec's file first) copies the donor as it was");
    assert.equal(said("lendLife"), null, "a component added from an actor that lacks it refuses the whole pack");
    assert.equal(said("dropLife"), null, "a reference removed that the actor lacks refuses the whole pack");
    assert.equal(said("emptyLife"), null, "a component line without its patch refuses the pack");
    assert.deepEqual(said("escLife"), { LifeParameters: { "A/B": 5, "C~D": 6 } }, "a path's ~1 and ~0 are / and ~");
    assert.deepEqual(said("oddLife"), { LifeParameters: { MaxLife: 7 } }, "a fixture actor with a component no pack holds");
    assert.equal(said("oddFlag"), 3, "that component as the test gave it");
    assert.deepEqual(said("twinRef"), { LifeParameters: { MaxLife: 8 } }, "a component by its exact key first");
    assert.equal(said("twinLife"), 3, "and the other of the same stem by its own");
    assert.deepEqual(said("others"), [
      { id: "c2", actor: "Obj_Grass", params: { Scale: 0.123456789, Big: 2 ** 40 } },
      { id: "c3", actor: "Obj_Rock" },
    ], "placements of the changed file that no change names: as the test gave them");
  },
};"#,
    );
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            &MANIFEST
                .replace("\"ui.hud\"", "\"content.add\", \"content.read\"")
                .replace("\"settings\":", "\"content\": \"src/content.js\", \"multiplayer\": \"all\", \"settings\":"),
        ),
    );
    s.write(
        "src/content.js",
        r#"import { actor, change, changeActor } from "longshot/content";
const FILE = "Banc/TestMap/Map_A_Dynamic.bcett.byml.zs";
actor({ id: "Red", from: "Enemy_Octorok", components: { Life: { "LifeParameters/MaxLife": 12 } },
  rows: { ActorInfo: { Speed: 7, Weight: { $mul: 2 } }, GameActorInfo: { "Anims/1/Frame": 3 } } });
actor({ id: "Half", from: "Enemy_Octorok", components: { Life: { "LifeParameters/MaxLife": { $mul: 1.375 } } } });
actor({ id: "Bad", from: "Enemy_Octorok", components: { Life: { "LifeParameters/Kind": { $mul: 2 } } } });
actor({ id: "Gone", from: "Enemy_Octorok", components: { Life: { "LifeParameters/Gone": { $add: 1 } } } });
actor({ id: "Blue", from: "Enemy_Missing", rows: { ActorInfo: { Speed: 1 } } });
changeActor({ actor: "Enemy_Keese", components: { Life: { "LifeParameters/MaxLife": { $mul: 2 } } },
  rows: { ActorInfo: { Speed: 5, __RowId: "Other" } } });
change({ file: FILE, placement: "00000000000000a1", actor: "Obj_Pot", params: { Drop__DropActor: "Item_Two" } });
change({ file: FILE, placement: "00000000000000b1", params: { Drop__DropActor: 1 } });
actor({ id: "Bat", from: "Enemy_Keese", rows: { ActorInfo: { Weight: 1 } } });
actor({ id: "Deep", from: "Enemy_Octorok", rows: { ActorInfo: { "Speed/x": 1 } } });
actor({ id: "Slash", from: "Enemy_Octorok", components: { Life: { "/LifeParameters/MaxLife": 9 } } });
actor({ id: "Frac", from: "Enemy_Octorok", components: { Life: { "LifeParameters/MaxLife": 2.5 } } });
actor({ id: "Clamp", from: "Enemy_Big", components: { Life: { "LifeParameters/MaxLife": { $mul: 2 } } } });
changeActor({ actor: "Enemy_Zora", components: { Life: { "LifeParameters/MaxLife": 30 } } });
actor({ id: "Zed", from: "Enemy_Zora" });
actor({ id: "Lend", from: "Enemy_Octorok", add: [{ ref: "WingRef", from: "Enemy_Keese" }] });
actor({ id: "Drop", from: "Enemy_Octorok", remove: ["WingRef"] });
actor({ id: "Empty", from: "Enemy_Octorok", components: { Life: {} } });
actor({ id: "Esc", from: "Enemy_Tilde", components: { Life: { "LifeParameters/A~1B": 5, "LifeParameters/C~0D": 6 } } });"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "layered reads");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// The content module's sync reads (`read.rowSync`, `placementsSync`, `mapParamSync`, `mapPagesSync`) answer at the
/// call from the test's `contentData`, as its entry's reads do, and the module declares from them; in the mod's own
/// script they are a ContextError (docs/modding/content.md, "Reading the game's data").
#[test]
fn the_content_modules_sync_reads_answer_from_the_tests_data() {
    let s = a_mod(
        "content-sync",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import log from "longshot/log";
let n = 0;
update.on(() => {
  if (++n !== 1) return;
  try { read.rowSync("ActorInfo", "Enemy_Octorok"); log.info("entry read"); } catch (e) { log.info(`entry ${e.name}`); }
});"#,
        r#"export default {
  "sync reads": async (game, assert) => {
    game.contentData({
      tables: { ActorInfo: [{ __RowId: "Enemy_Octorok", Speed: 4 }] },
      placements: { Map_A: [
        { id: "00000000000000a1", actor: "Obj_Chest", params: { Drop__DropActor: "Item_One" } },
        { id: "00000000000000b1", actor: "Obj_Rock" },
      ] },
      mapParams: { Map_A: { TBox: [{ InstanceID: "00000000000000a1" }] }, Map_A_MQ: {} },
    });
    game.enterMap("test-field");
    await game.frames(2);
    assert.equal(game.content.error, null);
    assert.equal(Object.keys(game.content.names).sort().join(","), "Drops1,NoRow,Page1,Pages2MQ,Speed4");
    assert.ok(game.logs.some((l) => l.text === "entry ContextError"), JSON.stringify(game.logs.map((l) => l.text)));
  },
};"#,
    );
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            &MANIFEST
                .replace("\"ui.hud\"", "\"content.add\", \"content.read\"")
                .replace("\"settings\":", "\"content\": \"src/content.js\", \"multiplayer\": \"all\", \"settings\":"),
        ),
    );
    s.write(
        "src/content.js",
        r#"import { item, read } from "longshot/content";
const row = read.rowSync("ActorInfo", "Enemy_Octorok");
item({ id: `Speed${row.Speed}`, from: "Item_Test" });
const drops = read.placementsSync("Map_A", { param: "Drop__DropActor" }) ?? [];
item({ id: `Drops${drops.length}`, from: "Item_Test" });
const page = read.mapParamSync("Map_A");
item({ id: page === null ? "NoPage" : `Page${page.TBox.length}`, from: "Item_Test" });
const pages = read.mapPagesSync();
item({ id: `Pages${pages.length}${pages[1].file.startsWith("AoC1/") ? "MQ" : ""}`, from: "Item_Test" });
if (read.rowSync("ActorInfo", "Enemy_None") === null) item({ id: "NoRow", from: "Item_Test" });"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "sync reads");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A map's frame is the test's `mapFrames` (an area's floors none; a floor's height null, its places and rooms none,
/// unless the test gives them), and the pictures it, a dungeon's floors and
/// `mapIcons` name are shown as the game's would be (made up, the map picture of its frame's proportions); a picture or
/// an icon the test's data has not fails.
#[test]
fn a_maps_frame_picture_and_icons_come_from_the_tests_data() {
    let s = a_mod(
        "map-frame",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import { Box, Icon, Image, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
import log from "longshot/log";
let n = 0;
update.on(async () => {
  if (++n !== 2) return;
  const f = await read.mapFrame("Meadow_Child");
  log.info(`frame ${JSON.stringify(f)} ${JSON.stringify(await read.mapFrame("Nowhere"))}`);
  const cave = await read.mapFrame("Cave");
  // (three lines: one would pass a log line's length)
  const { drawn, floors, ...rest } = cave;
  log.info(`drawn ${JSON.stringify(drawn)}`);
  log.info(`floors ${JSON.stringify(floors)}`);
  log.info(`cave ${JSON.stringify(rest)}`);
  mount(jsx(Box, { children: [
    jsx(Image, { map: f.picture, style: { size: { width: 200, height: 100 } } }),
    jsx(Image, { map: cave.floors[1].back }),
    jsx(Image, { map: "Other_00" }),
    jsx(Icon, { mapIcon: "MapIconChest_00" }),
    jsx(Icon, { mapIcon: "MapIconChest_01", mapIconFrame: "MapIconChest_00" }),
    jsx(Icon, { mapIcon: "MapIconChest_00", grey: true }),
    jsx(Icon, { mapIcon: "MapIconNone_00" }),
  ] }), { surface: "hud", region: "top-left" });
});"#,
        r#"export default {
  "frames and pictures": async (game, assert) => {
    const frame = { location: "Meadow", picture: "Meadow_Child_00", left: -100, right: 100, top: -50, bottom: 50 };
    const b1 = { name: "B1", back: "Cave_B1_Back", main: "Cave_B1_Main", y: 80, places: ["0000000000000010"], rooms: [2] };
    const floors = [{ name: "1F", back: "Cave_1F_Back", main: null }, b1];
    const cave = { location: "Cave", picture: null, left: 0, right: 30, top: 0, bottom: 10, floors,
      drawn: { left: 0.25, top: 0, right: 0.75, bottom: 1 } };
    game.contentData({ mapFrames: { Meadow_Child: frame, Cave: cave }, mapIcons: ["MapIconChest_00", "MapIconChest_01"] });
    game.enterMap("test-field");
    await game.waitFor(() => game.logs.some((l) => l.text.startsWith("cave ")), 60);
    await game.frames(3);
    const line = game.logs.find((l) => l.text.startsWith("frame ")).text;
    assert.equal(line, `frame ${JSON.stringify({ ...frame, floors: [], drawn: { left: 0, top: 0, right: 1, bottom: 1 } })} null`,
      "an area's floors: none, its picture drawn on whole");
    const { drawn, floors: _, ...rest } = cave;
    assert.equal(game.logs.find((l) => l.text.startsWith("cave ")).text, `cave ${JSON.stringify(rest)}`);
    assert.equal(game.logs.find((l) => l.text.startsWith("drawn ")).text, `drawn ${JSON.stringify(drawn)}`, "its own drawn part");
    assert.equal(game.logs.find((l) => l.text.startsWith("floors ")).text,
      `floors ${JSON.stringify([{ ...floors[0], y: null, places: [], rooms: [] }, b1])}`,
      "a floor's height, places and rooms: the test's, else none");
    const map = game.ui.image("map:Meadow_Child_00");
    assert.deepEqual([map.state, map.width, map.height], ["ready", 144, 72], "72 high, its frame's proportions");
    const floor = game.ui.image("map:Cave_B1_Back");
    assert.deepEqual([floor.state, floor.width, floor.height], ["ready", 216, 72], "a floor's picture, its frame's");
    assert.equal(game.ui.image("map:Other_00").state, "failed");
    const chest = game.ui.image("mapIcon:MapIconChest_00");
    assert.deepEqual([chest.state, chest.width, chest.height], ["ready", 16, 16]);
    assert.equal(game.ui.image("mapIcon:MapIconChest_01/MapIconChest_00").state, "ready", "framed by another icon");
    assert.equal(game.ui.image("mapIcon:MapIconChest_00?grey").state, "ready", "in grey, an image of its own");
    const none = game.ui.image("mapIcon:MapIconNone_00");
    assert.equal(none.state, "failed");
    assert.match(none.why, /no map icon of that name/);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("\"ui.hud\"", "\"ui.hud\", \"content.read\"")));
    let r = run_dir(&s, None);
    let t = status_of(&r, "frames and pictures");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A map page is the test's `mapParams`, with the maps file the game reads it from (Master Quest's for a Master Quest
/// page) and no map screen's place, capture or dungeon unless the test gives them; a page not given is null; a page
/// that is no map's name is ArgumentError. `read.mapPages` lists them, the normal quest's first.
#[test]
fn a_map_page_comes_from_the_tests_data_with_the_maps_file() {
    let s = a_mod(
        "map-param",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import log from "longshot/log";
let n = 0;
update.on(async () => {
  if (++n !== 2) return;
  const cave = await read.mapParam("Cave");
  log.info(`cave ${cave.file} ${cave.Floor[0].TBox[0].InstanceID} ${JSON.stringify(cave.dungeon)}`);
  const field = await read.mapParam("Field");
  log.info(`field ${field.page} ${field.file} ${field.TBox.length} ${field.menu}`);
  log.info(`none ${await read.mapParam("Nowhere")}`);
  try { await read.mapParam("Huge"); } catch (e) { log.info(`huge ${e.name}`); }
  const mq = await read.mapParam("Cave_MQ");
  log.info(`mq ${mq.page} ${mq.file} ${mq.capture.height}`);
  const pages = await read.mapPages();
  log.info(`pages ${pages.map((p) => `${p.page}:${p.file}:${p.capture?.height ?? "-"}:${p.menu?.location ?? "-"}`).join(",")}`);
  try { read.mapParam("Cave/../x"); } catch (e) { log.info(`bad ${e.name}`); }
});"#,
        r#"export default {
  "map pages": async (game, assert) => {
    const chest = { InstanceID: "00000000000000a1", Trans: [1, 2, 3] };
    const dungeon = { param: "Cave", name: "Cave", field: false };
    const capture = { x: 0, z: 0, height: 80, dungeon: true };
    game.contentData({ mapParams: {
      Cave: { MinFloor: 0, Floor: [{ name: "1F", TransY: 0, TBox: [chest] }], dungeon },
      Field: { TBox: [chest, chest] },
      Huge: { TBox: Array.from({ length: 6000 }, () => chest) },
      Cave_MQ: { MinFloor: 0, menu: { location: "Cave", picture: "Cave" }, capture },
    } });
    game.enterMap("test-field");
    await game.waitFor(() => game.logs.some((l) => l.text.startsWith("bad ")), 60);
    const line = (w) => game.logs.find((l) => l.text.startsWith(w + " ")).text;
    assert.equal(line("cave"), `cave Banc/BancBasedResource/MapParam.byml.zs 00000000000000a1 ${JSON.stringify(dungeon)}`);
    assert.equal(line("field"), "field Field Banc/BancBasedResource/MapParam.byml.zs 2 null", "menu null unless given");
    assert.equal(line("none"), "none null", "a page not given");
    assert.equal(line("huge"), "huge LimitError", "a page past the game's cap, as the game answers it");
    const n = "Banc/BancBasedResource/MapParam.byml.zs", m = "AoC1/Banc/BancBasedResource/MapParam.byml.zs";
    assert.equal(line("mq"), `mq Cave_MQ ${m} 80`, "a Master Quest page: Master Quest's file");
    assert.equal(line("pages"), `pages Cave:${n}:-:-,Field:${n}:-:-,Huge:${n}:-:-,Cave_MQ:${m}:80:Cave`,
      "the normal quest's pages, then Master Quest's, each with its file, capture and place");
    assert.equal(line("bad"), "bad ArgumentError");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("\"ui.hud\"", "\"ui.hud\", \"content.read\"")));
    let r = run_dir(&s, None);
    let t = status_of(&r, "map pages");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A whole map's placements are answered however large (#4048: a map past 256 KiB as JSON, the most one value holds,
/// was refused, so a test fed big maps narrowed): handed over in parts, as the game's reader hands them; one placement
/// past 256 KiB as JSON is LimitError and the content module's one answer past 8 MiB too, as in the game.
#[test]
fn a_whole_maps_placements_are_answered_in_parts_however_large() {
    let s = a_mod(
        "big-map",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import log from "longshot/log";
let n = 0;
update.on(async () => {
  if (++n !== 2) return;
  const all = await read.placements("Big_Child");
  log.info(`big ${all.length} ${all[0].id} ${all[5999].id} ${all[5999].params.k}`);
  const pots = await read.placements("Big_Child", { actor: "Obj_Pot" });
  log.info(`pots ${pots.length}`);
  try { await read.placements("Fat_Child"); log.info("fat read"); } catch (e) { log.info(`fat ${e.name}`); }
  log.info(`none ${await read.placements("Nowhere")}`);
  log.info("done");
});"#,
        r#"export default {
  "big maps": async (game, assert) => {
    const big = Array.from({ length: 6000 }, (_, i) => ({ id: (i + 1).toString(16).padStart(16, "0"),
      actor: i % 2 ? "Obj_Pot" : "Obj_Rock", position: [i, 0, -i], params: { k: i, Drop__DropActor: "Item_Arrow" } }));
    const fat = [{ id: "00000000000000f1", actor: "Obj_Rock", params: { blob: "x".repeat(300 * 1024) } }];
    game.contentData({ placements: { Big_Child: big, Fat_Child: fat } });
    assert.ok(JSON.stringify(big).length > 512 * 1024, "the map is past two values' size");
    game.enterMap("test-field");
    await game.waitFor(() => game.logs.some((l) => l.text === "done"), 120);
    const line = (w) => game.logs.find((l) => l.text.startsWith(w + " "))?.text;
    const all = game.logs.map((l) => l.text).join("\n");
    assert.equal(line("big"), "big 6000 0000000000000001 0000000000001770 5999", all);
    assert.equal(line("pots"), "pots 3000", all);
    assert.equal(line("fat"), "fat LimitError", "one placement past 256 KiB, as the game answers it: " + all);
    assert.equal(line("none"), "none null", all);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("\"ui.hud\"", "\"ui.hud\", \"content.read\"")));
    let r = run_dir(&s, None);
    let t = status_of(&r, "big maps");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// The two mods of the lib-and-dependent example (each in a folder of its own, beside the other) pass their tests.
#[test]
fn the_library_and_its_dependent_pass_their_tests() {
    let dir = examples().join("lib-and-dependent");
    for name in ["lib", "dependent"] {
        let r = run(&dir.join(name), None, false, &mut |_| {}).expect("a run");
        let failed: Vec<String> = r
            .tests
            .iter()
            .filter(|t| t.status.failed())
            .map(|t| format!("{name}: {}: {}", t.name, t.message.lines().take(12).collect::<Vec<_>>().join(" | ")))
            .collect();
        assert!(failed.is_empty(), "{}", failed.join("\n"));
        assert!(r.counts().0 >= 3, "{name}: its tests ran: {:?}", r.counts());
    }
}

/// game.ipc's fake programs: a listener reached, both ways, and its close heard; nobody listening is "failed"; an
/// unset variable and the other system's endpoint are "unavailable"; every attempt listed.
#[test]
fn a_fake_ipc_program_is_reached_and_the_rest_close_as_the_engine_closes_them() {
    let s = Scratch::new("ipc");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "system/ipct", "name": "Ipc", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["ipc", "state.read"],
  "ipc": ["unix:$XDG_RUNTIME_DIR/discord-ipc-{0-9}", "unix:/tmp/discord-ipc-{0-9}", "pipe:discord-ipc-{0-9}"],
  "system": { "enabled": "always", "required": false } }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { update } from "longshot/game";
import ipc from "longshot/ipc";
import log from "longshot/log";
let c = null;
update.on(() => {
  if (c) return;
  c = ipc.connect("unix:$XDG_RUNTIME_DIR/discord-ipc-0");
  c.data.on((b) => { log.info("data " + Array.from(b).join(",")); c.send(Uint8Array.of(9, 8)); });
  c.closed.on((e) => log.info("closed " + e.error));
  c.send(Uint8Array.of(1, 2, 3));
  for (const e of ["unix:$XDG_RUNTIME_DIR/discord-ipc-1", "unix:/tmp/discord-ipc-0", "pipe:discord-ipc-0"])
    ipc.connect(e).closed.on((x) => log.info(e + " " + x.error));
});"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "the program": async (game, assert) => {
    const got = [];
    const l = game.ipc.listen("unix:$XDG_RUNTIME_DIR/discord-ipc-0", (conn) => {
      conn.on("data", (b) => got.push(Array.from(b)));
      conn.send([7]);
    });
    await game.frames(6);
    const conn = game.ipc.connections("unix:$XDG_RUNTIME_DIR/discord-ipc-0")[0];
    assert.deepEqual(got, [[1, 2, 3], [9, 8]]);
    assert.deepEqual(Array.from(conn.bytes()), [1, 2, 3, 9, 8]);
    assert.ok(game.logs.some((x) => x.text === "data 7"), JSON.stringify(game.logs));
    assert.ok(game.logs.some((x) => x.text === "unix:$XDG_RUNTIME_DIR/discord-ipc-1 failed"));
    assert.ok(game.logs.some((x) => x.text === "unix:/tmp/discord-ipc-0 failed"));
    assert.ok(game.logs.some((x) => x.text === "pipe:discord-ipc-0 unavailable"));
    assert.deepEqual(game.ipc.attempts.map((a) => [a.mod, a.endpoint]), [
      ["system/ipct", "unix:$XDG_RUNTIME_DIR/discord-ipc-0"], ["system/ipct", "unix:$XDG_RUNTIME_DIR/discord-ipc-1"],
      ["system/ipct", "unix:/tmp/discord-ipc-0"], ["system/ipct", "pipe:discord-ipc-0"]]);
    conn.close();
    l.close();
    await game.frames(3);
    assert.ok(conn.closed);
    assert.ok(game.logs.some((x) => x.text === "closed null"), JSON.stringify(game.logs));
  },
  "unset and windows": async (game, assert) => {
    game.ipc.unset("$XDG_RUNTIME_DIR");
    game.ipc.platform = "windows";
    await game.frames(6);
    const said = (t) => game.logs.some((x) => x.text === t);
    assert.ok(said("closed unavailable"), JSON.stringify(game.logs));
    assert.ok(said("unix:/tmp/discord-ipc-0 unavailable"));
    assert.ok(said("pipe:discord-ipc-0 failed"));
    assert.throws(() => game.ipc.unset("$PATH"));
  },
};"#,
    );
    let r = run_dir(&s, None);
    for name in ["the program", "unset and windows"] {
        assert_eq!(status_of(&r, name).status, Status::Passed, "{name}: {r:#?}");
    }
}

#[test]
fn a_system_mods_switch_its_dependents_and_the_ipc_pid() {
    let s = Scratch::new("switch");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "system/sw", "name": "Sw", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["ipc"], "ipc": ["unix:/tmp/sw-{0-9}"], "exports": ["hi"],
  "system": { "enabled": "always", "required": false } }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import ipc from "longshot/ipc";
import log from "longshot/log";
log.info("pid " + ipc.pid);
export function hi() { return 1; }"#,
    );
    s.write(
        "needs/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "test/needs", "name": "N", "version": "0.1.0", "api": "0.1", "runtime": "js", "entry": "main.js",
  "dependencies": ["system/sw"] }"#,
        ),
    );
    s.write("needs/main.js", r#"import log from "longshot/log"; log.info("needs ran");"#);
    s.write(
        "opt/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "test/opt", "name": "O", "version": "0.1.0", "api": "0.1", "runtime": "js", "entry": "main.js",
  "dependencies": ["? system/sw"] }"#,
        ),
    );
    s.write("opt/main.js", r#"import log from "longshot/log"; log.info("opt ran");"#);
    s.write(
        "test/t.test.js",
        r#"const ran = (game) => game.logs.map((l) => l.text).filter((t) => t.startsWith("pid "));
export default {
  "off by its switch: not started, its dependent not loaded, an optional one loads; on, it starts": async (game, assert) => {
    game.switches["system/sw"] = false;
    const needs = game.addMod("needs"), opt = game.addMod("opt");
    await game.frames(3);
    assert.equal(game.turnedOff, true);
    assert.deepEqual(ran(game), []);
    assert.equal(needs.notLoaded, "dependency-disabled: system/sw");
    assert.equal(needs.logs.length, 0);
    assert.equal(opt.notLoaded, null);
    assert.deepEqual(opt.logs.map((l) => l.text), ["opt ran"]);
    await game.turnOn();
    assert.equal(game.switches["system/sw"], true);
    assert.equal(game.turnedOff, false);
    assert.deepEqual(ran(game), ["pid 4242"]);
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.stopped, true);
    assert.equal(game.switches["system/sw"], false);
  },
  "an old options line is not its switch: on, no entry written": async (game, assert) => {
    game.optionsFile.sw_on = "0";
    await game.frames(2);
    assert.equal(game.turnedOff, false);
    assert.equal("system/sw" in game.switches, false);
    assert.equal(game.optionsLine("sw_on"), "0", "the line left as it is");
  },
  "the pid is the test's": async (game, assert) => {
    game.ipc.pid = 77;
    await game.frames(2);
    assert.equal(game.turnedOff, false);
    assert.equal("system/sw" in game.switches, false);
    assert.deepEqual(ran(game), ["pid 77"]);
    assert.throws(() => { game.ipc.pid = 0; });
  },
};"#,
    );
    let r = run_dir(&s, None);
    for name in [
        "off by its switch: not started, its dependent not loaded, an optional one loads; on, it starts",
        "an old options line is not its switch: on, no entry written",
        "the pid is the test's",
    ] {
        assert_eq!(status_of(&r, name).status, Status::Passed, "{name}: {r:#?}");
    }
}

#[test]
fn turn_off_fires_stopping_to_the_mod_and_its_dependents() {
    let s = Scratch::new("stopping");
    s.write(
        "mod.toml",
        crate::testing::toml_of(r#"{ "id": "test/lib", "name": "Lib", "version": "0.1.0", "api": "0.1", "runtime": "js", "entry": "main.js" }"#),
    );
    s.write(
        "main.js",
        r#"import { stopping } from "longshot";
import log from "longshot/log";
stopping.on((e) => log.info("lib " + e.reason + " " + e.mod));"#,
    );
    s.write(
        "needs/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "test/needs", "name": "N", "version": "0.1.0", "api": "0.1", "runtime": "js", "entry": "main.js",
  "dependencies": ["test/lib"] }"#,
        ),
    );
    s.write(
        "needs/main.js",
        r#"import { stopping } from "longshot";
import log from "longshot/log";
stopping.on((e) => log.info("needs " + e.reason + " " + e.mod));"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "turnOff: stopping to the mod and its dependent, then both stop": async (game, assert) => {
    const needs = game.addMod("needs");
    await game.frames(2);
    await game.turnOff();
    await game.frames(1);
    assert.deepEqual(needs.logs.map((l) => l.text), ["needs dependency test/lib"]);
    assert.deepEqual(game.logs.map((l) => l.text).filter((t) => t.startsWith("lib ")), ["lib disabled test/lib"]);
    assert.equal(game.stopped, true);
    assert.equal(needs.stopped, true);
  },
  "stop(): no stopping": async (game, assert) => {
    await game.frames(1);
    game.stop();
    await game.frames(1);
    assert.deepEqual(game.logs.map((l) => l.text).filter((t) => t.startsWith("lib ")), []);
  },
};"#,
    );
    let r = run_dir(&s, None);
    for name in ["turnOff: stopping to the mod and its dependent, then both stop", "stop(): no stopping"] {
        assert_eq!(status_of(&r, name).status, Status::Passed, "{name}: {r:#?}");
    }
}

/// What a hit was dealt with and who dealt it, as the game records them: a damage rule for one kind of damage applies
/// to that kind's hits alone, and `actors.damaged` names the kind and Link (his seed, his blow) or another (an
/// Octorok's, a fall).
#[test]
fn a_hits_kind_of_damage_and_whether_link_dealt_it() {
    let s = Scratch::new("hit-kind");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/k", "name": "K", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["actors.read", "state.write"], "multiplayer": "all",
  "requires": ["rules.damageDealt.add", "actors.damaged"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import { damageDealt } from "longshot/rules";
import actors from "longshot/actors";
import log from "longshot/log";
damageDealt.add({ scale: 2, where: { damageType: "slingshotBullet" } });
actors.damaged.on((e) => log.info(`${e.sourceKind} ${e.damageType} ${e.amount}`));
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "a seed is doubled, a blow is not; each hit is named": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ life: 12, maxLife: 12 });
    game.setActor("o", { type: "Enemy_Octorok", life: 20, maxLife: 20 });
    await game.frames(2);
    assert.throws(() => game.damage({ hit: 1, damageType: "é" }), /no kind of damage/);
    assert.equal(game.damage({ target: "o", hit: 1, sourceKind: "player", damageType: "slingshotBullet" }).life, 18);
    assert.equal(game.damage({ target: "o", hit: 1, sourceKind: "player", damageType: "smallWeapon" }).life, 17);
    game.damage({ hit: 2, source: "o", damageType: "body" });
    game.damage({ hit: 1, sourceKind: "other" });
    await game.frames(1);
    assert.deepEqual(game.logs.map((l) => l.text), [
      "player slingshotBullet 2", "player smallWeapon 1", "other body 2", "other null 1",
    ]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "a seed is doubled, a blow is not; each hit is named");
    assert_eq!(t.status, Status::Passed, "{r:#?}");
}

/// A blocked hit reaches `actors.guarded` with the reaction the game gave it and whether Nayru's Love took it, for
/// Link and an enemy alike, through the core's own reading at the guard site; a blocked hit is no `damaged` hit.
#[test]
fn a_blocked_hit_names_its_reaction_and_whether_nayrus_love_took_it() {
    let s = Scratch::new("guarded");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["actors.read"], "multiplayer": "all",
  "requires": ["actors.guarded"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import actors from "longshot/actors";
import log from "longshot/log";
actors.guarded.on((e) => log.info(`${e.type} ${e.reaction} ${e.nayrusLove}`));
actors.damaged.on((e) => log.info(`damaged ${e.type}`));
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "each block is told once, with its reaction": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ life: 12, maxLife: 12 });
    game.setActor("w", { type: "Enemy_Wolfos", life: 20, maxLife: 20 });
    await game.frames(2);
    assert.throws(() => game.guard({ reaction: "guard" }), /no reaction/);
    game.guard({});
    game.guard({ nayrusLove: true });
    game.guard({ reaction: "knockedBack" });
    game.guard({ target: "w", reaction: "staggered" });
    await game.frames(1);
    assert.deepEqual(game.logs.map((l) => l.text), [
      "Player held false", "Player held true", "Player knockedBack false", "Enemy_Wolfos staggered false",
    ]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "each block is told once, with its reaction");
    assert_eq!(t.status, Status::Passed, "{r:#?}");
}

/// A blocked hit names who dealt it, as a hit does: the actor its link names (an enemy's blow, a shot rock, Link's
/// sword) and that actor's owner (who shot or wielded it, else itself), and whether that owner is Link; none for a
/// block the game names no attacker for.
#[test]
fn a_blocked_hit_names_who_dealt_it() {
    let s = Scratch::new("guarded-source");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["actors.read"], "multiplayer": "all",
  "requires": ["actors.guarded"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import actors from "longshot/actors";
import log from "longshot/log";
// (which listed actor each key names, by the list itself: a key swapped or wrong shows as another actor)
const named = (key) => (key === null ? "none" : actors.list().find((a) => a.key === key)?.type ?? "unlisted");
actors.guarded.on((e) => {
  log.info(`${e.type} ${e.sourceKind} ${e.sourceType} ${e.ownerType} source=${named(e.sourceKey)} owner=${named(e.ownerKey)}`);
});
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "who dealt each block": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ life: 12, maxLife: 12 });
    game.setActor("w", { type: "Enemy_Wolfos", life: 20, maxLife: 20 });
    game.setActor("o", { type: "Enemy_Octorok", life: 8, maxLife: 8 });
    game.setActor("rock", { type: "Octorok_Rock" });
    game.setActor("sword", { type: "Link_Sword" });
    await game.frames(2);
    assert.throws(() => game.guard({ source: "nobody" }), /no actor "nobody"/);
    assert.throws(() => game.guard({ owner: "o" }), /owner is the source's/);
    game.guard({ source: "w" });
    game.guard({ source: "rock", owner: "o" });
    game.guard({ target: "w", source: "sword", owner: "Player" });
    game.guard({});
    await game.frames(1);
    assert.deepEqual(game.logs.map((l) => l.text), [
      "Player other Enemy_Wolfos Enemy_Wolfos source=Enemy_Wolfos owner=Enemy_Wolfos",
      "Player other Octorok_Rock Enemy_Octorok source=Octorok_Rock owner=Enemy_Octorok",
      "Enemy_Wolfos player Link_Sword Player source=Link_Sword owner=Player",
      "Player other null null source=none owner=none",
    ]);
    // (Link gone: he names no source or owner)
    game.setPlayer(null);
    assert.throws(() => game.guard({ target: "w", source: "Player" }), /no actor "Player"/);
    assert.throws(() => game.guard({ target: "w", source: "sword", owner: "Player" }), /no actor "Player"/);
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "who dealt each block");
    assert_eq!(t.status, Status::Passed, "{r:#?}");
}

/// An actor the mod spawned (its id given by the game as it is made) can be what dealt a blocked hit: the link to it
/// names its handle by that id, so the block names it.
#[test]
fn a_blocked_hit_names_an_actor_the_mod_spawned() {
    let s = Scratch::new("guarded-spawned");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/gs", "name": "GS", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["actors.read", "actors.spawn", "state.read"], "multiplayer": "all",
  "requires": ["actors.guarded", "actors.spawn", "game.mapLoaded"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import actors from "longshot/actors";
import { mapLoaded } from "longshot/game";
import log from "longshot/log";
mapLoaded.on(async () => {
  const key = await actors.spawn({ type: "Enemy_Octorok", position: { x: 0, y: 0, z: 6 } });
  log.info(`spawned ${key !== null}`);
});
const named = (key) => (key === null ? "none" : actors.list().find((a) => a.key === key)?.type ?? "unlisted");
actors.guarded.on((e) => {
  log.info(`${e.type} ${e.sourceKind} source=${named(e.sourceKey)} owner=${named(e.ownerKey)}`);
});
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "a spawned Octorok as what dealt a block, and as a rock's owner": async (game, assert) => {
    game.enterMap("HyruleField_Child").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    game.enterMap("KokiriForest_Child");
    await game.frames(130);
    const [o] = game.spawned.live;
    assert.equal(o.type, "Enemy_Octorok");
    game.setActor("rock", { type: "Octorok_Rock" });
    await game.frames(1);
    game.guard({ source: o.testKey });
    game.guard({ source: "rock", owner: o.testKey });
    await game.frames(1);
    assert.deepEqual(game.logs.map((l) => l.text).filter((t) => t.startsWith("Player")), [
      "Player other source=Enemy_Octorok owner=Enemy_Octorok",
      "Player other source=Octorok_Rock owner=Enemy_Octorok",
    ]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "a spawned Octorok as what dealt a block, and as a rock's owner");
    assert_eq!(t.status, Status::Passed, "{r:#?}");
}

/// `actors.guarded` (order 32) fires after the frame's other events, as its order says: after `damaged` (11) and
/// `songPlayed` (29) of the same frame.
#[test]
fn a_blocked_hit_is_told_after_the_frames_other_events() {
    let s = Scratch::new("guarded-order");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["actors.read", "state.read"], "multiplayer": "all",
  "requires": ["actors.guarded"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import actors from "longshot/actors";
import { songPlayed } from "longshot/game";
import log from "longshot/log";
actors.guarded.on((e) => log.info(`guarded ${e.frame}`));
actors.damaged.on((e) => log.info(`damaged ${e.frame}`));
songPlayed.on((e) => log.info(`song ${e.frame}`));
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "in order": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ life: 12, maxLife: 12 });
    game.setActor("w", { type: "Enemy_Wolfos", life: 20, maxLife: 20 });
    await game.frames(2);
    game.guard({});
    game.playSong("sunsSong");
    game.damage({ target: "w", hit: 2 });
    await game.frames(1);
    const told = game.logs.map((l) => l.text.split(" "));
    assert.deepEqual(told.map((t) => t[0]), ["damaged", "song", "guarded"]);
    assert.ok(told.every((t) => t[1] === told[0][1]), "the same frame");
  },
};"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "in order");
    assert_eq!(t.status, Status::Passed, "{r:#?}");
}

#[test]
fn native_hud_actions_restore_unsaved_changes_and_preserve_later_game_state() {
    let s = a_mod(
        "native-hud-undo",
        r#"
import { has } from "longshot";
import { flags, state, update } from "longshot/game";
import * as items from "longshot/items";
import * as player from "longshot/player";
import { changed, get } from "longshot/settings";
import log from "longshot/log";

update.on(() => {
  if (state().mode !== "play") return;
  const value = get("warn_at");
  if (value === 6) {
    items.setEquipment("shield", "Weapon_Shield_Hylian");
    player.refillMagic();
  }
  if (value === 7) log.info(JSON.stringify([
    items.selectNativeItem("Item_NayruLove"),
    items.setEquipment("shield", "Weapon_Shield_Mirror"),
  ]));
});
changed.on("warn_at", () => {
  const value = get("warn_at");
  if (value === 2) {
    log.info(JSON.stringify([
      has("items.nativeItemEligible"), has("items.setEquipment"), has("player.refillMagic"),
      items.nativeItemEligible("Weapon_Range_Bow"),
      items.equipmentEligible("weapon", "Weapon_Sword_Kokiri"),
      items.equipmentEligible("weapon", "Weapon_Sword_Master"),
      items.setEquipment("weapon", "Weapon_Sword_Master"),
      items.setEquipment("shield", "Weapon_Shield_Hylian"),
      items.setAccessoryWorn(true),
      items.selectNativeItem("Item_DinFire"),
      items.nativeItemSelected("Item_DinFire"),
      player.magic()?.current,
      player.refillMagic(),
      player.magic()?.current,
    ]));
  }
  if (value === 3) log.info(JSON.stringify([
    flags.text("PlayerStatus.EquipShield"), items.nativeItemSelected("Item_DinFire"),
  ]));
  if (value === 4) log.info(String(items.clearEquipment("accessory")));
  if (value === 5) log.info(String(items.selectNativeItem("Item_NayruLove")));
  if (value === 8) log.info(JSON.stringify([
    items.setEquipment("boots", "Armor_Adult_HeavyBoot"),
    items.setEquipmentWorn("boots", true),
  ]));
  if (value === 9) log.info(JSON.stringify([
    items.setEquipmentWorn("boots", false),
    items.setEquipment("boots", "Armor_Adult_HoverBoot"),
    items.equipmentWorn("boots"),
    items.equipmentWorn("accessory"),
  ]));
  if (value === 10) log.info(JSON.stringify([
    items.equipmentWorn("boots"), items.equipmentWorn("accessory"),
  ]));
});
"#,
        r#"
const shield = "PlayerStatus.EquipShield";
const mask = "PlayerStatus.EquipHeadArmor";
const worn = "PlayerStatus.IsActiveHeadArmor";
const mp = "PlayerStatus.MP";
const boots = "PlayerStatus.EquipBoot";

async function enter(game) {
  game.enterMap("test-field", { age: "child" })
    .setHeld("Weapon_Shield_Deku", 1).setHeld("Weapon_Shield_Hylian", 1)
    .setHeld("Weapon_Sword_Kokiri", 1).setHeld("Weapon_Sword_Master", 1)
    .setHeld("Weapon_Range_Bow", 1).setHeld("Item_DinFire", 1)
    .setHeld("Item_NayruLove", 1).setHeld("Item_Mask_Keaton", 1);
  game.setFlag(shield, "Weapon_Shield_Deku", { kind: "text" });
  game.setFlag(mask, "Armor_Child_Mask_Keaton", { kind: "text" });
  game.setFlag("PlayerStatus.MPMax", 240, { kind: "int" });
  game.setFlag(mp, 120, { kind: "int" });
  await game.frames(2);
}

export default {
  "stopping restores the native values after play resumes": async (game, assert) => {
    await enter(game);
    game.setSetting("warn_at", 2);
    await game.frames(2);
    assert.deepEqual(JSON.parse(game.logs.at(-1).text),
      [true, true, true, false, true, false, false, true, true, true, true, 120, true, 240]);
    assert.equal(game.flag(shield), "Weapon_Shield_Hylian");
    assert.equal(game.flag(worn), 1);
    game.setState({ mode: "paused" });
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(shield), "Weapon_Shield_Hylian", "undo waits for play");
    assert.equal(game.flag(mp), 240, "refill undo also waits for play");
    game.setState({ mode: "play" });
    await game.frames(2);
    assert.equal(game.flag(shield), "Weapon_Shield_Deku");
    assert.equal(game.flag(worn), 0);
    assert.equal(game.flag(mp), 120);
    await game.turnOn();
    game.setSetting("warn_at", 3);
    await game.frames(2);
    assert.deepEqual(JSON.parse(game.logs.at(-1).text), ["Weapon_Shield_Deku", false]);
  },
  "restoring a cleared accessory restores both the assignment and wear": async (game, assert) => {
    await enter(game);
    game.setFlag(worn, true, { kind: "bool" });
    game.setSetting("warn_at", 4);
    await game.frames(2);
    assert.equal(game.logs.at(-1).text, "true");
    assert.equal(game.flag(mask), "");
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(mask), "Armor_Child_Mask_Keaton");
    assert.equal(game.flag(worn), 1);
  },
  "stopping restores the worn boots and leaves the worn mask alone": async (game, assert) => {
    await enter(game);
    game.setState({ age: "adult" });
    game.setHeld("Armor_Adult_HeavyBoot", 1).setHeld("Armor_Adult_HoverBoot", 1);
    game.setFlag(worn, true, { kind: "bool" });
    game.setSetting("warn_at", 8);
    await game.frames(2);
    assert.deepEqual(JSON.parse(game.logs.at(-1).text), [true, true]);
    assert.equal(game.flag(boots), "Armor_Adult_HeavyBoot");
    game.saveGame(0);
    await game.frames(4);

    game.setSetting("warn_at", 9);
    await game.frames(2);
    assert.deepEqual(JSON.parse(game.logs.at(-1).text), [true, true, false, true]);
    assert.equal(game.flag(boots), "Armor_Adult_HoverBoot");
    assert.equal(game.flag(mask), "Armor_Child_Mask_Keaton");

    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(boots), "Armor_Adult_HeavyBoot");
    assert.equal(game.flag(mask), "Armor_Child_Mask_Keaton");
    assert.equal(game.flag(worn), 1);
    await game.turnOn();
    game.setSetting("warn_at", 10);
    await game.frames(2);
    assert.deepEqual(JSON.parse(game.logs.at(-1).text), [true, true]);
  },
  "a later magic spend and player gear pick take precedence": async (game, assert) => {
    await enter(game);
    game.setSetting("warn_at", 2);
    await game.frames(2);
    game.setFlag(mp, 90, { kind: "int" });
    game.setFlag(shield, "", { kind: "text" });
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(mp), 90);
    assert.equal(game.flag(shield), "");
  },
  "a new instance can reclaim the current value while the old undo waits": async (game, assert) => {
    await enter(game);
    game.setSetting("warn_at", 2);
    await game.frames(2);
    game.setState({ mode: "paused" });
    await game.turnOff();
    await game.turnOn();
    game.setSetting("warn_at", 6);
    await game.frames(2);
    game.setState({ mode: "play" });
    await game.frames(2);
    assert.equal(game.flag(shield), "Weapon_Shield_Hylian");
    assert.equal(game.flag(mp), 240);
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(shield), "Weapon_Shield_Deku");
    assert.equal(game.flag(mp), 120);
  },
  "refused native requests leave the old undo pending": async (game, assert) => {
    await enter(game);
    game.setSetting("warn_at", 2);
    await game.frames(2);
    game.setState({ mode: "paused" });
    await game.turnOff();
    await game.turnOn();
    game.setHeld("Item_NayruLove", 0);
    game.setSetting("warn_at", 7);
    await game.frames(2);
    assert.equal(game.flag(shield), "Weapon_Shield_Hylian", "undo waits for play");
    game.setState({ mode: "play" });
    await game.frames(2);
    assert.deepEqual(JSON.parse(game.logs.at(-1).text), [false, false]);
    game.setSetting("warn_at", 3);
    await game.frames(2);
    assert.deepEqual(JSON.parse(game.logs.at(-1).text), ["Weapon_Shield_Deku", false]);
  },
  "a refill after another spend restores the latest pre-refill amount": async (game, assert) => {
    await enter(game);
    game.setSetting("warn_at", 6);
    await game.frames(2);
    assert.equal(game.flag(mp), 240);
    game.setFlag(mp, 60, { kind: "int" });
    await game.frames(2);
    assert.equal(game.flag(mp), 240);
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(mp), 60);
  },
  "equipment undo waits for Link's original age": async (game, assert) => {
    await enter(game);
    game.setSetting("warn_at", 2);
    await game.frames(2);
    game.setState({ age: "adult" });
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(shield), "Weapon_Shield_Hylian");
    game.setState({ age: "child" });
    await game.frames(2);
    assert.equal(game.flag(shield), "Weapon_Shield_Deku");
  },
  "a completed save retains native changes": async (game, assert) => {
    await enter(game);
    game.setSetting("warn_at", 2);
    await game.frames(2);
    game.saveGame(0);
    await game.frames(4);
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(shield), "Weapon_Shield_Hylian");
    assert.equal(game.flag(mp), 240);
  },
  "a refused selection leaves no assignment to record": async (game, assert) => {
    await enter(game);
    game.setHeld("Item_NayruLove", 0);
    game.setSetting("warn_at", 5);
    await game.frames(2);
    assert.equal(game.logs.at(-1).text, "false");
    assert.equal(game.flag(shield), "Weapon_Shield_Deku");
  },
};
"#,
    );
    let manifest = MANIFEST
        .replace(r#""entry":"#, r#""multiplayer":"host", "entry":"#)
        .replace(r#"["state.read", "ui.hud"]"#, r#"["state.read", "state.write", "items.read", "ui.hud"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (10, 0, 0), "{r:#?}");
}

/// `content.read` in a mod's worker (docs/modding/workers.md): the worker reads under the grant its mod held as it
/// started it, through the same reader as its mod, and each answer settles at the worker's next turn, within the
/// fake game's frame (a one-frame assertion holds whatever the scheduling).
#[test]
fn a_worker_reads_the_game_s_data() {
    let manifest = r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "content.read"] }"#;
    let s = Scratch::new("worker-reads");
    s.write("mod.toml", crate::testing::toml_of(manifest));
    s.write(
        "src/main.js",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import log from "longshot/log";
import { start } from "longshot/worker";
const w = start("src/w.js");
w.message.on((m) => log.info(`got ${JSON.stringify(m)}`));
w.error.on((e) => log.warn(`worker: ${e.message}`));
let n = 0;
update.on(() => { if (++n === 2) w.post({ mine: read.version() }); });"#,
    );
    s.write(
        "src/w.js",
        r#"import { read } from "longshot/content";
import { parent } from "longshot/worker";
parent.message.on(async ({ mine }) => {
  const row = await read.row("ActorInfo", "Enemy_Octorok");
  const name = await read.actorName("Enemy_Octorok");
  const missing = await read.row("ActorInfo", "Enemy_None");
  parent.post({ speed: row.Speed, name, missing, version: read.version() === mine });
});"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "the worker's reads come back": async (game, assert) => {
    game.contentData({
      tables: { ActorInfo: [{ __RowId: "Enemy_Octorok", Speed: 3 }] },
      texts: { USen: { "ActorMsg/Enemy.msbt": { Enemy_Octorok_Name: "Octorok" } } },
      language: "en-US",
    });
    game.enterMap("test-field");
    // (posted at the second frame; the worker's three reads, one after another, and its answer all in the third:
    //  the frame waits for a worker's reads and the turns they give it)
    await game.frames(2);
    assert.deepEqual(game.logs.filter((l) => l.text.startsWith("got ")), []);
    await game.frames(1);
    assert.deepEqual(game.logs.map((l) => l.text).filter((t) => t.startsWith("got ") || t.startsWith("worker: ")),
      ['got {"speed":3,"name":"Octorok","missing":null,"version":true}']);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the worker's reads come back").status, Status::Passed, "{r:#?}");
}

/// A worker reads under its mod's grant: a mod without `content.read` has a worker that is refused, as it would be.
#[test]
fn a_worker_of_a_mod_without_content_read_is_refused() {
    let manifest = r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read"] }"#;
    let s = Scratch::new("worker-no-read");
    s.write("mod.toml", crate::testing::toml_of(manifest));
    s.write(
        "src/main.js",
        r#"import log from "longshot/log";
import { start } from "longshot/worker";
const w = start("src/w.js");
w.error.on((e) => log.warn(`worker: ${e.message}`));
w.post({});"#,
    );
    s.write(
        "src/w.js",
        r#"import { read } from "longshot/content";
import { parent } from "longshot/worker";
parent.message.on(() => { read.version(); });"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "refused": async (game, assert) => {
    await game.waitFor(() => game.logs.some((l) => l.text.startsWith("worker: ")), 60);
    const line = game.logs.find((l) => l.text.startsWith("worker: ")).text;
    assert.ok(line.includes("PermissionError") && line.includes("content.read"), line);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "refused").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_build_made_without_the_pause_after_the_start_has_no_pause() {
    let s = a_mod(
        "nopause",
        "",
        r#"import { has } from "longshot";
export default {
  "no pause": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(has("game.pause"), true, "the fake game can pause");
    game.allowPause(false);
    assert.equal(has("game.pause"), false, "a build that cannot, asked again");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "no pause").status, Status::Passed, "{r:#?}");
}

/// `setHudVisibility("lockOn", false)`: the fake game's lock-on cursor hidden while the mod holds it and given back when
/// it stops; on a build without the cursor's sites (`allowHideLockOn(false)`), `has("ui.hud.lockOn")` is false and the
/// call throws NotAvailableError.
#[test]
fn a_mod_hides_the_lock_on_cursor_and_gives_it_back() {
    let s = a_mod(
        "lock-on",
        r#"
import { setHudVisibility } from "longshot/ui";
import { has, NotAvailableError } from "longshot";
import log from "longshot/log";
log.info(`has: ${has("ui.hud.lockOn")}`);
try {
  setHudVisibility("lockOn", false);
} catch (e) {
  log.info(e instanceof NotAvailableError ? "not available" : String(e));
}
"#,
        r#"export default {
  "hidden while the mod runs, given back when it stops": async (game, assert) => {
    assert.equal(game.lockOnHidden, false, "the game's before the mod starts");
    await game.frames(2);
    assert.deepEqual(game.logs.map((l) => l.text), ["has: true"]);
    assert.equal(game.lockOnHidden, true);
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.lockOnHidden, false, "given back");
  },
  "a build without the cursor's sites": async (game, assert) => {
    game.allowHideLockOn(false);
    await game.frames(2);
    assert.deepEqual(game.logs.map((l) => l.text), ["has: false", "not available"]);
    assert.equal(game.lockOnHidden, false);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (2, 0, 0), "{r:#?}");
}
