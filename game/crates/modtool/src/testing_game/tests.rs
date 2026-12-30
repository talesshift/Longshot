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

/// A mod's own file is there at the frame after the one it is asked in, however slow the disk is: a test counts the
/// same frames on every PC. One that never comes ends the test, said, where it would hang it.
#[test]
fn a_mods_file_is_read_by_the_next_frame_however_slow_the_disk() {
    let s = a_mod(
        "slow-files",
        r#"import files from "longshot/files";
import { frame } from "longshot/game";
import log from "longshot/log";
import settings from "longshot/settings";
let n = 0;
let asked = 0;
frame.on(() => {
  n++;
  if (asked) return;
  asked = n;
  const file = settings.get("warn_at") > 1 ? "data/slow-7000.json" : "data/slow-150.json";
  files.json(file).then((v) => log.info(`${v.is} after ${n - asked}`));
});
"#,
        r#"export default {
  "read": async (game, assert) => {
    await game.frames(10);
    const said = game.logs.map((l) => l.text);
    assert.equal(said.length, 1, `not read in 10 frames: ${said}`);
    assert.ok(/^read after [01]$/.test(said[0]), said[0]);
  },
  "never read": async (game, assert) => {
    game.setSetting("warn_at", 2);
    await game.frames(10);
  },
};"#,
    );
    for ms in [150, 7000] {
        s.write(&format!("data/slow-{ms}.json"), r#"{ "is": "read" }"#);
    }
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "read").status, Status::Passed, "{r:#?}");
    let stuck = status_of(&r, "never read");
    assert_eq!(stuck.status, Status::Error, "{r:#?}");
    assert!(stuck.message.contains("longshot/files did not come within 5 s"), "{r:#?}");
}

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

/// A test that enters a map before the mod starts is already in play there: what the mod's start writes to
/// `storage.save` stays, as no title is left for a new game after it (a new game started from the title begins empty),
/// and so does what a mod that starts before it writes at its own start.
#[test]
fn a_mod_started_in_play_keeps_what_its_start_wrote() {
    let s = Scratch::new("start-writes");
    // (the tested mod, and a mod beside it, which starts before it: it needs nothing of it. Each writes at its start
    // and reads it back at each update)
    for (dir, id, key) in [("t", "local/sw", "k"), ("first", "local/first", "f")] {
        s.write(
            &format!("{dir}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "{id}", "name": "SW", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["storage", "state.read"] }}"#
            )),
        );
        s.write(
            &format!("{dir}/src/main.js"),
            format!(
                r#"import {{ update }} from "longshot/game";
import {{ save }} from "longshot/storage";
import log from "longshot/log";
save.set("{key}", 1);
update.on(() => log.info(`{key} ${{save.get("{key}")}}`));"#
            ),
        );
    }
    s.write(
        "t/test/t.test.js",
        r#"export default {
  "the start's write, in play": async (game, assert) => {
    const first = game.addMod("../first");
    game.enterMap("test-field");
    await game.frames(3);
    assert.equal(game.logs.at(-1)?.text, "k 1");
    assert.equal(first.logs.at(-1)?.text, "f 1", "the mod that started before it keeps its start's write too");
  },
};"#,
    );
    passes(&s, "t");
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

/// `actors.attach` then `detach`, more times than the game has bind slots ([`game_core::attach::SLOTS`]), with no
/// actor gone meanwhile and with one gone each time: each ended attachment gives its slot back, so every attach still
/// takes one (none refused for want of a slot, none over the mods' limit). And one the game ends itself (its own bind
/// of the child, made before the mod's) gives its slot back too, never detached: more than a mod's 16 at once, each a
/// pot of its own that stays, are all taken. A mod at its limit attaches another in the very update where `attached`
/// first says false of one the game ended: the end is seen there, not a frame later. Each attach is checked bound by
/// the game, and each detach true and cleared by it.
#[test]
fn an_ended_attachment_gives_its_slot_back() {
    let s = Scratch::new("attach-again");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/attach-again", "name": "A", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read", "actors.write", "state.read"] }"#,
        ),
    );
    s.write("src/main.js", "");
    s.write(
        "test/t.test.js",
        format!(
            r#"import actors from "longshot/actors";
import {{ update }} from "longshot/game";
const past = async (game, assert, gone) => {{
    game.enterMap("test-field").setPlayer({{ life: 12, position: {{ x: 0, y: 0, z: 0 }} }})
      .setActor("link", {{ type: "Player", life: 12, maxLife: 12, position: {{ x: 0, y: 0, z: 0 }} }})
      .setActor("pot", {{ type: "Pot", file: "Obj_Pot_A_01", position: {{ x: 1, y: 0, z: 0 }} }});
    await game.frames(1);
    const [link] = actors.list({{ type: "Player", limit: 1 }});
    const [pot] = actors.list({{ file: "Obj_Pot_A_01", limit: 1 }});
    const refused = [];
    for (let i = 0; i < {n}; i++) {{
      let made;
      try {{ made = actors.attach(pot.actor, link.actor, {{ bone: "Head", offset: {{ x: 0, y: 0.5, z: 0 }} }}); }}
      catch (e) {{ made = String(e?.message ?? e); }}
      if (made !== true) refused.push([i, made]);
      await game.frames(2);
      // (the game made the bind, and clears it at the detach)
      if (!game.attached.live.some((a) => a.child === "pot")) refused.push([i, "not bound"]);
      const cleared = game.attached.ended.length;
      if (actors.detach(pot.actor) !== true) refused.push([i, "detach false"]);
      if (gone) game.setActor("rock" + i, {{ type: "Rock", file: "Obj_Rock_01", position: {{ x: 5, y: 0, z: 0 }} }});
      await game.frames(2);
      if (game.attached.ended.length !== cleared + 1) refused.push([i, "not cleared"]);
      if (gone) game.removeActor("rock" + i);
      await game.frames(1);
      // (no attach since: only the frame's sweep can have given the slot back)
      if (game.attachSlotsBusy !== 0) refused.push([i, "slot kept: " + game.attachSlotsBusy]);
    }}
    assert.deepEqual(refused, [], "every attach took a slot: " + JSON.stringify(refused.slice(0, 2)));
    assert.equal(game.attached.live.length, 0, "none left bound");
}};
export default {{
  "attached and detached past the slots": (game, assert) => past(game, assert, false),
  "the same with an actor gone each time": (game, assert) => past(game, assert, true),
  "the game's own bind of each, never detached": async (game, assert) => {{
    game.enterMap("test-field").setPlayer({{ life: 12, position: {{ x: 0, y: 0, z: 0 }} }})
      .setActor("link", {{ type: "Player", life: 12, maxLife: 12, position: {{ x: 0, y: 0, z: 0 }} }});
    for (let i = 0; i < 20; i++)
      game.setActor("pot" + i, {{ type: "Pot", file: "Obj_Test_" + i, position: {{ x: 1 + i, y: 0, z: 0 }} }});
    await game.frames(1);
    const [link] = actors.list({{ type: "Player", limit: 1 }});
    const refused = [];
    for (let i = 0; i < 20; i++) {{
      const [pot] = actors.list({{ file: "Obj_Test_" + i, limit: 1 }});
      let made;
      try {{ made = actors.attach(pot.actor, link.actor, {{ bone: "Head" }}); }}
      catch (e) {{ made = String(e?.message ?? e); }}
      if (made !== true) refused.push([i, made]);
      game.holdActor("pot" + i);
      await game.frames(2);
      if (actors.attached(pot.actor)) refused.push([i, "still attached"]);
    }}
    assert.deepEqual(refused, [], "every attach took a slot: " + JSON.stringify(refused.slice(0, 2)));
  }},
  "a mod at its 16 attaches another in the update that sees one ended by the game": async (game, assert) => {{
    game.enterMap("test-field").setPlayer({{ life: 12, position: {{ x: 0, y: 0, z: 0 }} }})
      .setActor("link", {{ type: "Player", life: 12, maxLife: 12, position: {{ x: 0, y: 0, z: 0 }} }});
    for (let i = 0; i < 17; i++)
      game.setActor("pot" + i, {{ type: "Pot", file: "Obj_Test_" + i, position: {{ x: 1 + i, y: 0, z: 0 }} }});
    await game.frames(1);
    const [link] = actors.list({{ type: "Player", limit: 1 }});
    const pot = (i) => actors.list({{ file: "Obj_Test_" + i, limit: 1 }})[0].actor;
    for (let i = 0; i < 16; i++)
      assert.equal(actors.attach(pot(i), link.actor, {{ bone: "Head" }}), true, "pot " + i);
    await game.frames(2);
    assert.equal(game.attached.live.length, 16, "all 16 bound");
    const first = pot(0), next = pot(16);
    let got = null;
    const sub = update.on(() => {{
      if (got === null && !actors.attached(first)) {{
        try {{ got = actors.attach(next, link.actor, {{ bone: "Head" }}); }}
        catch (e) {{ got = String(e?.message ?? e); }}
      }}
    }});
    game.holdActor("pot0");
    await game.frames(3);
    sub.off();
    assert.equal(got, true, "the attach in that update: " + got);
    assert.ok(game.attached.live.some((a) => a.child === "pot16"), "and the game made its bind");
  }},
}};"#,
            n = game_core::attach::SLOTS + 16
        ),
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "attached and detached past the slots").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "the same with an actor gone each time").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "the game's own bind of each, never detached").status, Status::Passed, "{r:#?}");
    assert_eq!(
        status_of(&r, "a mod at its 16 attaches another in the update that sees one ended by the game").status,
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

/// `actors.direct`: an actor's snapshots name the mod that directs it (`directedBy`) until that mod lets it go, stops, or
/// the actor goes; one mod at a time, 64 actors a mod.
#[test]
fn a_directed_actor_names_its_mod_until_it_is_let_go() {
    let s = Scratch::new("directed");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "M", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["actors.read", "actors.animate", "state.read"] }}"#
        ))
    };
    s.write("t/mod.toml", manifest("local/t"));
    s.write("t/src/main.js", "");
    // (a mod beside the tested one: from the first time it sees the Kokiri directed by another, asks to direct it at
    //  each update, till it does)
    s.write("a/mod.toml", manifest("local/a"));
    s.write(
        "a/src/main.js",
        r#"import actors from "longshot/actors";
import { update } from "longshot/game";
let seen = false, done = false;
update.on(() => {
  const k = done ? undefined : actors.list({ file: "Npc_Kokiri_Boy" })[0];
  seen ||= k?.directedBy === "local/t";
  if (k !== undefined && seen)
    done = actors.direct(k.actor);
});"#,
    );
    s.write(
        "t/test/t.test.js",
        r#"import actors from "longshot/actors";
const put = (game, key, file) =>
  game.setActor(key, { type: "NpcCommon", file, position: { x: 2, y: 0, z: 0 } });
const listed = (file) => actors.list({ file })[0];
export default {
  "told, one mod at a time": async (game, assert) => {
    const a = game.addMod("../a");
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    put(game, "kokiri", "Npc_Kokiri_Boy");
    await game.frames(1);
    const k = listed("Npc_Kokiri_Boy").actor;
    assert.equal(listed("Npc_Kokiri_Boy").directedBy, null, "by nobody");
    assert.equal(actors.letGo(k), false, "not directed by this mod");
    assert.equal(actors.direct(k), true);
    assert.equal(actors.direct(k), true, "asked again: still this mod's");
    assert.equal(actors.info(k).directedBy, "local/t", "info() at once");
    assert.equal(listed("Npc_Kokiri_Boy").directedBy, "local/t", "list() too, asked before in this frame");
    await game.frames(3);
    assert.equal(actors.info(k).directedBy, "local/t", "another mod's call changes nothing");
    assert.equal(listed("Npc_Kokiri_Boy").directedBy, "local/t", "listed before he is let go");
    assert.equal(actors.letGo(k), true, "let go");
    assert.equal(listed("Npc_Kokiri_Boy").directedBy, null, "list() at once");
    await game.frames(2);
    assert.equal(actors.info(k).directedBy, "local/a", "free, so the other mod's now");
    assert.equal(actors.direct(k), false, "not this mod's while the other directs it");
    assert.equal(actors.letGo(k), false, "nor this mod's to let go");
    a.stop();
    await game.frames(1);
    assert.equal(actors.info(k).directedBy, null, "its mod stopped");
  },
  "told the same when nobody listed yet in the frame": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    put(game, "kokiri", "Npc_Kokiri_Boy");
    await game.frames(1);
    const k = listed("Npc_Kokiri_Boy").actor;
    await game.frames(1);
    assert.equal(actors.direct(k), true);
    assert.equal(listed("Npc_Kokiri_Boy").directedBy, "local/t", "the frame's first list()");
    await game.frames(1);
    assert.equal(actors.letGo(k), true);
    assert.equal(listed("Npc_Kokiri_Boy").directedBy, null, "the frame's first list()");
  },
  "ended with the actor; 64 at once": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    for (let n = 0; n < 65; n++) put(game, `k${n}`, `Npc_Test_${n}`);
    await game.frames(1);
    const all = Array.from({ length: 65 }, (_, n) => listed(`Npc_Test_${n}`).actor);
    for (const a of all.slice(0, 64)) assert.equal(actors.direct(a), true);
    assert.throws(() => actors.direct(all[64]), /at most 64/);
    game.removeActor("k0");
    await game.frames(2);
    assert.equal(actors.direct(all[0]), false, "gone");
    assert.equal(actors.direct(all[64]), true, "the one gone counts no more");
  },
};"#,
    );
    passes(&s, "t");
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

/// `player.roll`: a roll asked for begins at Link's next update, the way given or ahead, and its promise says so; given
/// up when the game allows none in 0.1 s, refused outside play and while another waits. `rolling` is the player's
/// own roll's too, and `player.setRollRate` is on his body's animations while he rolls, and then alone.
#[test]
fn a_mod_makes_link_roll_and_sets_his_rolls_rate() {
    let s = Scratch::new("roll");
    s.write(
        "r/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/roller", "name": "Roller", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"],
  "settings": [{ "id": "ask", "type": "text", "label": "Ask", "default": "" }] }"#,
        ),
    );
    // (the test's calls, through a setting; what each answers in the log)
    s.write(
        "r/src/main.js",
        r#"import player from "longshot/player";
import { update } from "longshot/game";
import settings, { changed } from "longshot/settings";
import log from "longshot/log";
const said = (r) => log.info(r.done ? "rolls" : `no: ${r.why}`);
let every = false;
update.on(() => { if (every) player.roll().then(said); });
const does = {
  ahead: () => { player.roll().then(said); },
  right: () => { player.roll(90).then(said); },
  back: () => { player.roll(540).then(said); },
  twice: () => { player.roll(0).then(said); player.roll(0).then(said); },
  nan: () => { player.roll(NaN).then(said); },
  none: () => { player.roll(undefined).then(said); },
  each: () => { every = true; },
  fast: () => { log.info(`rate ${player.setRollRate(2)}`); },
  wild: () => { player.setRollRate(5); },
  clear: () => { log.info(`clear ${player.clearRollRate()}`); },
  state: () => { log.info(`rolling ${player.state()?.rolling}`); },
};
changed.on(() => {
  const ask = settings.get("ask");
  if (!does[ask]) return;
  try { does[ask](); } catch (e) { log.info(`${e.name}: ${e.message}`); }
});
"#,
    );
    s.write(
        "r/test/t.test.js",
        r#"let seen = 0;
const said = (game) => { const l = game.logs.map((x) => x.text).slice(seen); seen += l.length; return l; };
const ask = async (game, what, frames = 3) => {
  game.setSetting("ask", what);
  await game.frames(frames);
  game.setSetting("ask", "");
  await game.frames(1);
  return said(game);
};
const play = async (game) => {
  seen = 0;
  await game.frames(1);
  game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
  await game.frames(1);
  said(game);
};
const rates = (game) => game.animation("Player").slots.map((s) => s.rate).slice(0, 6);
export default {
  "he rolls the way given, or ahead": async (game, assert) => {
    await play(game);
    assert.equal(game.roll, null);
    assert.deepEqual(await ask(game, "state"), ["rolling false"]);
    assert.deepEqual(await ask(game, "right"), ["rolls"]);
    assert.deepEqual(game.roll, { direction: 90 });
    assert.deepEqual(await ask(game, "state"), ["rolling true"]);
    game.setRolling(false);
    assert.deepEqual(await ask(game, "ahead"), ["rolls"]);
    assert.deepEqual(game.roll, { direction: 0 });
    game.setRolling(false);
    assert.deepEqual(await ask(game, "back"), ["rolls"]);
    assert.equal(Math.abs(game.roll.direction), 180, "540 degrees is half a turn");
    game.setRolling(false);
    assert.deepEqual(await ask(game, "state"), ["rolling false"]);
  },
  "refused, given up": async (game, assert) => {
    seen = 0;
    await game.frames(1);
    assert.deepEqual(await ask(game, "ahead"), ["no: Link is not in play (a menu, an event, a load)"]);
    await play(game);
    assert.deepEqual(await ask(game, "nan"),
      ["ArgumentError: longshot/player roll(): argument 1 (direction) of player.roll must be a finite number, not a number"]);
    assert.deepEqual(await ask(game, "twice"), ["no: another roll is asked for already", "rolls"]);
    game.setRolling(false);
    game.allowRoll(false);
    assert.deepEqual(await ask(game, "ahead", 3), [], "it waits for the game");
    await game.frames(10);
    assert.deepEqual(said(game), ["no: the game did not let Link roll now"]);
    // (over a movie he is still updated: given up in it, answered once play is back, with the reason from then)
    for (const mode of ["paused", "movie"]) {
      assert.deepEqual(await ask(game, "ahead", 1), []);
      game.setState({ mode });
      await game.frames(1);
      game.setState({ mode: "play" });
      await game.frames(3);
      assert.deepEqual(said(game), ["no: Link is not in play (a menu, an event, a load)"], `${mode} while it waits`);
    }
    game.allowRoll(true);
    await game.frames(5);
    assert.equal(game.roll, null, "given up: no roll comes later");
    assert.deepEqual(await ask(game, "none"), ["rolls"], "undefined is left out");
    game.setRolling(false);
    // (each frame longer than its whole wait: it still waits for his second update)
    game.allowRoll(false);
    game.setSetting("ask", "ahead");
    await game.frames(2, { dt: 0.2 });
    game.allowRoll(true);
    await game.frames(2, { dt: 0.2 });
    assert.deepEqual(said(game), ["rolls"], "frames longer than its wait: his updates count too");
    game.setSetting("ask", "");
    game.setRolling(false);
    await game.frames(1);
    // (a slow frame before the call is none of its wait: 0.05 s after it, he may roll)
    game.allowRoll(false);
    game.setSetting("ask", "ahead");
    await game.frames(1, { dt: 0.2 });
    await game.frames(3);
    assert.deepEqual(said(game), [], "it waits still");
    game.allowRoll(true);
    await game.frames(2);
    assert.deepEqual(said(game), ["rolls"], "asked in a slow frame");
    game.setSetting("ask", "");
    game.setRolling(false);
    await game.frames(1);
    game.setPlayer({ life: 0 });
    assert.deepEqual(await ask(game, "ahead"), ["no: Link has no health left"]);
  },
  "asked every frame, each call is answered": async (game, assert) => {
    await play(game);
    game.allowRoll(false);
    game.setSetting("ask", "each");
    await game.frames(3);
    game.allowRoll(true);
    await game.frames(20);
    const all = said(game);
    assert.ok(all.includes("rolls"), "one began");
    assert.ok(all.length >= 19, `an answer for each: ${all.length}`);
  },
  "his rolls' rate": async (game, assert) => {
    await play(game);
    assert.deepEqual(await ask(game, "wild"),
      ["ArgumentError: longshot/player setRollRate(): the roll rate is from 0.25 to 4, given 5"]);
    assert.deepEqual(await ask(game, "fast"), ["rate true"]);
    assert.deepEqual(rates(game), [1, 1, 1, 1, 1, 1], "he does not roll");
    game.setRolling(true);
    await game.frames(2);
    assert.deepEqual(game.roll, { direction: null });
    assert.deepEqual(await ask(game, "state"), ["rolling true"], "the player's own roll");
    assert.deepEqual(rates(game), [2, 2, 2, 2, 1, 1]);
    game.setRolling(false);
    await game.frames(2);
    assert.deepEqual(rates(game), [1, 1, 1, 1, 1, 1]);
    game.setRolling(true);
    await game.frames(2);
    assert.deepEqual(await ask(game, "clear"), ["clear true"]);
    assert.deepEqual(rates(game), [1, 1, 1, 1, 1, 1], "cleared in the middle of a roll");
    assert.deepEqual(await ask(game, "clear"), ["clear false"]);
  },
};"#,
    );
    passes(&s, "r");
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

/// The camera's two switches (`camera.setAutoTurn`, `camera.setLockOnMode`), as the game's camera reads them: each mod's
/// ask stands until it takes it away, is stopped or loses the permission, and the mods' asks stand together.
#[test]
fn the_cameras_switches_stand_while_a_mod_that_may_asks() {
    let s = Scratch::new("camera-switches");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "Switches", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["camera.write"],
  "requires": ["camera.setAutoTurn", "camera.setLockOnMode"],
  "settings": [{{ "id": "still", "type": "toggle", "label": "Still", "default": false }},
    {{ "id": "free", "type": "toggle", "label": "Free", "default": false }}] }}"#
        ))
    };
    s.write("switches/mod.toml", manifest("local/switches"));
    s.write(
        "switches/src/main.js",
        r#"import camera from "longshot/camera";
import settings, { changed } from "longshot/settings";
changed.on(() => {
  camera.setAutoTurn(!settings.get("still"));
  camera.setLockOnMode(settings.get("free") ? "free" : "game");
});
"#,
    );
    // (a mod beside it, asking for both from its start)
    s.write("other/mod.toml", manifest("local/other"));
    s.write(
        "other/src/main.js",
        r#"import camera from "longshot/camera";
camera.setAutoTurn(false);
camera.setLockOnMode("free");
"#,
    );
    s.write(
        "switches/test/t.test.js",
        r#"import camera from "longshot/camera";
const now = (game) => [game.camera.autoTurn, game.camera.lockOnMode];
export default {
  "each its own, and the game's again": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    assert.deepEqual(now(game), [true, "game"]);
    game.setSetting("still", true);
    await game.frames(2);
    assert.deepEqual(now(game), [false, "game"]);
    game.setSetting("free", true);
    game.setSetting("still", false);
    await game.frames(2);
    assert.deepEqual(now(game), [true, "free"]);
    game.setSetting("free", false);
    await game.frames(2);
    assert.deepEqual(now(game), [true, "game"]);
    assert.throws(() => camera.setLockOnMode("off"), "ArgumentError");
  },
  "two mods, a stop and a permission taken back": async (game, assert) => {
    const other = game.addMod("../other");
    game.enterMap("test-field");
    game.setSetting("still", true);
    await game.frames(2);
    assert.deepEqual(now(game), [false, "free"]);
    game.setSetting("still", false);
    await game.frames(2);
    assert.deepEqual(now(game), [false, "free"], "the other mod's ask stands");
    game.setSetting("still", true);
    other.stop();
    await game.frames(2);
    assert.deepEqual(now(game), [false, "game"], "its stop gives back what no other asks");
    game.revoke("camera.write");
    await game.frames(2);
    assert.deepEqual(now(game), [true, "game"], "no ask counts without the permission");
    game.stop();
    await game.frames(2);
    assert.deepEqual(now(game), [true, "game"]);
  },
};"#,
    );
    passes(&s, "switches");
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

/// `player.setAttentionDirection` and `player.clearAttentionDirection` through the script API.
#[test]
fn attention_direction_through_the_api() {
    let s = Scratch::new("attention-direction");
    s.write(
        "attn/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/attn", "name": "Attn", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"] }"#,
        ),
    );
    s.write("attn/src/main.js", "");
    s.write(
        "attn/test/t.test.js",
        r#"import player from "longshot/player";
export default {
  "set, update, clear, and stop release": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    assert.equal(game.attentionDirection, null);
    player.setAttentionDirection(90);
    await game.frames(1);
    assert.equal(Math.round(game.attentionDirection), 90);
    player.setAttentionDirection(-45);
    await game.frames(1);
    assert.equal(Math.round(game.attentionDirection), -45);
    player.clearAttentionDirection();
    await game.frames(1);
    assert.equal(game.attentionDirection, null);
    player.setAttentionDirection(180);
    await game.frames(1);
    assert.equal(Math.round(Math.abs(game.attentionDirection)), 180);
    game.stop();
    await game.frames(1);
    assert.equal(game.attentionDirection, null);
  },
};"#,
    );
    passes(&s, "attn");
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

#[test]
fn grapple_rules_only_change_selected_surface_rejections() {
    let s = a_mod(
        "grapple-bounces",
        r#"import { has } from "longshot";
import { grappleBounces } from "longshot/rules";
import { update } from "longshot/game";
import { get } from "longshot/settings";
import log from "longshot/log";
if (has("rules.grappleBounces.add")) {
  for (const bad of [{}, { hookshot: false, longshot: false }]) {
    try { grappleBounces.add(bad); } catch (e) { log.info(e.name); }
  }
  let first = grappleBounces.add({ hookshot: true });
  grappleBounces.add({ longshot: true });
  try { grappleBounces.add({ hookshot: true }); } catch (e) { log.info(e.name); }
  update.on(() => {
    if (get("warn_at") === 2 && first) { first.remove(); first = null; }
  });
} else {
  log.info("no bounce site");
}"#,
        r#"export default {
  "missing": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    assert.ok(game.logs.some((l) => l.text === "no bounce site"));
    assert.equal(game.grappleContact("hookshot"), false);
    assert.equal(game.grappleContact("hookshot", { result: "latch" }), true);
  },
  "rules": async (game, assert) => {
    game.allowGrappleBounces().enterMap("test-field");
    await game.frames(2);
    const errors = game.logs.map((l) => l.text).filter((t) => t === "ArgumentError" || t === "LimitError");
    assert.deepEqual(errors, ["ArgumentError", "ArgumentError", "LimitError"]);
    const hook = (o) => game.grappleContact("hookshot", o);
    const long = (o) => game.grappleContact("longshot", o);
    assert.deepEqual([hook(), long()], [true, true]);
    for (const result of ["miss", "outOfRange", "blocked", "cancel", "interaction"]) {
      assert.equal(hook({ result }), false);
      assert.equal(long({ result }), false);
    }
    assert.equal(hook({ link: false }), false);
    assert.ok(hook({ result: "latch", link: false }));
    game.setSetting("warn_at", 2);
    await game.frames(2);
    assert.equal(hook(), false);
    assert.ok(long());
    game.revoke("state.write");
    await game.frames(2);
    assert.equal(long(), false);
  },
  "restoring a grant does not restore old rules": async (game, assert) => {
    game.allowGrappleBounces().enterMap("test-field");
    await game.frames(2);
    assert.ok(game.grappleContact("hookshot"));
    game.revoke("state.write").grant("state.write");
    await game.frames(1);
    assert.equal(game.grappleContact("hookshot"), false);
    assert.equal(game.grappleContact("longshot"), false);
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#""entry":"#, r#""multiplayer":"all", "entry":"#)
        .replace(r#"["state.read", "ui.hud"]"#, r#"["state.read", "state.write"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (3, 0, 0), "{r:#?}");
}

#[test]
fn grapple_extreme_overrides_only_the_requested_tool_and_releases_the_slider() {
    let s = a_mod(
        "grapple-extreme",
        r#"import { has } from "longshot";
import { grappleReach } from "longshot/rules";
import { update } from "longshot/game";
import { get } from "longshot/settings";
if (has("rules.grappleReach.addExtreme")) {
    grappleReach.add({ hookshot: 190, longshot: 245 });
    let far = grappleReach.addExtreme({ longshot: true });
    update.on(() => {
        if (get("warn_at") === 2 && far) { far.remove(); far = null; }
    });
}"#,
        r#"export default {
  "restore": async (game, assert) => {
    game.allowGrappleReach().enterMap("test-field");
    await game.frames(2);
    assert.equal(game.grappleReach("hookshot"), 190);
    assert.equal(game.grappleReach("longshot"), 1000);
    game.setSetting("warn_at", 2);
    await game.frames(3);
    assert.equal(game.grappleReach("longshot"), 245);
    game.revoke("state.write");
    await game.frames(2);
    assert.equal(game.grappleReach("longshot"), 100);
    assert.equal(game.grappleReach("hookshot"), 100);
    assert.equal(game.faults.length, 0);
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#""entry":"#, r#""multiplayer":"all", "entry":"#)
        .replace(r#"["state.read", "ui.hud"]"#, r#"["state.read", "state.write"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (1, 0, 0), "{r:#?}");
}

#[test]
fn grapple_reach_is_per_tool_bounded_and_independent_of_bounce_rules() {
    let s = a_mod(
        "grapple-reach",
        r#"import { has } from "longshot";
import { grappleReach, grappleBounces } from "longshot/rules";
import { update } from "longshot/game";
import { get } from "longshot/settings";
import log from "longshot/log";
if (has("rules.grappleReach.add")) {
  for (const bad of [{}, { hookshot: 99 }, { longshot: 301 }, { hookshot: 200, longshot: 0 }, { hookshot: 111.5 }]) {
    try { grappleReach.add(bad); } catch (e) { log.info("invalid"); }
  }
  let first = grappleReach.add({ hookshot: 300, longshot: 100 });
  grappleReach.add({ hookshot: 150, longshot: 177 });
  try { grappleReach.add({ longshot: 230 }); } catch (e) { log.info(e.name); }
  if (has("rules.grappleBounces.add")) {
    grappleBounces.add({ hookshot: true });
    grappleBounces.add({ longshot: true });
  }
  update.on(() => {
    if (get("warn_at") === 2 && first) { first.remove(); first = null; }
  });
} else {
  log.info("unavailable");
}"#,
        r#"export default {
  "only bounces": async (game, assert) => {
    game.allowGrappleBounces().enterMap("test-field");
    await game.frames(2);
    assert.ok(game.logs.some(l => l.text === "unavailable"));
    assert.equal(game.grappleReach("hookshot"), 100);
  },
  "only reach": async (game, assert) => {
    game.allowGrappleReach().enterMap("test-field");
    await game.frames(2);
    assert.equal(game.logs.filter(l => l.text === "invalid").length, 5);
    assert.ok(game.logs.some(l => l.text === "LimitError"));
    assert.equal(game.grappleContact("hookshot"), false);
    assert.equal(game.grappleReach("hookshot"), 300);
    assert.equal(game.grappleReach("longshot"), 177);
    game.setSetting("warn_at", 2);
    await game.frames(2);
    assert.equal(game.grappleReach("hookshot"), 150);
    assert.equal(game.grappleReach("longshot"), 177);
  },
  "independent quotas and permission withdrawal": async (game, assert) => {
    game.allowGrappleBounces().allowGrappleReach().enterMap("test-field");
    await game.frames(2);
    assert.ok(game.grappleContact("hookshot"));
    assert.ok(game.grappleContact("longshot"));
    assert.equal(game.grappleReach("hookshot"), 300);
    game.revoke("state.write").grant("state.write");
    await game.frames(1);
    assert.equal(game.grappleReach("hookshot"), 100);
    assert.equal(game.grappleReach("longshot"), 100);
    assert.equal(game.grappleContact("hookshot"), false);
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#""entry":"#, r#""multiplayer":"all", "entry":"#)
        .replace(r#"["state.read", "ui.hud"]"#, r#"["state.read", "state.write"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (3, 0, 0), "{r:#?}");
}

#[test]
fn grapple_runner_loses_its_rules_when_the_tested_mod_restarts() {
    check_grapple_runner("script", true);
}

#[test]
fn grapple_runner_loses_its_rules_when_a_mod_without_code_restarts() {
    check_grapple_runner("plain", false);
}

fn check_grapple_runner(parent: &str, with_code: bool) {
    let s = Scratch::new(&format!("grapple-runner-{parent}"));
    let manifest = |id: &str, code: bool| {
        let entry = if code { r#""runtime": "js", "entry": "main.js","# } else { "" };
        crate::testing::toml_of(&format!(
            r#"{{ "id": "local/{id}", "name": "Grapple", "version": "0.1.0", "api": "0.1", {entry}
  "multiplayer": "all", "permissions": ["state.read", "state.write", "storage"],
  "settings": [{{ "id": "strength", "type": "slider", "label": "Strength", "min": 1, "max": 5, "step": 1,
                 "default": 1 }}] }}"#
        ))
    };
    s.write("hook/mod.toml", manifest("hook", true));
    s.write(
        "hook/main.js",
        r#"import { grappleBounces } from "longshot/rules";
grappleBounces.add({ hookshot: true });"#,
    );
    s.write("root/mod.toml", manifest(parent, with_code));
    if with_code {
        s.write("root/main.js", "export {};");
    }
    s.write(
        "root/test/runner.test.js",
        r#"import permissions from "longshot/permissions";
import { grappleBounces } from "longshot/rules";
export default {
  "runner rules do not survive a lost grant": async (game, assert) => {
    game.allowGrappleBounces().enterMap("test-field");
    game.addMod("../hook");
    await game.frames(2);
    const tools = () => ["hookshot", "longshot"].map(tool => game.grappleContact(tool));
    const add = () => grappleBounces.add({ longshot: true });
    assert.ok(permissions.has("state.write"));
    const old = add();
    const another = add();
    assert.throws(add, /two grapple rules/);
    await game.frames(1);
    assert.deepEqual(tools(), [true, false], "only loaded mods publish their rules");
    await game.turnOff();
    assert.equal(permissions.has("state.write"), false);
    assert.throws(add, /state\.write/);
    game.input.setPad({});
    await game.press("b", 2);
    assert.equal(permissions.has("input.write"), false, "only the setup call holds input.write");
    assert.deepEqual(tools(), [true, false], "the other owner keeps Hookshot");
    await game.turnOn();
    assert.ok(permissions.has("state.write"));
    assert.equal(old.remove(), false, "stale runner grapple handle survived the parent restart");
    const fresh = add();
    const second = add();
    assert.throws(add, /two grapple rules/);
    assert.equal(another.remove(), false);
    game.revoke("state.write").grant("state.write");
    await game.frames(1);
    assert.equal(fresh.remove(), false);
    assert.equal(second.remove(), false);
    assert.ok(add().remove());
    assert.deepEqual(tools(), [true, false]);
  },
  "runner rules expire on hot reload even without a script entry": async (game, assert) => {
    game.seedStorage("profile", { note: "kept" });
    game.allowGrappleBounces().enterMap("test-field");
    game.addMod("../hook");
    await game.frames(2);
    game.setSetting("strength", 3);
    const add = () => grappleBounces.add({ longshot: true });
    const first = add();
    const second = add();
    assert.throws(add, /two grapple rules/);
    const check = () => {
      assert.ok(permissions.has("storage") && permissions.has("state.read") && permissions.has("state.write"));
      assert.equal(game.storedData("profile").note, "kept");
      assert.equal(game.setting("strength"), 3);
      assert.ok(game.grappleContact("hookshot"), "the other owner keeps Hookshot");
      assert.equal(game.grappleContact("longshot"), false);
    };
    await game.frames(1);
    check();
    const before = game.reloads;
    await game.hotReload();
    assert.equal(game.reloads, before + 1);
    await game.frames(1);
    check();
    assert.equal(first.remove(), false, "runner handle survived hot reload");
    assert.equal(second.remove(), false);
    const fresh = add();
    const another = add();
    assert.throws(add, /two grapple rules/);
    assert.ok(fresh.remove() && another.remove());
  },
};"#,
    );
    passes(&s, "root");
}

#[test]
fn grapple_selection_of_a_running_companion_survives_a_fresh_game() {
    let s = Scratch::new("grapple-fresh");
    for id in ["root", "hook"] {
        s.write(
            &format!("{id}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "local/{id}", "name": "Grapple", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"] }}"#
            )),
        );
    }
    s.write("root/main.js", "export {};");
    s.write(
        "hook/main.js",
        r#"import { grappleBounces } from "longshot/rules";
grappleBounces.add({ hookshot: true });"#,
    );
    s.write(
        "root/test/fresh.test.js",
        r#"export default {
  "only the companion selected Hookshot": async (game, assert) => {
    game.allowGrappleBounces().enterMap("test-field");
    const feature = "rules.grappleBounces.add";
    const hook = game.addMod("../hook");
    await game.frames(2);
    assert.ok(hook.started && !hook.stopped);
    assert.ok(game.grappleContact("hookshot"));
    assert.equal(game.grappleContact("longshot"), false);
    game.fresh().allowGrappleBounces().enterMap("test-field");
    assert.equal(game.grappleContact("hookshot"), false, "the world starts empty");
    await game.frames(2);
    assert.ok(game.hasFeature(feature));
    assert.equal(game.mod("local/hook"), hook);
    assert.ok(hook.started && !hook.stopped, "the companion is still running");
    assert.ok(game.grappleContact("hookshot"), "fresh lost the running companion's Hookshot");
    assert.equal(game.grappleContact("longshot"), false);
    game.fresh().enterMap("test-field");
    await game.frames(2);
    assert.equal(game.hasFeature(feature), false);
    assert.equal(game.grappleContact("hookshot"), false);
    game.allowGrappleBounces();
    await game.frames(2);
    assert.ok(game.grappleContact("hookshot"));
    hook.stop();
    await game.frames(2);
    assert.equal(game.grappleContact("hookshot"), false);
  },
};"#,
    );
    passes(&s, "root");
}

#[test]
fn grapple_rules_are_withdrawn_only_for_the_owner_revoked_or_stopped() {
    let s = Scratch::new("grapple-owners");
    for (id, rule) in [("both", "{ hookshot: true, longshot: true }"), ("hook", "{ hookshot: true }")] {
        s.write(
            &format!("{id}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "local/{id}", "name": "Grapple", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "multiplayer": "all", "permissions": ["state.read", "state.write"] }}"#
            )),
        );
        s.write(
            &format!("{id}/src/main.js"),
            format!(
                r#"import {{ grappleBounces }} from "longshot/rules";
grappleBounces.add({rule});"#
            ),
        );
    }
    s.write(
        "both/test/owners.test.js",
        r#"export default {
  "a shared selection stays until its last owner stops": async (game, assert) => {
    game.allowGrappleBounces().enterMap("test-field");
    const hook = game.addMod("../hook");
    const selections = () => ["hookshot", "longshot"].map(tool => game.grappleContact(tool));
    await game.frames(2);
    assert.deepEqual(selections(), [true, true]);
    game.revoke("state.write");
    await game.frames(2);
    assert.deepEqual(selections(), [true, false]);
    hook.stop();
    await game.frames(2);
    assert.deepEqual(selections(), [false, false]);
    assert.ok(game.grappleContact("hookshot", { result: "latch" }));
    assert.equal(game.grappleContact("longshot", { result: "miss" }), false);
  },
};"#,
    );
    passes(&s, "both");
}

/// `gfx.particles` through the script API: an effect's name is replaced or hidden from the next frame, a pattern takes
/// what it matches, the later mod in the load order wins (of one mod's, the rule made later), and a release or a stop
/// gives the game's own back; bad names are refused (#4221).
#[test]
fn the_particle_rules_replace_and_hide_effects_by_name() {
    let s = Scratch::new("particles");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "Fx", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["gfx.particles"] }}"#
        ))
    };
    s.write("fx/mod.toml", manifest("local/fx"));
    s.write("fx/src/main.js", "export {};\n");
    s.write("other/mod.toml", manifest("local/other"));
    // (a mod beside it, earlier in the load order (added before the first frame, so started first): every hit's
    //  sparks its own)
    s.write(
        "other/src/main.js",
        r#"import gfx from "longshot/gfx";
gfx.particles.replace("RctHit_*", "Other_Spark");
"#,
    );
    s.write(
        "fx/test/t.test.js",
        r#"import gfx from "longshot/gfx";
import { has } from "longshot";
export default {
  "replaced, hidden and given back": async (game, assert) => {
    const other = game.addMod("../other");
    await game.frames(2);
    assert.ok(has("gfx.particles.replace") && has("gfx.particles.hide"), "here in the fake game's build");
    assert.equal(game.particleName("RctHit_Damage"), "Other_Spark", "the other mod's rule");
    assert.equal(game.particleName("Wpn_Swing"), "Wpn_Swing", "a name no rule takes: the game's own");
    const hit = gfx.particles.replace("RctHit_Damage", "Wpn_Sword_Spark");
    const smoke = gfx.particles.hide("Enm_*_Die_Smoke");
    assert.equal(game.particleName("RctHit_Damage"), "Other_Spark", "from the next frame");
    await game.frames(1);
    assert.equal(game.particleName("RctHit_Damage"), "Wpn_Sword_Spark", "this mod, later in the load order, wins");
    assert.equal(game.particleName("RctHit_Guard"), "Other_Spark", "the other's pattern takes what this one leaves");
    assert.equal(game.particleName("Enm_Octarock_Die_Smoke"), "", "hidden by the pattern: the empty text");
    assert.equal(game.particleName("Enm_Die_Smoke"), "Enm_Die_Smoke", "the pattern needs both its underscores");
    // (of one mod's, the later wins)
    const all = gfx.particles.replace("RctHit_*", "Any_Spark");
    await game.frames(1);
    assert.equal(game.particleName("RctHit_Damage"), "Any_Spark", "the later rule of the mod's");
    assert.equal(game.particleName("RctHit_Guard"), "Any_Spark");
    // (the fake game makes no effect: nothing missed; a hide misses nothing ever)
    assert.equal(all.unplayed(), 0);
    assert.equal(smoke.unplayed(), 0);
    all.release();
    all.release();
    assert.throws(() => all.unplayed(), { name: "StaleHandleError" });
    await game.frames(1);
    assert.equal(game.particleName("RctHit_Damage"), "Wpn_Sword_Spark", "released: the one before again");
    assert.equal(game.particleName("RctHit_Guard"), "Other_Spark");

    other.stop();
    await game.frames(1);
    assert.equal(game.particleName("RctHit_Guard"), "RctHit_Guard", "the other mod stopped: its rules gone");
    assert.equal(game.particleName("RctHit_Damage"), "Wpn_Sword_Spark", "this mod's stand");

    hit.release();
    smoke.release();
    await game.frames(1);
    assert.equal(game.particleName("RctHit_Damage"), "RctHit_Damage", "all released: the game's own");
    assert.equal(game.particleName("Enm_Octarock_Die_Smoke"), "Enm_Octarock_Die_Smoke");

    for (const bad of ["", "*", "**", "a\tb", "x".repeat(64), "a*b*c*d*e*f*g*h*i*j"]) {
      assert.throws(() => gfx.particles.hide(bad), /printable ASCII characters/, `hide(${JSON.stringify(bad)}) refused`);
    }
    for (const bad of ["", "A_*", "x".repeat(64)]) {
      assert.throws(() => gfx.particles.replace("A", bad), /effect's name/, `to ${JSON.stringify(bad)} refused`);
    }
    // (the game plays nothing for a name that begins so: a hide by another name)
    for (const blank of ["@Blank", "@Blanket"]) {
      assert.throws(() => gfx.particles.replace("A", blank), /gfx[.]particles[.]hide/, `to ${blank} refused`);
    }
    // (a mod's 256 at once)
    const many = [];
    for (let i = 0; i < 256; i++) many.push(gfx.particles.hide(`Many_${i}`));
    assert.throws(() => gfx.particles.hide("Many_256"), /at most 256/, "the mod's limit");
    for (const r of many) r.release();
    gfx.particles.hide("Many_256").release();
  },
  "a new game keeps no name or rule of the last": async (game, assert) => {
    await game.frames(2);
    assert.equal(game.particleName("Enm_A"), "Enm_A", "no rule of the test before");
    // (a name first given here, and one again after `fresh`: each world's memory is new)
    gfx.particles.replace("Enm_*", "Second_Test");
    await game.frames(1);
    assert.equal(game.particleName("Enm_A"), "Second_Test");
    await game.fresh();
    await game.frames(2);
    assert.equal(game.particleName("Enm_A"), "Enm_A", "no rule of the session before");
    gfx.particles.replace("Enm_*", "After_Fresh");
    await game.frames(1);
    assert.equal(game.particleName("Enm_A"), "After_Fresh");
  },
};"#,
    );
    passes(&s, "fx");
}

/// `gfx.setPost` through the script API: every handle's numbers multiply, this mod's and another's, a `set` changes what
/// it names, a refused call changes nothing, and a release or a stop gives the game's own back.
#[test]
fn the_screen_effects_are_softened_and_given_back() {
    let s = Scratch::new("setpost");
    let manifest = |id: &str| {
        crate::testing::toml_of(&format!(
            r#"{{ "id": "{id}", "name": "Post", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["gfx.post"] }}"#
        ))
    };
    s.write("post/mod.toml", manifest("local/post"));
    s.write("post/src/main.js", "export {};\n");
    s.write("other/mod.toml", manifest("local/other"));
    s.write(
        "other/src/main.js",
        r#"import gfx from "longshot/gfx";
gfx.setPost({ vignette: 0.5, defeatFilter: 0 });
"#,
    );
    s.write(
        "post/test/t.test.js",
        r#"import gfx from "longshot/gfx";
import { has } from "longshot";
const own = { vignette: 1, depthBlur: 1, edgeBlur: 1, defeatFilter: 1 };
export default {
  "softened, changed and given back": async (game, assert) => {
    assert.deepEqual(game.gfx.post, own);
    const other = game.addMod("../other");
    await game.frames(2);
    assert.ok(has("gfx.setPost"), "here in the fake game's build");
    const theirs = { ...own, vignette: 0.5, defeatFilter: 0 };
    assert.deepEqual(game.gfx.post, theirs, "one left out is the game's own");
    const post = gfx.setPost({ vignette: 0, depthBlur: 0.5, defeatFilter: 1 });
    assert.deepEqual(game.gfx.post, { ...theirs, vignette: 0, depthBlur: 0.5 }, "a 0 of either mod's wins");
    post.set({ vignette: 0.5 });
    const both = { vignette: 0.25, depthBlur: 0.5, edgeBlur: 1, defeatFilter: 0 };
    assert.deepEqual(game.gfx.post, both, "they multiply, and one left out of set() stays");
    for (const bad of [{ vignette: 1, edgeBlur: 1.5 }, { vignette: 1, edgeBlur: NaN }, { vignette: 1, bloom: 0 }]) {
      assert.throws(() => post.set(bad), { name: "ArgumentError" });
      assert.throws(() => gfx.setPost(bad), { name: "ArgumentError" });
    }
    assert.deepEqual(game.gfx.post, both, "refused: nothing changed");
    post.release();
    post.release();
    assert.throws(() => post.set({}), { name: "StaleHandleError" });
    assert.deepEqual(game.gfx.post, theirs, "the other's alone");
    other.stop();
    await game.frames(1);
    assert.deepEqual(game.gfx.post, own, "the game's own again");
  },
  "a mod's handles have an end": async (game, assert) => {
    await game.frames(1);
    const held = [];
    for (let i = 0; i < 8; i++) held.push(gfx.setPost({}));
    assert.throws(() => gfx.setPost({}), /set[(][)]/, "the mod's most");
    for (const h of held) h.release();
    gfx.setPost({ edgeBlur: 0 }).release();
    assert.deepEqual(game.gfx.post, own, "released: room for more, and the game's own");
  },
};"#,
    );
    passes(&s, "post");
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

/// The presses on a mod's title entry: A, left and right (the stick's too) come to the mod and not to the game while it
/// has the focus, B only with the capture on, and nothing once the focus left.
#[test]
fn a_title_entry_hears_its_presses_only_while_it_has_the_focus() {
    let s = a_mod(
        "title-entry",
        r#"import { titleMenu } from "longshot/game";
const heard = ["-"];
const show = () => titleMenu.setEntry(heard.join(" "));
titleMenu.entryPressed.on(({ button }) => {
  heard.push(button);
  if (button === "right") titleMenu.setCapture(true);
  show();
});
titleMenu.entryFocusChanged.on(({ focused }) => { heard.push(focused ? "on" : "off"); show(); });
show();"#,
        r#"export default {
  "presses": async (game, assert) => {
    let focused = false;
    const frames = async (n) => { for (let i = 0; i < n; i++) { game.titleMenu.list(true, focused); await game.frames(1); } };
    // (held for three frames and let go: whether the game read it)
    const press = async (button) => {
      game.input.setPad({ buttons: { [button]: true } });
      await frames(3);
      const read = game.input.gameReads.buttons[button];
      game.input.setPad({ buttons: { [button]: false } });
      await frames(2);
      return read;
    };
    game.input.setPad({});
    await frames(2);
    assert.equal(await press("a"), true, "the game's: another row has the focus");
    assert.equal(game.titleMenu.label, "-");
    focused = true;
    await frames(2);
    assert.equal(await press("a"), false, "kept from the game");
    assert.equal(await press("dpadLeft"), false);
    assert.equal(await press("b"), true, "no capture: B is the game's");
    assert.equal(game.titleMenu.label, "- on a left");
    game.input.setPad({ left: { x: 1, y: 0 } });
    await frames(3);
    game.input.setPad({ left: { x: 0, y: 0 } });
    await frames(2);
    assert.equal(await press("b"), false, "the capture on");
    assert.equal(await press("dpadUp"), false);
    assert.equal(game.titleMenu.label, "- on a left right b up");
    game.input.setPad({ left: { x: 0.3, y: -1 }, right: { x: 0, y: 1 } });
    await frames(3);
    assert.deepEqual(game.input.gameReads.left, { x: 0, y: 0 }, "the stick's ways are the entry's");
    assert.equal(game.input.gameReads.right.y, 1, "the right stick is the game's");
    game.input.setPad({ left: { x: 0, y: 0 }, right: { x: 0, y: 0 } });
    await frames(2);
    assert.equal(game.titleMenu.label, "- on a left right b up down");
    focused = false;
    await frames(2);
    assert.equal(await press("a"), true, "the game's again");
    assert.equal(await press("b"), true);
    game.input.setPad({ left: { x: 0, y: 1 } });
    await frames(3);
    assert.equal(game.input.gameReads.left.y, 1, "and the stick");
    game.input.setPad({ left: { x: 0, y: 0 }, buttons: { a: true } });
    await frames(2);
    focused = true;
    await frames(4);
    assert.equal(game.titleMenu.label, "- on a left right b up down off on", "A held from another row is no press");
    game.input.setPad({ buttons: { a: false } });
    await frames(2);
    assert.equal(await press("b"), true, "the capture ended with the focus");
    game.input.setPad({ left: { x: -1, y: 1 } });
    await frames(3);
    assert.deepEqual(game.input.gameReads.left, { x: 0, y: 1 }, "no capture: up and down move the focus");
    game.input.setPad({ left: { x: 0, y: 0 } });
    await frames(2);
    assert.equal(await press("a"), false);
    assert.equal(game.titleMenu.label, "- on a left right b up down off on left a");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""state.read", "ui.hud""#, r#""ui.titlemenu""#)));
    let r = run_dir(&s, None);
    let t = status_of(&r, "presses");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// The left stick's way counts once it is pushed far (0.6), and once until it is back near its rest (0.3): a stick a
/// little askew, or resting at the limit, is no press after press.
#[test]
fn a_title_entrys_stick_counts_from_far_and_until_it_is_back() {
    let s = a_mod(
        "title-entry-stick",
        r#"import { titleMenu } from "longshot/game";
import log from "longshot/log";
titleMenu.entryPressed.on(({ button }) => log.info(`entry ${button}`));
titleMenu.setEntry("Story");"#,
        r#"export default {
  "stick": async (game, assert) => {
    const at = async (x) => {
      game.input.setPad({ left: { x, y: 0 } });
      for (let i = 0; i < 3; i++) { game.titleMenu.list(true, true); await game.frames(1); }
      return game.logs.filter((l) => l.text.startsWith("entry ")).length;
    };
    assert.equal(await at(0), 0);
    assert.equal(await at(0.5), 0, "a little askew");
    assert.equal(await at(-0.5), 0, "the other way");
    assert.equal(await at(0.7), 1, "pushed");
    assert.equal(await at(0.5), 1, "on its way back");
    assert.equal(await at(0.7), 1, "still the same push");
    assert.equal(await at(0), 1);
    assert.equal(await at(0.7), 2, "pushed again");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""state.read", "ui.hud""#, r#""ui.titlemenu""#)));
    let r = run_dir(&s, None);
    let t = status_of(&r, "stick");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// What the entry kept from the game is let go before the game reads it again: a B that cancels the choice, a stick pushed
/// up that ends it, an A on which the mod removes its entry are no press of the game's.
#[test]
fn a_press_that_ends_the_entrys_choice_is_kept_until_it_is_let_go() {
    let s = a_mod(
        "title-entry-kept",
        r#"import { titleMenu } from "longshot/game";
titleMenu.entryPressed.on(({ button }) => {
  if (button === "a") titleMenu.removeEntry();
  else titleMenu.setCapture(button === "right");
});
titleMenu.setEntry("Story");"#,
        r#"export default {
  "kept": async (game, assert) => {
    const frames = async (n) => { for (let i = 0; i < n; i++) { game.titleMenu.list(true, true); await game.frames(1); } };
    const reads = () => game.input.gameReads;
    const choose = async () => {
      game.input.setPad({ buttons: { dpadRight: true } });
      await frames(2);
      game.input.setPad({ buttons: { dpadRight: false } });
      await frames(2);
    };
    game.input.setPad({});
    await frames(3);
    await choose();
    game.input.setPad({ buttons: { b: true } });
    for (let i = 0; i < 5; i++) { await frames(1); assert.equal(reads().buttons.b, false, `B cancels, frame ${i}`); }
    game.input.setPad({ buttons: { b: false } });
    await frames(2);
    game.input.setPad({ buttons: { b: true } });
    await frames(2);
    assert.equal(reads().buttons.b, true, "let go and pressed again: the game's");
    game.input.setPad({ buttons: { b: false } });
    await frames(2);
    await choose();
    game.input.setPad({ left: { x: 0, y: 1 } });
    for (let i = 0; i < 5; i++) { await frames(1); assert.equal(reads().left.y, 0, `up ends it, frame ${i}`); }
    game.input.setPad({ left: { x: 0, y: 0.5 } });
    await frames(3);
    assert.equal(reads().left.y, 0, "on its way back");
    game.input.setPad({ left: { x: 0, y: 0 } });
    await frames(2);
    game.input.setPad({ left: { x: 0, y: 1 } });
    await frames(3);
    assert.equal(reads().left.y, 1, "pushed again: the game's");
    game.input.setPad({ left: { x: 0, y: 0 } });
    await frames(2);
    game.input.setPad({ buttons: { a: true } });
    for (let i = 0; i < 5; i++) { await frames(1); assert.equal(reads().buttons.a, false, `A removes it, frame ${i}`); }
    assert.equal(game.titleMenu.label, null);
    game.input.setPad({ buttons: { a: false } });
    await frames(2);
    game.input.setPad({ buttons: { a: true } });
    await frames(2);
    assert.equal(reads().buttons.a, true, "the game's again");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""state.read", "ui.hud""#, r#""ui.titlemenu""#)));
    let r = run_dir(&s, None);
    let t = status_of(&r, "kept");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// A button that is an action's and a press on the mod's title entry: the input's event first, then the entry's, and an
/// entry the action's listener removed hears nothing.
#[test]
fn a_title_entrys_press_comes_after_the_inputs_events() {
    let s = a_mod(
        "title-entry-order",
        r#"import { titleMenu } from "longshot/game";
import { action } from "longshot/input";
import log from "longshot/log";
let presses = 0;
action("go").pressed.on(() => {
  log.info("action");
  presses += 1;
  if (presses === 2) titleMenu.removeEntry();
});
titleMenu.entryPressed.on(({ button }) => log.info(`entry ${button}`));
titleMenu.setEntry("Story");"#,
        r#"export default {
  "order": async (game, assert) => {
    const frames = async (n) => { for (let i = 0; i < n; i++) { game.titleMenu.list(true, true); await game.frames(1); } };
    const heard = () => game.logs.map((l) => l.text).filter((m) => m === "action" || m.startsWith("entry "));
    game.input.setPad({});
    await frames(3);
    game.input.setPad({ buttons: { a: true } });
    await frames(3);
    assert.deepEqual(heard(), ["action", "entry a"]);
    game.input.setPad({ buttons: { a: false } });
    await frames(3);
    game.input.setPad({ buttons: { a: true } });
    await frames(3);
    assert.deepEqual(heard(), ["action", "entry a", "action"], "removed by the action's listener");
    assert.equal(game.input.gameReads.buttons.a, false, "still held: kept from the game");
    assert.equal(game.titleMenu.label, null);
  },
};"#,
    );
    let manifest = MANIFEST.replace(r#""state.read", "ui.hud""#, r#""ui.titlemenu""#).replace(
        r#"{ "id": "warn_at", "type": "slider", "label": "Warn at", "min": 1, "max": 10, "step": 1, "default": 1 }"#,
        r#"{ "id": "go", "type": "keybind", "label": "Go", "default": "F6", "pad": "a" }"#,
    );
    assert!(manifest.contains("keybind"));
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    let t = status_of(&r, "order");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// Two presses of one frame, and the first one's listener removes the entry: the second is told no more.
#[test]
fn an_entry_removed_by_its_first_press_hears_no_second_one() {
    let s = a_mod(
        "title-entry-two",
        r#"import { titleMenu } from "longshot/game";
import log from "longshot/log";
titleMenu.entryPressed.on(({ button }) => {
  log.info(`entry ${button}`);
  titleMenu.removeEntry();
});
titleMenu.setEntry("Story");"#,
        r#"export default {
  "two": async (game, assert) => {
    const frames = async (n) => { for (let i = 0; i < n; i++) { game.titleMenu.list(true, true); await game.frames(1); } };
    game.input.setPad({});
    await frames(3);
    game.input.setPad({ buttons: { a: true, dpadRight: true } });
    await frames(3);
    assert.deepEqual(game.logs.map((l) => l.text).filter((m) => m.startsWith("entry ")), ["entry a"]);
    assert.equal(game.titleMenu.label, null);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""state.read", "ui.hud""#, r#""ui.titlemenu""#)));
    let r = run_dir(&s, None);
    let t = status_of(&r, "two");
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

/// A mod with no code of its own, its manifest listing `permissions`, and one test file (test/t.test.js).
fn a_mod_granted(name: &str, permissions: &str, tests: &str) -> Scratch {
    let s = a_mod(name, "", tests);
    let manifest = MANIFEST
        .replace(r#"["state.read", "ui.hud"]"#, permissions)
        .replace(r#""runtime": "js","#, r#""runtime": "js", "multiplayer": "all","#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    s
}

/// A test's own write to the game is made as its mod's would be (it was refused at the frame's end: the test runs as
/// `tests:<id>`, which is no running mod).
#[test]
fn a_tests_own_flag_write_is_made() {
    let s = a_mod_granted(
        "test-writes",
        r#"["state.read", "state.write"]"#,
        r#"import { flags } from "longshot/game";
export default {
  "the write": async (game, assert) => {
    game.enterMap("test-field").setFlag("Test.Count", 1, { kind: "int" });
    await game.frames(1);
    assert.equal(flags.set("Test.Count", 5), true);
    await game.frames(2);
    assert.equal(game.flag("Test.Count"), 5, JSON.stringify(game.writes));
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the write").status, Status::Passed, "{r:#?}");
}

/// A test's own answer hook is asked as its mod's would be; an actor it does not match keeps the game's answer.
#[test]
fn a_tests_own_answer_reaches_the_game() {
    let s = a_mod_granted(
        "test-answers",
        r#"["state.read", "actors.read", "actors.write"]"#,
        r#"import { answer } from "longshot/actors";
export default {
  "the answer": async (game, assert) => {
    game.enterMap("test-field")
      .setActor("k", { type: "Enemy_Keese", life: 2, maxLife: 2, position: { x: 1, y: 0, z: 0 } })
      .setActor("k2", { type: "Enemy_Keese", life: 2, maxLife: 2, position: { x: 3, y: 0, z: 0 } })
      .setActor("o", { type: "Enemy_Octorok", life: 8, maxLife: 8, position: { x: 2, y: 0, z: 0 } });
    await game.frames(1);
    answer("isDead", { type: "Enemy_Keese" }, () => true);
    await game.frames(2);
    assert.deepEqual(game.answers("isDead"), { k: true, k2: true });
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the answer").status, Status::Passed, "{r:#?}");
}

/// An actor a test spawned itself is made and stays, as its mod's would (it was removed in the frame it was asked for,
/// and its Promise never settled).
#[test]
fn a_tests_own_spawned_actor_is_made_and_stays() {
    let s = a_mod_granted(
        "test-spawns",
        r#"["state.read", "actors.read", "actors.spawn"]"#,
        r#"import actors from "longshot/actors";
export default {
  "the spawn": async (game, assert) => {
    game.enterMap("HyruleField_Child").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    let key;
    actors.spawn({ type: "Enemy_Octorok", position: { x: 0, y: 0, z: 6 } }).then((k) => { key = k; });
    await game.frames(130);
    assert.equal(typeof key, "string", "its Promise settled with its key");
    assert.deepEqual(game.spawned.live.map((a) => a.type), ["Enemy_Octorok"]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the spawn").status, Status::Passed, "{r:#?}");
}

/// A test whose mod stops while its spawn waits is told at once (null), and goes on; the actor is not made.
#[test]
fn a_tests_spawn_is_settled_when_its_mod_stops() {
    let s = a_mod_granted(
        "test-spawn-stop",
        r#"["state.read", "actors.read", "actors.spawn"]"#,
        r#"import actors from "longshot/actors";
export default {
  "the spawn": async (game, assert) => {
    game.enterMap("HyruleField_Child").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    let key = "waits";
    actors.spawn({ type: "Enemy_Octorok", position: { x: 0, y: 0, z: 6 } }).then((k) => { key = k; });
    await game.turnOff();
    await game.frames(3);
    assert.equal(key, null);
    assert.deepEqual(game.spawned.live, []);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the spawn").status, Status::Passed, "{r:#?}");
}

/// A test names its mod's own actor as the mod does (`:id`): to spawn it, in a list's filter and in an answer's.
#[test]
fn a_test_names_its_mods_own_actor() {
    let s = a_mod_granted(
        "test-own-actor",
        r#"["state.read", "actors.read", "actors.write", "actors.spawn", "content.add"]"#,
        r#"import actors from "longshot/actors";
export default {
  "its own actor": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(1);
    assert.equal(game.content.error, null);
    const red = game.content.names.Red;
    game.setActor("red", { type: red, file: red, life: 2, maxLife: 2, position: { x: 1, y: 0, z: 0 } });
    await game.frames(1);
    assert.deepEqual(actors.list({ type: ":Red" }).map((a) => a.type), [red]);
    assert.deepEqual(actors.list({ file: ":Red" }).map((a) => a.file), [red]);
    actors.answer("isDead", { type: ":Red" }, () => true);
    await game.frames(2);
    assert.deepEqual(game.answers("isDead"), { red: true });
    void actors.spawn({ type: ":Red", position: { x: 0, y: 0, z: 6 } });
    assert.throws(() => void actors.spawn({ type: ":Blue", position: { x: 0, y: 0, z: 6 } }), /this mod's content/);
  },
};"#,
    );
    let toml = std::fs::read_to_string(s.path().join("mod.toml")).expect("the mod.toml");
    s.write("mod.toml", toml.replacen("entry = ", "content = \"src/content.js\"\nentry = ", 1));
    s.write(
        "src/content.js",
        r#"import { actor } from "longshot/content"; actor({ id: "Red", from: "Enemy_Octorok" });"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "its own actor").status, Status::Passed, "{r:#?}");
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

/// `particleLimit` in a content module: one call declares its two patches (the effects' slots and their heap), a second
/// two of its own (each `$atLeast`, so the highest holds), the game's own 512 none; a count outside the range is an
/// error at the call, naming the range.
#[test]
fn the_particle_limit_is_one_call_in_the_content_module() {
    let s = a_mod(
        "particle-limit",
        "",
        r#"export default { "one call": async (game, assert) => {
    await game.frames(1);
    assert.equal(game.content.error, null);
    const [a, heap, b, heapB, none] = [0, 1, 2, 3, 4].map((k) => game.content.outputs[`patches/patch-${k}.json`]);
    assert.equal(a.target, "gsys/ParticleConfigParam/Main.gsys__ParticleConfigParam.bgyml");
    assert.deepEqual(a.ops, [{ op: "set", path: "MaxEmitterSet", value: { $atLeast: 1024 } }]);
    assert.equal(heap.target, "System/HeapSize/Product.Nin_Ounce_NVN2.HeapDef.byml.zs");
    assert.deepEqual(heap.ops, [{ op: "set", path: "Heaps/Effect/Size", value: { $atLeast: 2560 } }]);
    assert.equal(b.ops[0].value.$atLeast, 700);
    assert.equal(heapB.ops[0].value.$atLeast, 2236);
    assert.equal(none, undefined, "512 is the game's own");
  } };"#,
    );
    let mut manifest: serde_json::Value = serde_json::from_str(MANIFEST).expect("the manifest");
    manifest["content"] = "src/content.js".into();
    manifest["multiplayer"] = "all".into();
    manifest["permissions"] = serde_json::json!(["content.patch"]);
    s.write("mod.toml", crate::testing::toml_of(&manifest.to_string()));
    s.write(
        "src/content.js",
        r#"import { particleLimit } from "longshot/content";
particleLimit(1024);
particleLimit(512);
particleLimit(700);
for (const n of [511, 1025, -1]) {
  let why = "";
  try { particleLimit(n); } catch (e) { why = `${e.name}: ${e.message}`; }
  if (!why.startsWith("ArgumentError") || !why.includes("512") || !why.includes("1024")) throw new Error(`${n}: ${why}`);
}"#,
    );
    let t = run_dir(&s, None);
    let t = status_of(&t, "one call");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// Every replacement name the game keeps for a session taken: the fake game answers the last as it does the first (its
/// place ends the memory the names are in), and a name longer than any the game has as it was given.
#[test]
fn the_last_particle_name_kept_is_answered_in_the_fake_game() {
    let s = Scratch::new("particle-names");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/fx", "name": "Fx", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["gfx.particles"] }"#,
        ),
    );
    s.write("src/main.js", "export {};\n");
    s.write(
        "test/t.test.js",
        r#"import gfx from "longshot/gfx";
export default {
  "the last name": async (game, assert) => {
    await game.frames(2);
    let last = "";
    assert.throws(() => {
      for (let i = 0; i < 600; i++) {
        gfx.particles.replace("Last", `Kept_${i}`).release();
        last = `Kept_${i}`;
      }
    }, /names a session/);
    gfx.particles.replace("Last", last);
    await game.frames(1);
    assert.equal(game.particleName("Last"), last);
    const long = "x".repeat(5000);
    assert.equal(game.particleName(long), long);
  },
};"#,
    );
    let t = run_dir(&s, None);
    let t = status_of(&t, "the last name");
    assert_eq!(t.status, Status::Passed, "{t:?}");
}

/// `particleLimit` in a module with room for one declaration more: refused, and neither of its two patches is made (the
/// slots raised without the heap's room would crash the game at its start), though the module goes on.
#[test]
fn the_particle_limit_is_both_its_patches_or_neither() {
    let s = a_mod(
        "particle-limit-room",
        "",
        r#"export default { "both or neither": async (game, assert) => {
    await game.frames(1);
    assert.equal(game.content.error, null);
    const made = Object.keys(game.content.outputs).filter((k) => k.startsWith("patches/"));
    assert.equal(made.length, 4095, "the module's own alone");
    const raised = made.filter((k) => game.content.outputs[k].ops[0].path === "MaxEmitterSet");
    assert.deepEqual(raised, [], "the slots are not raised alone");
  } };"#,
    );
    let mut manifest: serde_json::Value = serde_json::from_str(MANIFEST).expect("the manifest");
    manifest["content"] = "src/content.js".into();
    manifest["multiplayer"] = "all".into();
    manifest["permissions"] = serde_json::json!(["content.patch"]);
    s.write("mod.toml", crate::testing::toml_of(&manifest.to_string()));
    s.write(
        "src/content.js",
        r#"import { particleLimit, patch } from "longshot/content";
for (let k = 0; k < 4095; k++) {
  patch({ target: "gsys/Test.bgyml", ops: [{ op: "set", path: `K${k}`, value: 1 }] });
}
let why = "";
try { particleLimit(1024); } catch (e) { why = `${e.name}: ${e.message}`; }
if (!why.startsWith("ArgumentError") || !why.includes("at most 4096")) throw new Error(why || "taken");"#,
    );
    let t = run_dir(&s, None);
    let t = status_of(&t, "both or neither");
    assert_eq!(t.status, Status::Passed, "{t:?}");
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

/// A mod's button through the script API: `pressed` hears its presses, in order with the changes, `changed` never; each
/// refuses the other's ids; a press needs a mod that runs and a row that is not locked.
#[test]
fn a_button_is_heard_by_pressed_alone() {
    let s = Scratch::new("button-setting");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": [], "requires": ["settings.pressed"],
  "settings": [{ "id": "a", "type": "toggle", "label": "A" }, { "id": "go", "type": "button", "label": "Go" },
    { "id": "stay", "type": "button", "label": "Stay", "confirm": "Sure?" }] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import log from "longshot/log";
import settings, { changed, pressed } from "longshot/settings";
changed.on(({ id }) => log.info(`changed ${id}`));
pressed.on(({ id }) => log.info(`pressed ${id}`));
pressed.on("go", ({ id }) => { log.info(`go ${id}`); settings.setLocked("stay", "Gone."); });
const why = (what, f) => { try { f(); log.info(`${what}: none`); } catch (e) { log.info(`${what}: ${e.name} ${e.message}`); } };
why("pressed a", () => pressed.on(["go", "a"], () => {}));
why("pressed nope", () => pressed.on(["a", "nope"], () => {}));
why("changed go", () => changed.on("go", () => {}));
why("set go", () => settings.set("go", true));
log.info(`get ${settings.get("go")}`);"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "a button": async (game, assert) => {
    assert.throws(() => game.pressSetting("go"), /does not run yet/);
    assert.throws(() => game.setSetting("go", true), /a button has no value/);
    await game.frames(1);
    const said = () => game.logs.map((l) => l.text);
    const starts = (t) => said().find((l) => l.startsWith(t)) ?? said().join("\n");
    assert.match(starts("pressed a: "), /ArgumentError.*settings\.changed/);
    assert.match(starts("pressed nope: "), /UnknownNameError.*nope/);
    assert.match(starts("changed go: "), /ArgumentError.*settings\.pressed/);
    assert.match(starts("set go: "), /ArgumentError.*settings\.pressed/);
    assert.match(starts("get "), /^get null$/);
    const from = said().length;
    game.pressSetting("stay").setSetting("a", true).pressSetting("go");
    await game.frames(2);
    assert.deepEqual(said().slice(from), ["pressed stay", "changed a", "pressed go", "go go"]);
    assert.throws(() => game.pressSetting("stay"), /Gone\./, "locked");
    assert.throws(() => game.pressSetting("a"), /no button a/);
    assert.throws(() => game.setSetting("go", true), /a button has no value/);
    await game.frames(2);
    assert.equal(said().length, from + 4, "once");
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "a button").status, Status::Passed, "{r:#?}");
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
fn an_enum_flag_is_written_by_a_value_name_s_hash_through_the_game_s_setter() {
    // (MurmurHash3 x86 32, seed 0: "Forge" is one of a challenge's steps, `Step_<challenge>`)
    let s = a_mod(
        "enum-write",
        r#"import game, { flags, update } from "longshot/game";
import log from "longshot/log";
let done = false;
update.on(() => {
  if (done || game.state().mode !== "play") return;
  done = true;
  log.info(`was ${flags.get("Step_Test")}, set ${flags.set("Step_Test", 1800447492)}`);
  try { flags.set("Step_Test", -1); } catch (e) { log.info(`refused ${e.name}`); }
});"#,
        r#"export default {
  "an enum": async (game, assert) => {
    game.setGameDataList({ enums: { Step_Test: ["Ready", "Forge"] } });
    game.enterMap("test-field").setFlag("Step_Test", 7, { kind: "enum" });
    await game.frames(3);
    const said = game.logs.map((l) => l.text).filter((t) => t.startsWith("was ") || t.startsWith("refused "));
    assert.deepEqual(said, ["was 7, set true", "refused ArgumentError"]);
    assert.equal(game.flag("Step_Test"), 1800447492);
    assert.equal(game.writes.at(-1).value, 1800447492);
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#"["state.read","#, r#"["state.read", "state.write","#)
        .replace(r#""runtime": "js","#, r#""runtime": "js", "multiplayer": "all","#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "an enum").status, Status::Passed, "{r:#?}");
}

#[test]
fn an_enum_flag_takes_only_the_values_the_game_s_list_names() {
    // (the review of #4533: a misspelled value's name was written, and saved; of #4683: so it was with no list to check
    // it by, and for a flag the list has not or names no value of)
    let s = a_mod(
        "enum-values",
        r#"import { flags, update } from "longshot/game";
import log from "longshot/log";
let asked = 0;
update.on(() => {
  const ask = flags.get("Test.Ask");
  if (!ask || ask === asked) return;
  asked = ask;
  try { log.info(`set ${flags.set("Step_Door", ask)}`); } catch (e) { log.info(`${e.name}${e.reason ? ` ${e.reason}` : ""}: ${e.message}`); }
});"#,
        r#"export default {
  "a value it has, and one it has not": async (game, assert) => {
    game.setGameDataList({ enums: { Step_Door: ["NotReady", "Ready", "Complete"] } });
    game.enterMap("test-field").setFlag("Step_Door", "Complete", { kind: "enum" }).setFlag("Test.Ask", 0);
    await game.frames(1);
    const complete = game.flag("Step_Door");
    game.setFlag("Step_Door", "Ready", { kind: "enum" }).setFlag("Test.Ask", 12345);
    await game.frames(3);
    const ready = game.flag("Step_Door");
    game.setFlag("Test.Ask", complete);
    await game.frames(3);
    const said = game.logs.map((l) => l.text);
    assert.match(said[0], /^ArgumentError: .*Step_Door: it has NotReady, Ready, Complete/);
    assert.notEqual(ready, complete, "nothing written by the first");
    assert.equal(said[1], "set true");
    assert.equal(game.flag("Step_Door"), complete);
  },
  "no list, a flag it has not, and one with no names": async (game, assert) => {
    game.enterMap("test-field").setFlag("Step_Door", 7, { kind: "enum" }).setFlag("Test.Ask", 12345);
    await game.frames(3);
    game.setGameDataList({ enums: { Step_Other: ["Ready"] } });
    game.setFlag("Test.Ask", 12346);
    await game.frames(3);
    game.setGameDataList({ enums: { Step_Other: ["Ready"], Step_Door: [] } });
    game.setFlag("Test.Ask", 12347);
    await game.frames(3);
    const said = game.logs.map((l) => l.text);
    assert.equal(said.length, 3);
    for (const line of said) assert.match(line, /^WriteRefusedError unlisted: .*Step_Door/);
    assert.equal(game.flag("Step_Door"), 7, "nothing written");
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#"["state.read","#, r#"["state.read", "state.write","#)
        .replace(r#""runtime": "js","#, r#""runtime": "js", "multiplayer": "all","#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    for t in ["a value it has, and one it has not", "no list, a flag it has not, and one with no names"] {
        assert_eq!(status_of(&r, t).status, Status::Passed, "{r:#?}");
    }
}

#[test]
fn the_player_s_own_options_are_no_mod_s_to_write() {
    // (the review of #4533: they are enums, so a mod could have changed them once enums were written)
    let s = a_mod(
        "enum-options",
        r#"import { flags, update } from "longshot/game";
import log from "longshot/log";
const OPTIONS = [
  "OptionData.VoiceLanguage", "OptionData.CameraRotateSpeed", "OptionData.ControllerRumble",
  "OptionData.DisplayMode", "OptionData.LockOnType", "OptionData.OcarinaKeyAssign",
  "OptionData.OcarinaSongEstimateMode", "OptionData.ZeldaNoteState"];
let done = false;
update.on(() => {
  if (done || !flags.get("Test.Ask")) return;
  done = true;
  for (const o of OPTIONS) {
    try { log.info(`${o} ${flags.set(o, 9)}`); } catch (e) { log.info(`${o} ${e.name} ${e.reason}`); }
  }
});"#,
        r#"export default {
  "each refused, none changed": async (game, assert) => {
    const options = [
      "OptionData.VoiceLanguage", "OptionData.CameraRotateSpeed", "OptionData.ControllerRumble",
      "OptionData.DisplayMode", "OptionData.LockOnType", "OptionData.OcarinaKeyAssign",
      "OptionData.OcarinaSongEstimateMode", "OptionData.ZeldaNoteState"];
    game.enterMap("test-field").setFlag("Test.Ask", 1);
    for (const o of options) game.setFlag(o, 7, { kind: "enum" });
    await game.frames(3);
    assert.deepEqual(game.logs.map((l) => l.text), options.map((o) => `${o} WriteRefusedError deny`));
    for (const o of options) assert.equal(game.flag(o), 7, o);
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#"["state.read","#, r#"["state.read", "state.write","#)
        .replace(r#""runtime": "js","#, r#""runtime": "js", "multiplayer": "all","#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "each refused, none changed").status, Status::Passed, "{r:#?}");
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
fn songbook_requires_a_producer_and_a_distinct_confirmation_in_the_same_map() {
    let s = a_mod(
        "songbook-preview",
        r#"import { has } from "longshot";
import { songbookPreview } from "longshot/game";
import log from "longshot/log";
if (has("game.songbookPreview")) {
  songbookPreview.on(({ song, activation }) => log.info(`accepted ${song} ${activation}`));
} else {
  log.info("no producer");
}"#,
        r#"export default {
  "missing": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    assert.ok(game.logs.some((l) => l.text === "no producer"));
  },
  "accepted": async (game, assert) => {
    game.allowSongbookPreview().enterMap("test-field");
    await game.frames(1);
    const said = () => game.logs.map((l) => l.text).filter((t) => t.startsWith("accepted "));
    assert.throws(() => game.songbookPreview("bad", 1), /unknown song/);
    assert.throws(() => game.songbookPreview("sunsSong", 0), /activation/);
    game.songbookPreview("sunsSong", 1).songbookPreview("sunsSong", 1);
    game.songbookPreview("songOfTime", 2);
    await game.frames(1);
    assert.deepEqual(said(), ["accepted sunsSong 1", "accepted songOfTime 2"]);
    game.songbookPreview("songOfTime", 2).songbookPreview("sunsSong", 3);
    game.enterMap("another-map");
    await game.frames(1);
    game.songbookPreview("sariasSong", 4);
    await game.frames(1);
    assert.deepEqual(said(), ["accepted sunsSong 1", "accepted songOfTime 2", "accepted sariasSong 4"]);
    game.saveGame(0);
    game.loadSlot(0);
    await game.frames(2);
    game.songbookPreview("sariasSong", 5);
    game.loadSlot(0);
    await game.frames(2);
    game.songbookPreview("sunsSong", 6);
    await game.frames(1);
    assert.deepEqual(said(), ["accepted sunsSong 1", "accepted songOfTime 2", "accepted sariasSong 4", "accepted sunsSong 6"]);
    game.songbookPreview("scarecrowsSong", 7).songbookPreview("scarecrowsSong", 7);
    game.songbookPreview("scarecrowsSong", 8);
    await game.frames(1);
    assert.deepEqual(said().slice(4), ["accepted scarecrowsSong 7", "accepted scarecrowsSong 8"]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    for name in ["missing", "accepted"] {
        assert_eq!(status_of(&r, name).status, Status::Passed, "{r:#?}");
    }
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
fn array_flags_by_name() {
    let s = a_mod(
        "arrays",
        "",
        r#"import { has } from "longshot";
import { flags } from "longshot/game";
export default {
  "arrays": async (game, assert) => {
    const spots = "PoeBigInfoData.FenceId", sold = "PoeBigInfoData.IsCompleted", bottles = "PoeBigInfoData.BottleType";
    // (40 switches: past a word of the game's 32)
    const many = Array.from({ length: 40 }, (_, i) => i % 3 === 0);
    game.setGameDataList({ enumArrays: { [bottles]: ["Empty", "BottleA", "BottleB"] } });
    game.enterMap("test-field")
      .setFlag(spots, [1, 6, -1], { kind: "intarray" })
      .setFlag(sold, many, { kind: "boolarray" })
      .setFlag(bottles, ["Empty", "BottleB", "Gone"], { kind: "enumarray" })
      .setFlag("Counts", [7, 4294967295], { kind: "uintarray" })
      .setFlag("PlayerStatus.Life", 12, { kind: "int" });
    await game.frames(1);
    assert.ok(has("game.flags.getArray") && has("game.flags.enumArray"));
    assert.deepEqual(flags.getArray(spots), [1, 6, -1]);
    assert.deepEqual(flags.getArray(sold), many.map(Number));
    assert.deepEqual(flags.getArray("Counts"), [7, 4294967295]);
    assert.deepEqual(flags.enumArray(bottles), ["Empty", "BottleB", null]);
    assert.deepEqual(flags.enumValues(bottles), ["Empty", "BottleA", "BottleB"]);
    assert.deepEqual([spots, sold, "Counts", bottles].map((n) => flags.kind(n)),
      ["integerArray", "booleanArray", "naturalArray", "enumerationArray"]);
    assert.ok(flags.exists(spots));
    assert.equal(flags.has(spots), false);
    assert.deepEqual(flags.getMany([spots]), [null]);
    assert.throws(() => flags.get(spots), { name: "UnknownNameError" });
    for (const name of ["PlayerStatus.Life", "MissingArray"]) {
      assert.throws(() => flags.getArray(name), { name: "UnknownNameError", list: "flags", value: name });
    }
    assert.throws(() => flags.enumArray(spots), { name: "UnknownNameError", list: "flags", value: spots });
    assert.throws(() => flags.enumValue(bottles), { name: "UnknownNameError", list: "flags", value: bottles });
    game.setFlag(spots, [1, 6, 5], { kind: "intarray" });
    await game.frames(1);
    assert.deepEqual(flags.getArray(spots), [1, 6, 5]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "arrays").status, Status::Passed, "{r:#?}");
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
fn a_page_after_the_map_is_the_minus_menus_with_its_body_and_footer() {
    let s = a_mod(
        "minus-page",
        r#"import { createPausePage, Pressable, h } from "longshot/ui";
import log from "longshot/log";
const page = createPausePage({ id: "notes", label: "Notes" }, { after: "map" });
page.mount(h(Pressable, { style: { size: { width: 180, height: 44 } }, label: "Read", onPress: () => log.info("body") }));
page.addFooterButton({ label: "Open", button: "x" }).pressed.on(() => log.info("footer"));
page.onEnter.on(() => log.info("enter"));
page.onExit.on(() => log.info("exit"));"#,
        r#"export default {
  "minus page": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    const events = () => game.logs.map(l => l.text);
    assert.ok(!game.menu.pausePages.some(p => p.id === "notes"), "not a tab of the pause menu");
    game.menu.openPause("map");
    await game.frames(2);
    assert.equal(game.menu.activePage, "map");
    assert.deepEqual(events(), [], "the Map shows, not the page");
    game.menu.selectPage({ id: "notes" });
    await game.frames(2);
    assert.equal(game.menu.activePage.id, "notes");
    game.ui.click(game.ui.find({ kind: "Pressable", label: "Read" }));
    await game.frames(1);
    assert.deepEqual(game.menu.pauseFooter, [{ label: "Open", button: "x", enabled: true }]);
    game.menu.pressFooterButton("x");
    await game.frames(1);
    assert.deepEqual(events(), ["enter", "body", "footer"]);
    game.menu.closePause();
    await game.frames(1);
    assert.equal(game.menu.activePage, null);
    game.menu.openPause({ id: "notes" });
    await game.frames(1);
    assert.equal(game.menu.activePage.id, "notes", "opened on it");
    assert.deepEqual(events(), ["enter", "body", "footer", "exit", "enter"]);
    game.menu.openPause("items");
    await game.frames(1);
    assert.equal(game.menu.activePage, "items", "the pause menu opened from the Minus menu's page is the pause menu");
    assert.deepEqual(events(), ["enter", "body", "footer", "exit", "enter", "exit"]);
    game.menu.closePause();
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "ui.pausemenu")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "minus page").status, Status::Passed, "{r:#?}");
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

/// The kit's primary button has dark ink for the accent's fill: with the focus, which gives it another fill, its ink is a
/// plain button's, light.
#[test]
fn a_focused_primary_button_can_be_read() {
    let s = a_mod(
        "primary-focus",
        r#"import { Window, mount } from "longshot/ui";
import { Button } from "longshot/ui/kit";
import { jsx, jsxs } from "longshot/ui/jsx-runtime";
mount(jsxs(Window, { title: "W", children: [
  jsx(Button, { focusKey: "plain", children: "Plain" }),
  jsx(Button, { focusKey: "main", variant: "primary", children: "Main" }),
] }), { open: true });"#,
        r#"export default {
  "primary": async (game, assert) => {
    await game.frames(3);
    const look = (key) => { const { color, background } = game.ui.look(game.ui.find({ focusKey: key })); return { color, background }; };
    const focus = async (key) => {
      for (let i = 0; i < 4 && (game.ui.focused().pointer || game.ui.focused().control !== game.ui.find({ focusKey: key }).id); i++) {
        game.ui.nav(key === "main" ? "down" : "up");
        await game.frames(20);
      }
      assert.equal(game.ui.focused().control, game.ui.find({ focusKey: key }).id, key);
    };
    game.ui.click(game.ui.find({ focusKey: "plain" }));   // (the window given the focus, then the keys' look)
    await focus("plain");
    const plain = look("plain");
    assert.deepEqual(look("main").color, game.ui.color("$accentInk"), "dark on the accent's fill");
    await focus("main");
    assert.deepEqual(look("main"), plain, "the focused look of a plain button, its ink too");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("\"ui.hud\"", "\"ui.window\"")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "primary").status, Status::Passed, "{r:#?}");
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

/// The mouse wheel and a touchpad over a row of another mod's page, as the Mods tab shows one (#4520): its PageBody is as
/// tall as its rows, so the page round it scrolls.
#[test]
fn the_wheel_over_another_mods_page_scrolls_the_page_round_it() {
    let s = Scratch::new("wheel-mod-page");
    for (dir, id, main) in [
        (
            "t",
            "local/t",
            r#"import { ModPage, mount } from "longshot/ui";
import { Page, PageBody, Section } from "longshot/ui/kit";
import { jsx } from "longshot/ui/jsx-runtime";
mount(jsx(Page, { children: jsx(PageBody, { page: "outer", children:
  jsx(Section, { title: "Its page", children: jsx(ModPage, { of: "local/far" }) }) }) }), { surface: "settings" });"#,
        ),
        (
            "far",
            "local/far",
            r#"import { mount } from "longshot/ui";
import { Link, PageBody } from "longshot/ui/kit";
import { jsx } from "longshot/ui/jsx-runtime";
mount(jsx(PageBody, { page: "own", children: Array.from({ length: 40 }, (_, i) =>
  jsx(Link, { label: "row " + i, focusKey: "d" + i, onPress: () => undefined }, "d" + i)) }), { surface: "settings" });"#,
        ),
    ] {
        s.write(
            &format!("{dir}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "{id}", "name": "Page", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["ui.settings"] }}"#
            )),
        );
        s.write(&format!("{dir}/src/main.js"), main);
    }
    s.write(
        "t/test/t.test.js",
        r#"export default {
  "the wheel": async (game, assert) => {
    game.addMod("../far");
    game.ui.host("local/t");
    await game.frames(20);
    const offset = (page) =>
      game.ui.scroll(game.ui.nodes().find((n) => n.kind === "Scroll" && n.props?.page === page)).offset;
    const at = (key) => game.ui.nodes().find((n) => n.props?.focusKey === key);
    const turn = async (target, notches) => {
      game.ui.wheel(target, notches);
      await game.frames(30);
      return offset("outer");
    };
    // (the first turn after the page is hosted scrolls nothing here, wherever it is; the next one over the page's own
    //  title does)
    await turn(at("@section:Its page"), 1);
    const start = await turn(at("@section:Its page"), 1);
    assert.ok(start > 50, `over the title: ${start}`);
    for (const notches of [2, 0.5]) {
      const from = offset("outer");
      const to = await turn(at("d5"), notches);
      assert.ok(to > from + 15, `${notches} down over a row: ${from} to ${to}`);
      const back = await turn(null, -notches);
      assert.ok(back < to - 15, `${notches} up: ${to} to ${back}`);
      assert.equal(offset("own"), 0);
    }
  },
};"#,
    );
    passes(&s, "t");
}

/// Another mod's page in the kit's Section, as the Mods tab shows one (#4481): the Section is as tall as the page in the
/// frame that shows it, so Back from a sub-page opened far down it finds the page where it was at once, though the
/// Section's own script hears of the height later. Shut and opened, it still eases, and follows the page again.
#[test]
fn a_section_round_another_mods_page_is_as_tall_as_it_in_the_frame_that_shows_it() {
    let s = Scratch::new("section-mod-page");
    for (dir, id, main) in [
        (
            "t",
            "local/t",
            r#"import { ModPage, mount } from "longshot/ui";
import { Page, PageBody, Section } from "longshot/ui/kit";
import { jsx } from "longshot/ui/jsx-runtime";
mount(jsx(Page, { children: jsx(PageBody, { page: "outer", children:
  jsx(Section, { title: "Its page", children: jsx(ModPage, { of: "local/far" }) }) }) }), { surface: "settings" });"#,
        ),
        (
            "far",
            "local/far",
            r#"import { mount, useState } from "longshot/ui";
import { Column, Link, PageBody, Pages, SubPage } from "longshot/ui/kit";
import { jsx, jsxs } from "longshot/ui/jsx-runtime";
const rows = (name, n) => Array.from({ length: n }, (_, i) =>
  jsx(Link, { label: name + i, focusKey: name + i, onPress: () => undefined }, name + i));
function Main() {
  const [open, setOpen] = useState(false);
  const [more, setMore] = useState(false);
  return jsx(Column, { children: jsx(Pages, { at: open ? "sub" : "look", keep: ["look"], page: (key, _shown, end) =>
    key === "sub"
      ? jsxs(PageBody, { page: "sub", children: [
        jsx(SubPage, { back: "Back", title: "Sub", onBack: () => setOpen(false), children: rows("s", 3) }, "rows"), end] })
      : jsxs(PageBody, { page: "look", children: [...rows("d", 40),
        jsx(Link, { label: "far", focusKey: "far", onPress: () => setOpen(true) }, "far"), ...rows("e", 5),
        jsx(Link, { label: "grow", focusKey: "grow", onPress: () => setMore(!more) }, "grow"), ...rows("g", more ? 20 : 0),
        end] }) }) });
}
mount(jsx(Main, {}), { surface: "settings" });"#,
        ),
    ] {
        s.write(
            &format!("{dir}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "{id}", "name": "Page", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["ui.settings"] }}"#
            )),
        );
        s.write(&format!("{dir}/src/main.js"), main);
    }
    s.write(
        "t/test/t.test.js",
        r#"export default {
  "Back finds the page where it was": async (game, assert) => {
    game.addMod("../far");
    game.ui.host("local/t");
    await game.frames(20);
    const nodes = () => game.ui.nodes();
    const at = (key) => nodes().find((n) => n.props?.focusKey === key);
    const menu = () => game.ui.scroll(nodes().find((n) => n.kind === "Scroll" && n.props?.page === "outer")).offset;
    const title = at("@section:Its page");
    // (its own mod's nodes: another's may have the same ids)
    const node = (id) => nodes().find((n) => n.id === id && n.mod === title.mod);
    const cut = () => {
      const kids = node(title.parent).children;
      return node(kids.slice(kids.findIndex((k) => k.id === title.id) + 1).find((k) => k.kind === "Box").id);
    };
    const tall = (n) => game.ui.layout(node(n.id)).height;
    const same = (what) => assert.ok(Math.abs(tall(cut()) - tall(cut().children[0])) < 0.6,
      `${what}: ${tall(cut())} of ${tall(cut().children[0])}`);
    same("open");
    const whole = tall(cut());
    const focused = (key) => at(key)?.id === game.ui.focused().control;
    for (let i = 0; i < 80 && !focused("far"); i++) {
      game.ui.nav("down");
      await game.frames(1);
    }
    assert.ok(focused("far"), "Down reaches it");
    await game.frames(30);
    const was = menu();
    assert.ok(was > 500, `far down: ${was}`);
    game.ui.nav("confirm");
    await game.frames(40);
    assert.ok(tall(cut()) < whole / 3 && menu() < was - 100, `the sub-page: ${tall(cut())}, ${menu()}`);
    game.ui.nav("back");
    // (every frame until the page is back: from the first that shows it, it is where it was)
    let shown = 0;
    for (let i = 0; i < 40; i++) {
      await game.frames(1);
      if (at("s0"))
        continue;
      shown++;
      same(`frame ${shown} after Back`);
      assert.equal(menu(), was, `frame ${shown} after Back`);
      assert.ok(focused("far"), `frame ${shown} after Back: the focus`);
    }
    assert.ok(shown > 20, `${shown} frames`);
    // (shut and opened by its title: eased both ways, its rows gone meanwhile, and at rest as tall as the page)
    for (const [what, there] of [["shut", false], ["opened", true]]) {
      game.ui.activate(title);
      const heights = [];
      for (let i = 0; i < 60; i++) {
        await game.frames(1);
        heights.push(tall(cut()));
      }
      assert.ok(heights.some((h) => h > 1 && h < whole - 2), `${what}: eased (${heights})`);
      assert.equal(cut().children.length, there ? 1 : 0, what);
      assert.ok(Math.abs(heights.at(-1) - (there ? whole : 0)) < 0.6, `${what}: ${heights.at(-1)} of ${whole}`);
    }
    game.ui.activate(at("far"));
    await game.frames(40);
    assert.ok(tall(cut()) < whole / 3, "it follows the page again");
    same("the sub-page again");
    // (the page taller or shorter by twenty rows just before or while the Section shuts or opens: it ends at the page's
    //  height all the same, and follows it from there)
    game.ui.nav("back");
    await game.frames(40);
    const toggle = () => game.ui.activate(at("@section:Its page"));
    const grow = () => { if (at("grow")) game.ui.activate(at("grow")); };
    for (const gap of [0, 1, 2, 3, 5, 8, 11, 12, 13, 14, 15, 16])
      for (const [first, then] of [[grow, toggle], [toggle, grow]]) {
        const what = `${gap} frames after ${first === grow ? "the page's rows" : "the title"}`;
        for (const there of [false, true]) {
          first();
          if (gap > 0)
            await game.frames(gap);
          then();
          await game.frames(30);
          assert.equal(cut().children.length, there ? 1 : 0, `${what}: ${there ? "opened" : "shut"}`);
          if (there)
            same(`${what}: opened`);
          else
            assert.ok(tall(cut()) < 0.6, `${what}: shut, ${tall(cut())}`);
        }
        // (at rest: as tall as the page in every frame, not eased there)
        const before = tall(cut());
        grow();
        for (let i = 0; i < 20; i++) {
          await game.frames(1);
          same(`${what}: at rest, its rows changed, frame ${i}`);
        }
        assert.ok(Math.abs(tall(cut()) - before) > 300, `${what}: ${before} to ${tall(cut())}`);
      }
  },
};"#,
    );
    passes(&s, "t");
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

/// A settings page's empty title is told the game (the Mods tab leaves out its heading over the page); any other title is
/// taken and not used, as it always was. Neither shows once the player takes the permission back.
#[test]
fn a_settings_pages_empty_title_is_told_and_no_other() {
    for (options, shown) in [
        ("{ surface: 'settings', title: '' }", "'bare'"),
        ("{ surface: 'settings', title: 'Mine' }", "'headed'"),
        ("{ surface: 'settings' }", "'headed'"),
        ("{ surface: 'hud', title: '' }", "null"),
    ] {
        let s = a_mod(
            "settings-title",
            &r#"import { Text, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
mount(jsx(Text, { children: "inside" }), OPTIONS);"#
                .replace("OPTIONS", options),
            &r#"export default {
  "its mount": async (game, assert) => {
    await game.frames(1);
    assert.equal(game.ui.settingsPage(), SHOWN);
    game.revoke("ui.settings");
    await game.frames(2);
    assert.equal(game.ui.settingsPage(), null, "its permission taken back");
    assert.deepEqual(game.faults, []);
  },
};"#
            .replace("SHOWN", shown),
        );
        // (a settings page needs ui.settings)
        s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""ui.hud"]"#, r#""ui.hud", "ui.settings"]"#)));
        let r = run_dir(&s, None);
        assert_eq!(status_of(&r, "its mount").status, Status::Passed, "{options}: {r:#?}");
    }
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

/// The fake game's minimap is a rectangle, as the game's are: an anchor in its corner shows.
#[test]
fn an_anchor_in_the_minimaps_corner_shows() {
    let s = a_mod(
        "minimap-corner",
        r#"import { Box, MapAnchor, Text, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
const at = (xz) => jsx(MapAnchor, { at: { page: "Field", xz }, children: jsx(Text, { children: "a" }) });
globalThis.root = mount(jsx(Box, { children: [at([0, 0]), at([-380, -380])] }), { surface: "map", map: "minimap" });"#,
        r#"export default {
  "its corner": async (game, assert) => {
    game.map.minimap("Field");
    await game.frames(2);
    const m = game.ui.maps();
    assert.ok(m.minimap, `the minimap up: ${JSON.stringify(m.minimap)}`);
    assert.strictEqual(m.minimap.round, false, "a rectangle");
    const at = m.roots[0].anchors.map((a) => [Math.round(a.x), Math.round(a.y)]).sort();
    assert.deepEqual(at, [[1085, 45], [1180, 140]], `its top-left corner and its middle: ${JSON.stringify(m.roots)}`);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "its corner").status, Status::Passed, "{r:#?}");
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

/// `gameIcons` answers as the open screen draws the page, as the game's: the minimap before a pause map closed on it,
/// and the minimap draws none of the game's Skulltulas and hearts but those an override shows always. An icon is drawn
/// at its `drawn` point, where `markerAt` and the cursor find it, and the cursor stays on it as it moves.
#[test]
fn game_icons_answer_as_the_open_screen_draws_them() {
    let s = a_mod(
        "game-icons-screen",
        r#"import { cursor, focused, override } from "longshot/map";
import log from "longshot/log";
cursor.enable();
focused.on((t) => log.info(`focused ${t.target}`));
override("skull", { show: "always", screen: "minimap" });
override({ placement: "00000000000000a1" }, { show: "never" });
override({ placement: "00000000000000a1" }, { show: "game", screen: "minimap" });"#,
        r#"import { gameIcons, markerAt } from "longshot/map";
export default {
  "as the open screen": async (game, assert) => {
    game.map.page("Field", { icons: [{ kind: "skull", xz: [0, 0], done: true },
      { kind: "heart", xz: [4, 0], done: true }] });
    game.map.open("Field");
    game.map.close();
    game.map.minimap("Field");
    await game.frames(1);
    const shown = () => gameIcons("Field").map((i) => i.shown);
    assert.deepEqual(shown(), [true, false], "the minimap's: the heart not drawn, the Skulltula shown always there");
    game.map.open("Field");
    await game.frames(1);
    assert.deepEqual(shown(), [true, true], "the pause map open: its own");
  },
  "a placement's rule over its kind's": async (game, assert) => {
    game.map.page("Lake", { icons: [{ kind: "skull", xz: [0, 0], placement: "00000000000000a1", done: true },
      { kind: "skull", xz: [4, 0], done: true }] });
    game.map.minimap("Lake");
    await game.frames(1);
    assert.deepEqual(gameIcons("Lake").map((i) => i.shown), [false, true],
      "its placement's rule (the game's on the minimap: no tick) over its kind's always; the other the kind's");
  },
  "where it is drawn": async (game, assert) => {
    game.map.page("Field", { icons: [{ kind: "chest", xz: [0, 0], drawn: [10, 0] },
      { kind: "chest", xz: [40, 0], shown: false }] });
    game.map.open("Field");
    await game.frames(1);
    assert.deepEqual(gameIcons("Field").map((i) => i.drawnAt?.xz ?? null), [[10, 0], null], "the one not shown: none");
    assert.equal(markerAt({ x: 650, y: 360 })?.target, "game", "at its drawn point (640 + 10)");
    assert.notEqual(markerAt({ x: 640, y: 360 }, { radius: 4 })?.target, "game", "not at its spot");
    assert.notEqual(markerAt({ x: 680, y: 360 }, { radius: 4 })?.target, "game", "nor the one not drawn");
    game.map.moveCursor({ x: 650, y: 360 });
    await game.frames(1);
    game.map.page("Field", { icons: [{ kind: "chest", xz: [0, 0], drawn: [11, 0] }] });
    game.map.moveCursor({ x: 651, y: 360 });
    await game.frames(1);
    assert.deepEqual(game.logs.map((l) => l.text), ["focused game"], "the same icon, moved: focused once");
  },
};"#,
    );
    // (an override needs map.draw and the claim)
    let manifest = MANIFEST.replace("ui.hud\"]", r#"map.draw"], "claims": ["map.game-icons"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "as the open screen").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "a placement's rule over its kind's").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "where it is drawn").status, Status::Passed, "{r:#?}");
}

/// The game draws a Skulltula's or a heart's tick only once it is taken (`done`): the fake's `gameIcons` gives one not
/// taken not shown, on the pause map and shown always too, nor done by a placement's `done`.
#[test]
fn game_icons_show_a_tick_only_once_taken() {
    let s = a_mod(
        "game-icons-taken",
        r#"import { override } from "longshot/map";
override("heart", { show: "always" });
override({ placement: "00000000000000b4" }, { show: "always", done: true });"#,
        r#"import { gameIcons } from "longshot/map";
export default {
  "only once taken": async (game, assert) => {
    game.map.page("Field", { icons: [{ kind: "skull", xz: [0, 0], done: true }, { kind: "skull", xz: [4, 0] },
      { kind: "heart", xz: [8, 0], done: true }, { kind: "heart", xz: [12, 0], placement: "00000000000000b4" }] });
    game.map.open("Field");
    await game.frames(1);
    assert.deepEqual(gameIcons("Field").map((i) => [i.shown, i.done]), [[true, true], [false, false], [true, true],
      [false, false]], "the taken ones; a heart not taken neither shown always nor done by its placement's override");
  },
};"#,
    );
    let manifest = MANIFEST.replace("ui.hud\"]", r#"map.draw"], "claims": ["map.game-icons"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "only once taken").status, Status::Passed, "{r:#?}");
}

/// The game draws a place only once it is found, and one an override shows always found or not: the fake's
/// `gameIcons` gives a place not found (`shown: false`) shown once a mod shows the places always.
#[test]
fn game_icons_show_a_place_not_found_once_shown_always() {
    let s = a_mod(
        "game-icons-places",
        r#"import { override } from "longshot/map";
override("facility", { show: "always" });"#,
        r#"import { gameIcons } from "longshot/map";
export default {
  "shown always": async (game, assert) => {
    game.map.page("Field", { icons: [{ kind: "facility", xz: [0, 0] },
      { kind: "facility", xz: [4, 0], shown: false }] });
    game.map.open("Field");
    await game.frames(1);
    assert.deepEqual(gameIcons("Field").map((i) => i.shown), [true, true], "the place not found too");
  },
};"#,
    );
    let manifest = MANIFEST.replace("ui.hud\"]", r#"map.draw"], "claims": ["map.game-icons"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "shown always").status, Status::Passed, "{r:#?}");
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
    assert.ok(up.pause, "the pause map up");
    assert.strictEqual(up.pause.round, false, "kept for the tests that read it: no map is round");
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

/// A marker's shadow reaches the fake game as the mod gave it: `shadow: false` taken; left out, the shadow drawn.
#[test]
fn a_markers_shadow_is_listed_as_the_mod_gave_it() {
    let s = a_mod(
        "marker-shadow",
        r#"import { layer } from "longshot/map";
const at = { page: "Field", xz: [0, 0] }, icon = { game: "MapIconTreasure_00" };
layer("notes").set([{ id: "off", at, icon, shadow: false }, { id: "on", at, icon }]);"#,
        r#"export default {
  "its shadow": async (game, assert) => {
    await game.frames(1);
    assert.deepEqual(game.map.markers.map((m) => [m.id, m.shadow]), [["off", false], ["on", true]]);
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace("ui.hud", "map.draw")));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "its shadow").status, Status::Passed, "{r:#?}");
}

/// The fake game closes a debug page as the game does: on Back (Esc) and on its close box, not only by
/// `closeDebug()` and its key. Its mod hears onClose each time, once.
#[test]
fn back_and_the_close_box_close_the_debug_page() {
    let s = a_mod(
        "debug-close",
        r#"import { Text, Window, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
import log from "longshot/log";
mount(jsx(Window, { title: "Dbg", onClose: () => { log.info("closed"); },
  children: jsx(Text, { children: "inside" }) }), { surface: "debug" });"#,
        r#"export default {
  "Back and its close box close the page": async (game, assert) => {
    await game.frames(1);
    game.ui.openDebug();
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, true);
    game.ui.nav("back");
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, false, "Back closes it");
    assert.deepEqual(game.logs.map((l) => l.text), ["closed"], "onClose, once");
    game.ui.openDebug();
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, true);
    game.ui.close(game.ui.debugPage());
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, false, "its close box closes it");
    assert.deepEqual(game.logs.map((l) => l.text), ["closed", "closed"], "onClose, once");
    assert.throws(() => game.ui.close(game.ui.debugPage()), /no window/, "closed: no close box to press");
  },
};"#,
    );
    // (a Window needs ui.settings: the debug page's mod asks for it)
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""ui.hud"]"#, r#""ui.hud", "ui.settings"]"#)));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "Back and its close box close the page").status, Status::Passed, "{r:#?}");
}

/// The fake game presses a close box where the player can: the part of it on the game's picture. A debug page its
/// style moves past the picture's right edge has no close box to press there: `close()` says so and the page stays
/// open (BeanBot F6: the box's middle off the picture was pressed all the same).
#[test]
fn a_close_box_off_the_picture_is_not_pressed() {
    let s = a_mod(
        "debug-off",
        r#"import { Text, Window, mount, styles } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
const st = styles({ far: { translate: { x: 4000 } } });
mount(jsx(Window, { title: "Far", style: st.far, children: jsx(Text, { children: "inside" }) }), { surface: "debug" });"#,
        r#"export default {
  "off the picture": async (game, assert) => {
    await game.frames(1);
    game.ui.openDebug();
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, true);
    assert.throws(() => game.ui.close(game.ui.debugPage()), /off the game's picture/);
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, true, "not closed");
  },
};"#,
    );
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""ui.hud"]"#, r#""ui.hud", "ui.settings"]"#)));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "off the picture").status, Status::Passed, "{r:#?}");
}

/// Two mods with a debug page each: `debugPage()` is the one open, whichever mod's, so `close()` on it presses the
/// close box the player sees (it was the first mounted, open or not); with none open it is the first mounted, as before.
#[test]
fn the_debug_page_a_test_reads_is_the_one_open_when_two_mods_mount_one() {
    let s = a_mod(
        "debug-two",
        r#"import { Text, Window, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
mount(jsx(Window, { title: "Mine", children: jsx(Text, { children: "inside" }) }), { surface: "debug" });"#,
        r#"export default {
  "the open page is the one read and closed": async (game, assert) => {
    game.addMod("other");
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, false, "none open: the first mounted");
    for (const [mod, title] of [["local/other", "Theirs"], [undefined, "Mine"]]) {
      game.ui.openDebug(mod);
      await game.frames(2);
      const page = game.ui.debugPage();
      assert.deepEqual([page.title, page.open], [title, true], "the page open is the one read");
      game.ui.close(page);
      await game.frames(2);
      assert.equal(game.ui.debugPage().open, false, title + ": closed by its close box");
    }
  },
};"#,
    );
    // (a Window needs ui.settings: each debug page's mod asks for it)
    s.write("mod.toml", crate::testing::toml_of(&MANIFEST.replace(r#""ui.hud"]"#, r#""ui.hud", "ui.settings"]"#)));
    s.write(
        "other/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/other", "name": "O", "version": "0.1.0", "api": "0.1", "runtime": "js", "entry": "main.js",
  "permissions": ["ui.settings"] }"#,
        ),
    );
    s.write(
        "other/main.js",
        r#"import { Text, Window, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
mount(jsx(Window, { title: "Theirs", children: jsx(Text, { children: "inside" }) }), { surface: "debug" });"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the open page is the one read and closed").status, Status::Passed, "{r:#?}");
}

/// Back reaches a debug page's host only when the page passes it on, as in the game: with a Choice's dropdown open it
/// closes the dropdown, and an enabled `@back` control of the page is pressed in its place.
#[test]
fn back_closes_a_debug_page_only_when_the_page_passes_it_to_its_host() {
    let manifest = crate::testing::toml_of(&MANIFEST.replace(r#""ui.hud"]"#, r#""ui.hud", "ui.settings"]"#));
    let s = a_mod(
        "debug-back-dropdown",
        r#"import { ChoiceBase, Window, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
const style = { size: { width: 300, height: 60 } };
mount(jsx(Window, { title: "Dbg",
  children: jsx(ChoiceBase, { style, options: ["A", "B", "C"], value: 0, onChange: () => {} }) }), { surface: "debug" });"#,
        r#"export default {
  "Back closes the dropdown, then the page": async (game, assert) => {
    await game.frames(1);
    game.ui.openDebug();
    await game.frames(2);
    game.ui.click(game.ui.find({ kind: "Choice" }));
    await game.frames(2);
    assert.notEqual(game.ui.dropdown(), null, "its dropdown is open");
    game.ui.nav("back");
    await game.frames(2);
    assert.equal(game.ui.dropdown(), null, "Back closed the dropdown");
    assert.equal(game.ui.debugPage().open, true, "not the page");
    game.ui.nav("back");
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, false, "Back again closes the page");
  },
};"#,
    );
    s.write("mod.toml", manifest.clone());
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "Back closes the dropdown, then the page").status, Status::Passed, "{r:#?}");

    let s = a_mod(
        "debug-back-control",
        r#"import { Pressable, Text, Window, mount } from "longshot/ui";
import { jsx } from "longshot/ui/jsx-runtime";
import log from "longshot/log";
mount(jsx(Window, { title: "Dbg", children: jsx(Pressable, { focusKey: "@back", onPress: () => { log.info("back"); },
  children: jsx(Text, { children: "Back" }) }) }), { surface: "debug" });"#,
        r#"export default {
  "Back presses the page's own Back control": async (game, assert) => {
    await game.frames(1);
    game.ui.openDebug();
    await game.frames(2);
    game.ui.nav("back");
    await game.frames(2);
    assert.deepEqual(game.logs.map((l) => l.text), ["back"], "its @back control heard Back");
    assert.equal(game.ui.debugPage().open, true, "the page stays open: its host was not asked");
    const page = game.ui.debugPage();
    if (page?.open) game.ui.close(page);
    await game.frames(2);
    assert.equal(game.ui.debugPage().open, false, "its close box still closes it");
  },
};"#,
    );
    s.write("mod.toml", manifest);
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "Back presses the page's own Back control").status, Status::Passed, "{r:#?}");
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

/// A mod with many test files has each of them loaded and its tests listed: none is left out of a run that then passes.
#[test]
fn every_test_file_of_a_mod_with_many_runs() {
    let s = a_mod("many-files", "", "export default {};");
    let want: Vec<String> = (0..300).map(|i| format!("t{i:03}")).collect();
    for name in &want {
        s.write(&format!("test/{name}.test.js"), format!("export default {{ {name}: () => {{}} }};"));
    }
    let names = std::cell::RefCell::new(Vec::new());
    // (the names alone, listed in one game: a game for each test takes long)
    let list = |n: &str| {
        names.borrow_mut().push(n.to_owned());
        false
    };
    run_picked(s.path(), None, false, &mut |_| {}, Some(&list)).expect("a run");
    let names = names.into_inner();
    assert_eq!(names.len(), want.len(), "tests listed of those there");
    assert_eq!(names, want);
}

/// Test files that don't fit in a mod's memory fail the run, and the result says so and how many files there are, not
/// each one's path.
#[test]
fn test_files_past_the_memory_fail_the_run_and_say_so() {
    let s = a_mod("over-memory", "", "export default { t: () => {} };");
    s.write("test/big.test.js", "const a = []; for (;;) a.push(new Array(1e5).fill(0));");
    let mut b = FakeBuilder::new("over-memory");
    b.output = OutputMode::Json;
    let (r, text) = b.run(&["test", &s.path().to_string_lossy()]);
    assert!(r.is_err(), "the command fails: {text}");
    let doc: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON document");
    assert_eq!((&doc["ok"], &doc["result"]["passed"], &doc["result"]["failed"]), (&false.into(), &0.into(), &1.into()));
    let t = &doc["result"]["tests"][0];
    assert!(t["error"].as_str().is_some_and(|e| e.contains("64 MB a mod may use")), "{t}");
    assert_eq!(t["file"], "2 test files");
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

/// longshot/cinematics' own tests (game/modapi/cinematics/test, a mod that imports it): each must pass.
#[test]
fn the_cinematics_module_passes_its_tests() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modapi/cinematics/test");
    let r = super::run(&dir, None, false, &mut |_| {}).expect("a run");
    let failed: Vec<String> = r
        .tests
        .iter()
        .filter(|t| t.status.failed())
        .map(|t| format!("{}: {}: {}", t.file, t.name, t.message.lines().take(8).collect::<Vec<_>>().join(" | ")))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(r.counts().0 >= 50, "the tests found: {:?}", r.counts());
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

/// A game starts with the fake renderer's statistics as a new game's: nothing measured, no raw frames, nothing asked. A
/// game before it (an earlier test of the same process, as the FPS counter's shards are) whose test set statistics and
/// whose mod asked for a detail, never read by `game.frameStatsAsked`, leaves none of it to the next one, which would
/// read the ask as its own mod's. Both games run under one hold of `ONE_GAME`, so no other test's game comes between
/// them to read or clear what the first one left.
#[test]
fn a_game_starts_with_no_frame_statistics_asked() {
    use host_sys::settings_link as link;
    let s = Scratch::new("frame-stats-asked");
    for (dir, id, main) in [
        (
            "asks",
            "local/asks",
            r#"import stats from "longshot/stats";
import { update } from "longshot/game";
update.on(() => stats.frame("fps", false));"#,
        ),
        ("quiet", "local/quiet", ""),
    ] {
        s.write(
            &format!("{dir}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "{id}", "name": "{dir}", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["stats.read", "state.read"] }}"#
            )),
        );
        s.write(&format!("{dir}/src/main.js"), main);
    }
    s.write(
        "asks/test/t.test.js",
        r#"export default {
  "a mod that asks, its test reading nothing": async (game, assert) => {
    game.frameStats({ fps: 60, samples: [{ at: 1, ms: 16 }, { at: 2, ms: 17 }] });
    await game.frames(5);
    assert.ok(true);
  },
};"#,
    );
    s.write(
        "quiet/test/t.test.js",
        r#"export default {
  "a mod that asks nothing: nothing asked": async (game, assert) => {
    await game.frames(5);
    assert.deepEqual(game.frameStatsAsked, { detail: null, render: false }, "the game before this one's ask is not this one's");
  },
};"#,
    );
    let game = |dir: &str| {
        let path = s.path().join(dir);
        let text =
            api::manifest::file::read(&path, usize::MAX).expect("read").expect("a mod.toml").json().expect("json");
        let manifest = Arc::new(api::manifest::parse(&text, api::manifest::Reader::Player).expect("a manifest"));
        let root = std::fs::canonicalize(&path).expect("the folder");
        let tests = find_tests(&root);
        (session::Session::new(&root, manifest), tests)
    };
    let passed = |r: Result<serde_json::Value, String>, what: &str| {
        let r = r.unwrap_or_else(|why| panic!("{what}: the runner ran: {why}"));
        let t = &r["tests"][0];
        assert_eq!(t["status"].as_str(), Some("passed"), "{what}: {t}");
    };
    let _one = ONE_GAME.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut first, tests) = game("asks");
    passed(first.run(tests, None, 0, &mut |_| {}), "the first game");
    drop(first);
    assert_ne!(link::fake_stats_asked(), 0, "the first game leaves its mod's ask, unread");
    assert!(link::frame_stats(0).is_some(), "and the statistics its test set");
    assert_eq!(link::frame_samples(i64::MIN).len(), 2, "and their raw frames");
    let (mut second, tests) = game("quiet");
    assert_eq!(link::fake_stats_asked(), 0, "a new game: nothing asked");
    assert!(link::frame_stats(0).is_none(), "none measured");
    assert!(link::frame_samples(i64::MIN).is_empty(), "no raw frames");
    passed(second.run(tests, None, 0, &mut |_| {}), "the second game");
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

/// A mod's save flags declared `shared = true` are reached through `save.flags.of(<its id>)` by the mods joined to it
/// by a dependency, either way (it depends on them, or they on it), each set told by `save.flagChanged` to the flags'
/// mod and the mods joined to it; one it keeps to itself is told to it alone, and is no shared flag. A mod with no
/// dependency between them is refused, as is one that does not run.
#[test]
fn a_mods_shared_save_flags_are_reached_by_the_mods_joined_to_it_either_way() {
    let s = Scratch::new("shared-save-flags");
    let manifest = |dir: &str, id: &str, deps: &str, flags: &str| {
        s.write(
            &format!("{dir}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "{id}", "name": "{dir}", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "storage"], "dependencies": [{deps}], "saveFlags": [{flags}] }}"#
            )),
        );
    };
    manifest("t", "local/t", r#""local/keeper""#, "");
    manifest(
        "keeper",
        "local/keeper",
        "",
        r#"{ "id": "met", "kind": "switch", "shared": true }, { "id": "kills", "kind": "counter", "max": 999,
  "shared": true }, { "id": "private", "kind": "switch" }"#,
    );
    manifest("up", "local/up", r#""local/t""#, r#"{ "id": "seen", "kind": "switch", "shared": true }"#);
    manifest("far", "local/far", "", r#"{ "id": "x", "kind": "switch", "shared": true }"#);
    s.write(
        "t/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import { save } from "longshot/storage";
save.flagChanged.on((c) => log.info(`heard ${c.mod} ${c.name} ${c.value} (${c.previous})`));
save.flagChanged.on((c) => log.info(`only seen: ${c.value}`), { name: "seen" });
const err = (f) => { try { return String(f()); } catch (e) { return e.name; } };
let n = 0;
update.on(() => {
  n += 1;
  if (n !== 2)
    return;
  const k = save.flags.of("local/keeper");
  log.info(`names ${k.names().join(",")}; has ${k.has("met")} ${k.has("private")}`);
  log.info(`get ${k.get("met")} ${err(() => k.get("private"))}`);
  k.set("kills", 5);
  log.info(`kills ${k.get("kills")} ${err(() => k.set("kills", 1000))}`);
  save.flags.of("local/up").set("seen", 1);
  log.info(`far ${err(() => save.flags.of("local/far"))}; none ${err(() => save.flags.of("local/none"))}`);
});"#,
    );
    s.write(
        "keeper/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import { save } from "longshot/storage";
save.flagChanged.on((c) => log.info(`keeper heard ${c.mod} ${c.name} ${c.value} (${c.previous})`));
let n = 0;
update.on(() => {
  n += 1;
  if (n === 3)
    save.flags.set("private", 1);
});"#,
    );
    for dir in ["up", "far"] {
        s.write(&format!("{dir}/src/main.js"), "// (its flags alone)\n");
    }
    s.write(
        "t/test/t.test.js",
        r#"export default {
  "joined either way": async (game, assert) => {
    const keeper = game.addMod("../keeper");
    game.addMod("../up");
    game.addMod("../far");
    await game.frames(5);
    assert.deepEqual(game.logs.map((l) => l.text), [
      "names met,kills; has true false",
      "get 0 UnknownNameError",
      "kills 5 ArgumentError",
      "far PermissionError; none NotAvailableError",
      "heard local/keeper kills 5 (0)",
      "heard local/up seen 1 (0)",
      "only seen: 1",
    ]);
    assert.deepEqual(keeper.logs.map((l) => l.text), ["keeper heard local/keeper kills 5 (0)",
      "keeper heard local/keeper private 1 (0)"]);
    assert.deepEqual(game.storedFlags(undefined, "local/keeper"), { kills: 5, private: 1 });
    assert.deepEqual(game.storedFlags(undefined, "local/up"), { seen: 1 });
    assert.deepEqual(game.storedFlags(), {}, "the tested mod's own: none");
  },
};"#,
    );
    passes(&s, "t");
}

/// A campaign with no code (no entry: its content and data, loaded in the run, never running, as the game's loader loads
/// it) has its shared save flags reached by a system joined to it: read, set, and each set told to the joined mods by
/// `save.flagChanged`. Sets of both owners' flags in one frame, interleaved, are told in the order they were set (not
/// grouped by owner) to a mod joined to both, and each only to the mods joined to its owner. A mod with code that stopped is not loaded any more:
/// `NotAvailableError`. The campaign's test acts with its grants (its only code).
#[test]
fn a_campaign_with_no_code_has_its_shared_flags_read_and_set_by_a_joined_system() {
    let s = Scratch::new("no-code-save-flags");
    s.write(
        "root/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/root", "name": "Root", "version": "0.1.0", "api": "0.1", "permissions": ["storage"],
  "saveFlags": [{ "id": "doorOpen", "kind": "switch", "shared": true }] }"#,
        ),
    );
    let coded = |dir: &str, id: &str, deps: &str, flags: &str| {
        s.write(
            &format!("{dir}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "{id}", "name": "{dir}", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "storage"], "dependencies": [{deps}], "saveFlags": [{flags}] }}"#
            )),
        );
    };
    coded("sys", "local/sys", r#""local/root", "local/lamp""#, "");
    coded("lamp", "local/lamp", "", r#"{ "id": "lit", "kind": "switch", "shared": true }"#);
    coded("hears", "local/hears", r#""local/root""#, "");
    s.write(
        "sys/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import { save } from "longshot/storage";
const err = (f) => { try { return String(f()); } catch (e) { return e.name; } };
let n = 0;
update.on(() => {
  n += 1;
  if (n === 2) {
    const root = save.flags.of("local/root");
    log.info(`names ${root.names().join(",")}; door ${root.get("doorOpen")}`);
    root.set("doorOpen", 1);
    save.flags.of("local/lamp").set("lit", 1);
    root.set("doorOpen", 0);
    root.set("doorOpen", 1);
    log.info(`door ${root.get("doorOpen")}; lamp ${save.flags.of("local/lamp").get("lit")}`);
  }
  if (n === 6)
    log.info(`lamp stopped: ${err(() => save.flags.of("local/lamp"))}`);
});
save.flagChanged.on((c) => log.info(`heard ${c.mod} ${c.name} ${c.value} (${c.previous})`));"#,
    );
    s.write(
        "lamp/src/main.js",
        r#"import log from "longshot/log";
import { save } from "longshot/storage";
save.flagChanged.on((c) => log.info(`heard ${c.mod} ${c.name} ${c.value} (${c.previous})`));"#,
    );
    s.write(
        "hears/src/main.js",
        r#"import log from "longshot/log";
import { save } from "longshot/storage";
save.flagChanged.on((c) => log.info(`heard ${c.mod} ${c.name} ${c.value} (${c.previous})`));"#,
    );
    s.write(
        "root/test/root.test.js",
        r#"import items from "longshot/items";
export default {
  "a joined system reads and sets its shared flags, flagChanged told": async (game, assert) => {
    const sys = game.addMod("../sys");
    const lamp = game.addMod("../lamp");
    const hears = game.addMod("../hears");
    await game.frames(4);
    lamp.stop();
    await game.frames(4);
    assert.deepEqual(sys.logs.map((l) => l.text), ["names doorOpen; door 0", "door 1; lamp 1",
      "heard local/root doorOpen 1 (0)", "heard local/lamp lit 1 (0)", "heard local/root doorOpen 0 (1)",
      "heard local/root doorOpen 1 (0)", "lamp stopped: NotAvailableError"],
      "joined to both owners: every set, in the order they were set, the owners' interleaved");
    assert.deepEqual(lamp.logs.map((l) => l.text), ["heard local/lamp lit 1 (0)"], "the owner: its own flag's");
    assert.deepEqual(hears.logs.map((l) => l.text), ["heard local/root doorOpen 1 (0)",
      "heard local/root doorOpen 0 (1)", "heard local/root doorOpen 1 (0)"], "joined to root alone");
    assert.deepEqual(game.storedFlags(undefined, "local/root"), { doorOpen: 1 });
    game.grant("items.read");
    await game.frames(1);
    assert.ok(items.held("Weapon_Sword_Kokiri") !== undefined, "its test acts with its grants");
  },
};"#,
    );
    passes(&s, "root");
}

/// A campaign with no code has its storage opened at its manifest's version as it is loaded (the game's loader opens
/// it the same): a slot that a newer version of it wrote is refused to the system joined to it (`NewerDataError`,
/// read or set) and kept as it is by a save; a slot of its own version is read and set.
#[test]
fn a_campaign_with_no_code_refuses_a_slot_that_a_newer_version_of_it_wrote() {
    let s = Scratch::new("no-code-newer-slot");
    s.write(
        "root/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/root", "name": "Root", "version": "0.1.0", "api": "0.1", "permissions": ["storage"],
  "saveFlags": [{ "id": "doorOpen", "kind": "switch", "shared": true }] }"#,
        ),
    );
    s.write(
        "sys/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/sys", "name": "Sys", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "storage"], "dependencies": ["local/root"] }"#,
        ),
    );
    s.write(
        "sys/src/main.js",
        r#"import log from "longshot/log";
import { save } from "longshot/storage";
const err = (f) => { try { return String(f()); } catch (e) { return e.name; } };
save.loaded.on((e) => {
  if (e.slot === null)
    return;
  const root = save.flags.of("local/root");
  log.info(`slot ${e.slot}: get ${err(() => root.get("doorOpen"))}, set ${err(() => root.set("doorOpen", 0))}`);
});"#,
    );
    s.write(
        "root/test/root.test.js",
        r#"export default {
  "a newer version's slot is refused and kept, its own version's read": async (game, assert) => {
    const sys = game.addMod("../sys");
    game.seedStorage("save", { "": { doorOpen: 1 } }, { modVersion: "0.2.0", slot: 3 });
    game.seedStorage("save", { "": { doorOpen: 1 } }, { slot: 4 });
    await game.frames(2);
    game.loadSlot(3);
    await game.frames(2);
    game.saveGame(3);
    await game.frames(2);
    assert.deepEqual(game.storedFlags(3), { doorOpen: 1 }, "the newer version's file is kept as it is");
    game.loadSlot(4);
    await game.frames(2);
    game.saveGame(4);
    await game.frames(2);
    assert.deepEqual(sys.logs.map((l) => l.text), ["slot 3: get NewerDataError, set NewerDataError",
      "slot 4: get 1, set null"]);
    assert.deepEqual(game.storedFlags(4), { doorOpen: 0 });
  },
};"#,
    );
    passes(&s, "root");
}

/// A mod with no code tested alone (no other mod beside it) has what a mod's start gives its storage: the save's
/// moments are followed, so a slot's flags are read when the game loads it and kept when it saves into another, and
/// its store is opened at its manifest's version, so a slot a newer version of it wrote is refused. Its test's own
/// data (the runner's store) is kept by a save and read again as well, with flags declared or none.
#[test]
fn a_mod_with_no_code_tested_alone_saves_and_reloads_its_flags() {
    let s = Scratch::new("no-code-alone");
    s.write(
        "root/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/root", "name": "Root", "version": "0.1.0", "api": "0.1", "permissions": ["storage"],
  "saveFlags": [{ "id": "doorOpen", "kind": "switch", "shared": true }, { "id": "visits", "kind": "counter", "max": 9 }] }"#,
        ),
    );
    s.write(
        "root/test/root.test.js",
        r#"export default {
  "a slot's flags are read at its load, kept by a save, and a newer version's refused": async (game, assert) => {
    game.seedStorage("save", { "": { doorOpen: 1, visits: 3 } }, { slot: 3 });
    game.seedStorage("save", { "": { visits: 9 } }, { modVersion: "0.2.0", slot: 5 });
    await game.frames(1);
    assert.deepEqual(game.storedFlags(), {}, "the title screen: none");
    game.loadSlot(3);
    await game.frames(2);
    assert.deepEqual(game.storedFlags(), { doorOpen: 1, visits: 3 }, "the slot's, read at its load");
    game.saveGame(4);
    await game.frames(2);
    assert.deepEqual(game.storedFlags(4), { doorOpen: 1, visits: 3 }, "the save kept them");
    game.loadSlot(5);
    await game.frames(2);
    assert.deepEqual(game.storedFlags(), {}, "a newer version's slot is refused, not read");
    game.saveGame(5);
    await game.frames(2);
    assert.deepEqual(game.storedFlags(5), { visits: 9 }, "and kept as it is");
    game.loadSlot(4);
    await game.frames(2);
    assert.deepEqual(game.storedFlags(), { doorOpen: 1, visits: 3 }, "read again from the slot saved");
  },
};"#,
    );
    passes(&s, "root");
    s.write(
        "plain/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/plain", "name": "Plain", "version": "0.1.0", "api": "0.1",
  "permissions": ["state.read", "storage"] }"#,
        ),
    );
    // (its test's own storage.save data, written in a frame as a mod's code writes: kept by a save, the change after it
    // dropped by the slot's load)
    s.write(
        "plain/test/plain.test.js",
        r#"import { update } from "longshot/game";
import { save } from "longshot/storage";
const todo = [];
async function inFrame(game, f) {
  let out;
  todo.push(() => { out = f(); });
  await game.frames(1);
  return out;
}
export default {
  "no flags: its test's data is kept by a save and read again": async (game, assert) => {
    await game.frames(1);
    update.on(() => { while (todo.length) todo.shift()(); });
    await inFrame(game, () => save.set("note", "kept"));
    game.saveGame(2);
    await game.frames(2);
    await inFrame(game, () => save.set("note", "not saved"));
    game.loadSlot(2);
    await game.frames(2);
    assert.equal(await inFrame(game, () => save.get("note")), "kept");
  },
};"#,
    );
    passes(&s, "plain");
}

/// A burst of shared flag changes across joined mods in one acquire phase: 600 sets in one update, of two mods' flags
/// in turn, are each told at the next frame's `save.flagChanged` to every mod joined to the flag's mod and to that
/// mod, in the order they were set, all in that one frame, and to no mod that is not joined; no listener faults or is
/// stopped, and the script's time for the frame stays under a callback's budget.
#[test]
fn a_burst_of_shared_flag_changes_is_told_in_order_to_every_joined_mod_in_one_frame() {
    let s = Scratch::new("shared-save-flags-burst");
    let manifest = |dir: &str, deps: &str, flags: &str| {
        s.write(
            &format!("{dir}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "local/{dir}", "name": "{dir}", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "storage"], "dependencies": [{deps}], "saveFlags": [{flags}] }}"#
            )),
        );
    };
    let counters = |n: usize| {
        (0..n)
            .map(|i| format!(r#"{{ "id": "c{i}", "kind": "counter", "max": 999, "shared": true }}"#))
            .collect::<Vec<_>>()
            .join(", ")
    };
    manifest("t", r#""local/keeper""#, "");
    manifest("keeper", "", &counters(16));
    manifest("up", r#""local/t""#, &counters(8));
    manifest("hears", r#""local/keeper""#, "");
    manifest("far", "", "");
    // (each listener keeps what it hears, and says at its update, once more came, what came so far: how many, of which
    // mods, whether in the order set (the i-th set of a mod's flags was of flag c<i % its count> to i + 1), and in how
    // many frames)
    let listener = r#"import { update } from "longshot/game";
import log from "longshot/log";
import { save } from "longshot/storage";
const heard = [];
save.flagChanged.on((c) => heard.push(c));
const counts = { "local/keeper": 16, "local/up": 8 };
let n = 0;
let said = 0;
update.on(() => {
  n += 1;
  if (n === 2)
    burst();
  if (heard.length === said)
    return;
  said = heard.length;
  const by = {};
  let inOrder = true;
  for (const c of heard) {
    const i = by[c.mod] ?? 0;
    by[c.mod] = i + 1;
    inOrder &&= c.name === `c${i % counts[c.mod]}` && c.value === i + 1;
  }
  const frames = new Set(heard.map((c) => c.frame)).size;
  log.info(`heard ${heard.length} ${JSON.stringify(by)} in order ${inOrder} in ${frames} frame(s)`);
});
"#;
    s.write(
        "t/src/main.js",
        format!(
            r#"{listener}function burst() {{
  const keeper = save.flags.of("local/keeper");
  const up = save.flags.of("local/up");
  for (let i = 0; i < 300; i += 1) {{
    keeper.set(`c${{i % 16}}`, i + 1);
    up.set(`c${{i % 8}}`, i + 1);
  }}
}}"#
        ),
    );
    for dir in ["keeper", "up", "hears", "far"] {
        s.write(&format!("{dir}/src/main.js"), format!("{listener}function burst() {{}}\n"));
    }
    s.write(
        "t/test/t.test.js",
        r#"export default {
  "600 changes of two mods' flags in one update": async (game, assert) => {
    const mods = ["keeper", "up", "hears", "far"].map((dir) => game.addMod(`../${dir}`));
    await game.frames(8);
    const said = (m) => m.logs.map((l) => l.text);
    assert.deepEqual(said(game), ['heard 600 {"local/keeper":300,"local/up":300} in order true in 1 frame(s)']);
    const [keeper, up, hears, far] = mods;
    assert.deepEqual(said(keeper), ['heard 300 {"local/keeper":300} in order true in 1 frame(s)']);
    assert.deepEqual(said(up), ['heard 300 {"local/up":300} in order true in 1 frame(s)']);
    assert.deepEqual(said(hears), ['heard 300 {"local/keeper":300} in order true in 1 frame(s)']);
    assert.deepEqual(said(far), [], "not joined: told nothing");
    for (const m of [game, ...mods]) {
      assert.deepEqual(m.faults, [], `${m.id ?? "the tested mod"}: no fault`);
      assert.ok(m.started && !m.stopped, "still running");
    }
    // (the tested mod's 600 sets and the 600 calls of its listener, each in one frame: far under a callback's 50 ms)
    assert.ok(game.scriptTime.maxMs < 50, `${game.scriptTime.maxMs} ms`);
    const last = (count) => Object.fromEntries(Array.from({ length: count }, (_, k) => {
      let i = 299;
      while (i % count !== k)
        i -= 1;
      return [`c${k}`, i + 1];
    }));
    assert.deepEqual(game.storedFlags(undefined, "local/keeper"), last(16));
    assert.deepEqual(game.storedFlags(undefined, "local/up"), last(8));
  },
};"#,
    );
    passes(&s, "t");
}

/// A campaign with no code that declares the ceiling's 1024 save flags (`saveFlagsMax`), all of them set together by a
/// system joined to it in one update: each change is told to the joined listeners, in order, in one frame (1024 wait
/// at most: one more that frame is `LimitError` and changes nothing); a save keeps them all, and a load reads them
/// again from the slot, telling no change.
#[test]
fn a_campaigns_1024_shared_flags_set_together_are_all_told_saved_and_read_again() {
    let s = Scratch::new("no-code-flags-ceiling");
    let flags: Vec<String> =
        (0..1024).map(|i| format!(r#"{{ "id": "f{i:04}", "kind": "counter", "max": 999, "shared": true }}"#)).collect();
    s.write(
        "root/mod.toml",
        crate::testing::toml_of(&format!(
            r#"{{ "id": "local/root", "name": "Root", "version": "0.1.0", "api": "0.1", "permissions": ["storage"],
  "saveFlagsMax": 1024, "saveFlags": [{}, {{ "id": "extra", "kind": "switch", "shared": true }}] }}"#,
            flags[..1023].join(", ")
        )),
    );
    let coded = |dir: &str| {
        s.write(
            &format!("{dir}/mod.toml"),
            crate::testing::toml_of(&format!(
                r#"{{ "id": "local/{dir}", "name": "{dir}", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "storage"], "dependencies": ["local/root"] }}"#
            )),
        );
    };
    coded("sys");
    coded("hears");
    s.write(
        "sys/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import { save } from "longshot/storage";
const err = (f) => { try { return String(f()); } catch (e) { return e.name; } };
let n = 0;
update.on(() => {
  n += 1;
  if (n !== 2)
    return;
  const root = save.flags.of("local/root");
  const names = root.names();
  names.forEach((name, i) => root.set(name, name === "extra" ? 1 : (i % 9) + 1));
  log.info(`set ${names.length}; one more: ${err(() => root.set("f0000", 500))}; f0000 ${root.get("f0000")}`);
});
// (one change later, after the test's save)
update.on(() => {
  if (n === 12)
    save.flags.of("local/root").set("f0000", 500);
});"#,
    );
    s.write(
        "hears/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import { save } from "longshot/storage";
const heard = [];
save.flagChanged.on((c) => heard.push(c), { mod: "local/root" });
function told() {
  const names = save.flags.of("local/root").names();
  const inOrder = heard.every((c, i) => c.name === names[i] && c.previous === 0
    && c.value === (c.name === "extra" ? 1 : (i % 9) + 1));
  return `heard ${heard.length} in order ${inOrder} in ${new Set(heard.map((c) => c.frame)).size} frame(s)`;
}
let said = 0;
update.on(() => {
  if (heard.length !== said)
    log.info(told());
  said = heard.length;
});"#,
    );
    s.write(
        "root/test/root.test.js",
        r#"export default {
  "1024 flags set in one update, told, saved and read again": async (game, assert) => {
    const sys = game.addMod("../sys");
    const hears = game.addMod("../hears");
    await game.frames(6);
    assert.deepEqual(sys.logs.map((l) => l.text), ["set 1024; one more: LimitError; f0000 1"]);
    assert.deepEqual(hears.logs.map((l) => l.text), ["heard 1024 in order true in 1 frame(s)"]);
    assert.deepEqual([sys.faults, hears.faults], [[], []]);
    const names = game.manifest.saveFlags.map((f) => f.id);
    const set = Object.fromEntries(names.map((name, i) => [name, name === "extra" ? 1 : (i % 9) + 1]));
    assert.equal(names.length, 1024);
    game.saveGame(3);
    await game.frames(2);
    assert.deepEqual(game.storedFlags(3), set, "the save kept each as it was set");
    // (one changed after the save, then the slot loaded again: the save's values, and the load tells no change)
    for (let i = 0; i < 20 && game.storedFlags().f0000 !== 500; i += 1)
      await game.frames(1);
    assert.equal(game.storedFlags().f0000, 500);
    game.loadSlot(3);
    await game.frames(4);
    assert.deepEqual(game.storedFlags(), set, "read again from the slot");
    assert.deepEqual(hears.logs.map((l) => l.text), ["heard 1024 in order true in 1 frame(s)",
      "heard 1025 in order false in 2 frame(s)"], "the one change after the save told, the load told as no change");
    assert.ok(sys.started && !sys.stopped && hears.started && !hears.stopped, "still running");
  },
};"#,
    );
    passes(&s, "root");
}

/// A mod declaring the ceiling's 1024 save flags (`saveFlagsMax`), each set to its longest value: kept with a save,
/// read again from that slot, and listed whole in one answer of the inspector's.
#[test]
fn a_mods_1024_save_flags_are_kept_with_a_save_and_inspected_in_one_answer() {
    let s = Scratch::new("save-flags-ceiling");
    s.write(
        "insp/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "system/insp", "name": "Insp", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "mods.inspect"],
  "system": { "enabled": "with-mods", "required": false } }"#,
        ),
    );
    s.write(
        "insp/src/main.js",
        r#"import { update } from "longshot/game";
import log from "longshot/log";
import { inspectSaveFlags } from "longshot/mods";
let n = 0;
update.on(() => {
  n += 1;
  if (n !== 4)
    return;
  const all = inspectSaveFlags("local/keeper");
  log.info(`${all.length} ${all.filter((f) => f.value === -2147483648).length}`);
});"#,
    );
    let flags: Vec<String> =
        (0..1024).map(|i| format!(r#"{{ "id": "{i:0>64}", "kind": "counter", "min": -2147483648 }}"#)).collect();
    s.write(
        "keeper/mod.toml",
        crate::testing::toml_of(&format!(
            r#"{{ "id": "local/keeper", "name": "Keeper", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read", "storage"], "saveFlagsMax": 1024, "saveFlags": [{}] }}"#,
            flags.join(", ")
        )),
    );
    s.write(
        "keeper/src/main.js",
        r#"import { update } from "longshot/game";
import { save } from "longshot/storage";
let n = 0;
update.on(() => {
  n += 1;
  if (n !== 2)
    return;
  for (const id of save.flags.names())
    save.flags.set(id, -2147483648);
});"#,
    );
    s.write(
        "insp/test/t.test.js",
        r#"export default {
  "1024 flags": async (game, assert) => {
    game.addMod("../keeper");
    await game.frames(5);
    assert.deepEqual(game.logs.map((l) => l.text), ["1024 1024"]);
    game.saveGame(3);
    await game.frames(2);
    game.loadSlot(3);
    await game.frames(2);
    const stored = game.storedFlags(3, "local/keeper");
    assert.equal(Object.keys(stored).length, 1024);
    assert.ok(Object.values(stored).every((v) => v === -2147483648));
  },
};"#,
    );
    passes(&s, "insp");
}

/// Longshot's inspector reads a mod's save flags with their values (`inspectSaveFlags`, mods.inspect) and sets one
/// as the mod's own `set` would (`setSaveFlag`, mods.control), refused the same way.
#[test]
fn the_inspector_reads_and_sets_a_mods_save_flags() {
    let s = Scratch::new("inspect-save-flags");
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
import { inspectSaveFlags, setSaveFlag } from "longshot/mods";
const err = (f) => { try { return String(f()); } catch (e) { return e.name; } };
const values = () => inspectSaveFlags("local/keeper").map((f) => `${f.name}=${f.value}`).join(" ");
let n = 0;
update.on(() => {
  n += 1;
  if (n !== 2)
    return;
  const [met, kills] = inspectSaveFlags("local/keeper");
  log.info(JSON.stringify(met));
  log.info(`${kills.kind} ${kills.min}..${kills.max} shared ${kills.shared}`);
  setSaveFlag("local/keeper", "kills", 7);
  log.info(`${values()}; ${err(() => setSaveFlag("local/keeper", "kills", 1000))} ${err(() => setSaveFlag("local/keeper", "nope", 1))}`);
});"#,
    );
    s.write(
        "keeper/mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/keeper", "name": "Keeper", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["storage"],
  "saveFlags": [{ "id": "met", "kind": "switch" }, { "id": "kills", "kind": "counter", "max": 999, "shared": true }] }"#,
        ),
    );
    s.write("keeper/src/main.js", "// (its flags alone)\n");
    s.write(
        "insp/test/t.test.js",
        r#"export default {
  "its save flags": async (game, assert) => {
    game.addMod("../keeper");
    await game.frames(3);
    assert.deepEqual(game.logs.map((l) => l.text), [
      '{"name":"met","kind":"switch","min":0,"max":1,"default":0,"shared":false,"value":0}',
      "counter 0..999 shared true",
      "met=0 kills=7; ArgumentError UnknownNameError",
    ]);
    assert.deepEqual(game.storedFlags(undefined, "local/keeper"), { kills: 7 });
  },
};"#,
    );
    passes(&s, "insp");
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
    // Prepare the other slot first. Saving there after the grant would continue this playthrough in slot 1.
    game.saveGame(1);
    game.saveGame(0);
    game.setState({ mode: "movie" });
    await game.frames(1);
    game.setSetting("key", "a");
    await game.frames(1);
    assert.deepEqual(game.grants.map((g) => [g.key, g.slot, g.state]), [["a", 0, "queued"]]);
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
  "a grant waiting for delivery follows Save as New": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(0);
    game.setState({ mode: "movie" });
    await game.frames(1);
    game.setSetting("key", "c");
    await game.frames(1);
    const rows = () => game.grants.map((g) => [g.key, g.slot, g.state]);
    assert.deepEqual(rows(), [["c", 0, "queued"]]);
    game.saveGame(1);
    await game.frames(1);
    assert.deepEqual(rows(), [["c", 1, "queued"]]);
    game.loadSlot(0);
    await game.frames(3);
    assert.deepEqual(rows(), [["c", 1, "queued"]], "not delivered in the old slot");
    game.loadSlot(1);
    await game.frames(3);
    assert.deepEqual(rows(), [["c", 1, "given"]], "delivered in the continuing slot");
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
    assert_eq!(r.tests.len(), 3, "{r:#?}");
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
    assert!(!session.services().writes_from(&api::ModId::new("tests:local/t")), "nor any write of its made");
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

/// The mod's own files read at the call, in its content module: a file over a read's 4 MB is there, so it is
/// `LimitError` and not `NotFoundError`, as `text` and `bytes` say it in the mod's script.
#[test]
fn a_sync_read_of_a_file_over_the_limit_is_a_limit_error() {
    let s = a_mod(
        "files-sync-limit",
        r#"import files from "longshot/files";
import log from "longshot/log";
for (const read of ["text", "bytes"])
  files[read]("data/over.dat").then(() => log.info(`${read}: read`), (e) => log.info(`${read}: ${e.name}`));"#,
        r#"export default {
  "limits": async (game, assert) => {
    await game.start();
    await game.frames(3);
    assert.equal(game.content.error, null);
    assert.deepEqual(game.logs.map((l) => l.text).sort(), [
      "bytes: LimitError", "bytesSync at 4 MB: 4194304", "bytesSync gone: NotFoundError", "bytesSync over: LimitError",
      "text: LimitError", "textSync at 4 MB: 4194304", "textSync gone: NotFoundError", "textSync over: LimitError",
    ]);
  },
};"#,
    );
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "content": "src/content.js", "permissions": ["content.add"], "multiplayer": "all" }"#,
        ),
    );
    s.write(
        "src/content.js",
        r#"import files from "longshot/files";
import log from "longshot/log";
const size = (read, name) => {
  try {
    const v = files[read](`data/${name}.dat`);
    return v.length ?? v.byteLength;
  } catch (e) { return e.name; }
};
for (const read of ["textSync", "bytesSync"]) {
  log.info(`${read} at 4 MB: ${size(read, "most")}`);
  log.info(`${read} over: ${size(read, "over")}`);
  log.info(`${read} gone: ${size(read, "gone")}`);
}"#,
    );
    let most = api::services::files::FILES_MAX;
    s.write("data/most.dat", vec![b'x'; most]);
    s.write("data/over.dat", vec![b'x'; most + 1]);
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "limits").status, Status::Passed, "{r:#?}");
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

/// A content module runs again at a later game's start (`game.fresh()`) of another Longshot (`setVersion`) or one with
/// other features (`removeFeature`), as the game uses no plan another Longshot made (issue 4444), and what it declared
/// is kept otherwise.
#[test]
fn the_content_module_runs_again_on_another_longshot() {
    let s = a_mod(
        "content-longshot",
        "",
        r#"const ids = (game) => Object.keys(game.content.names).sort().join(",");
// (`n` is not marked restart: it shows whether the module ran again, and does not make it)
const again = async (game, n) => {
  game.setSetting("n", n);
  await game.frames(1);
  game.fresh();
};
export default {
  "a feature the Longshot before lacked": async (game, assert) => {
    game.removeFeature("content.item.lateName");
    game.setSetting("n", 1);
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(game.content.error, null);
    assert.equal(ids(game), "Early1");
    await again(game, 2);
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(game.content.error, null);
    assert.equal(ids(game), "Late2", "the feature is there: the module ran again");
    await again(game, 3);
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Late2", "the same Longshot: what it declared is kept");
  },
  "the same features, removed in another order": async (game, assert) => {
    game.removeFeature("content.item.lateName");
    game.removeFeature("content.item.independentSlot");
    game.setSetting("n", 1);
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Early1");
    await again(game, 2);
    game.removeFeature("content.item.independentSlot");
    game.removeFeature("content.item.lateName");
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Early1", "the same Longshot: what it declared is kept");
  },
  "another Longshot": async (game, assert) => {
    game.setVersion({ longshot: "1.0.0" });
    game.setSetting("n", 1);
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Late1");
    await again(game, 2);
    game.setVersion({ longshot: "1.0.0" });
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Late1", "the same version: what it declared is kept");
    await again(game, 3);
    game.setVersion({ longshot: "1.1.0" });
    game.enterMap("test-field");
    await game.frames(1);
    assert.equal(ids(game), "Late3", "another version: the module ran again");
  },
};"#,
    );
    let manifest = r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "content": "src/content.js", "multiplayer": "all", "permissions": ["content.add"],
  "settings": [{ "id": "n", "type": "slider", "label": "N", "min": 1, "max": 10, "step": 1, "default": 1 }] }"#;
    s.write("mod.toml", crate::testing::toml_of(manifest));
    s.write(
        "src/content.js",
        r#"import { has } from "longshot";
import { item } from "longshot/content";
import settings from "longshot/settings";
item({ id: `${has("content.item.lateName") ? "Late" : "Early"}${settings.get("n")}`, from: "Item_Test" });"#,
    );
    let r = run_dir(&s, None);
    let failed: Vec<String> =
        r.tests.iter().filter(|t| t.status != Status::Passed).map(|t| format!("{}: {}", t.name, t.message)).collect();
    assert_eq!(r.tests.len(), 3, "{r:#?}");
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

/// An animation file the mod makes on the player's PC is taken as made, in the actor's component and in its row: there
/// is no game to make it from.
#[test]
fn a_made_animation_file_is_in_the_component_and_the_row_the_test_reads() {
    let s = a_mod(
        "content-made-animations",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import log from "longshot/log";
let n = 0;
update.on(async () => {
  if (++n !== 2) return;
  for (const of of [await read.component(":Boss", "Animation"), await read.row("ActorInfo", ":Boss")]) {
    const names = of.AnimationResources.map((a) => a.ModelProjectName.replace(/^M[0-9a-f]{8}_Moves$/, "Last"));
    log.info(`read ${names.join(" ")}`);
  }
});"#,
        r#"export default { "both": async (game, assert) => {
    const own = { AnimationResources: [{ IsRetarget: false, ModelProjectName: "Own", SubModelProjectNames: [] }] };
    game.contentData({
      tables: { ActorInfo: [{ __RowId: "Enemy_Octorok", ...own }] },
      components: { Enemy_Octorok: { Animation: own } },
    });
    game.enterMap("test-field");
    const said = () => game.logs.filter((l) => l.text.startsWith("read ")).map((l) => l.text);
    await game.waitFor(() => said().length === 2, 60);
    assert.deepEqual(said(), ["read First Own Last", "read First Own Last"]);
  } };"#,
    );
    let perms = MANIFEST
        .replace("\"ui.hud\"", "\"content.add\", \"content.read\"")
        .replace("\"settings\":", "\"content\": \"src/content.js\", \"multiplayer\": \"all\", \"settings\":");
    s.write("mod.toml", crate::testing::toml_of(&perms));
    s.write(
        "src/content.js",
        r#"import { actor } from "longshot/content";
actor({ id: "Boss", from: "Enemy_Octorok", animations: [{ made: "First" }, { made: "Last", order: "last" }] });"#,
    );
    let t = run_dir(&s, None);
    let t = status_of(&t, "both");
    assert_eq!(t.status, Status::Passed, "{t:?}");
    // (one the mod's animationFile() makes: under the name it gives back)
    s.write(
        "src/content.js",
        r#"import { actor, animationFile } from "longshot/content";
const clips = [{ id: "Go", game: "Enemy_Thief_Animation", clip: "Run", rootScale: [2, 2, 2] }];
const last = animationFile({ id: "Moves", clips });
if (!/^M[0-9a-f]{8}_Moves$/.test(last)) throw new Error(last);
actor({ id: "Boss", from: "Enemy_Octorok", animations: [{ made: "First" }, { made: last, order: "last" }] });"#,
    );
    let t = run_dir(&s, None);
    let t = status_of(&t, "both");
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

/// `longshot/behaviour`'s callbacks each run whatever another threw, as the docs promise: a component attached to
/// (or declared for) actors already there spawns on each of them though its `onSpawn` throws for the first; a component
/// with no `onSpawn` hears `onRemoved`, and a spawn queued for a type a callback detached is dropped; a tree's call
/// made as the game leaves play (its flag not set back then), or while the frame's writes are full, is set back once it
/// can be, without stopping the mod or a second subscription, so the tree's next call is heard; a call ended (by its own
/// fn too, or in the frame of its reset) leaves its flag.
#[test]
fn behaviour_callbacks_run_past_a_throw_and_a_call_survives_an_event() {
    let s = Scratch::new("behaviour-faults");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/b", "name": "B", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "content": "src/content.js", "multiplayer": "all", "requires": ["content.actor"],
  "permissions": ["actors.read", "state.read", "state.write", "content.add"],
  "settings": [{ "id": "multi", "type": "slider", "label": "Multi", "min": 1, "max": 10, "step": 1, "default": 1 },
    { "id": "go", "type": "slider", "label": "Go", "min": 1, "max": 10, "step": 1, "default": 1 },
    { "id": "stop", "type": "slider", "label": "Stop", "min": 1, "max": 10, "step": 1, "default": 1 },
    { "id": "fill", "type": "slider", "label": "Fill", "min": 1, "max": 10, "step": 1, "default": 1 },
    { "id": "two", "type": "slider", "label": "Two", "min": 1, "max": 10, "step": 1, "default": 1 },
    { "id": "rearm", "type": "slider", "label": "Rearm", "min": 1, "max": 10, "step": 1, "default": 1 },
    { "id": "last", "type": "slider", "label": "Last", "min": 1, "max": 10, "step": 1, "default": 1 },
    { "id": "kill", "type": "slider", "label": "Kill", "min": 1, "max": 10, "step": 1, "default": 1 }] }"#,
        ),
    );
    s.write(
        "src/content.js",
        r#"import { actor } from "longshot/content";
actor({ id: "Ma", from: "Enemy_Octorok", scripts: ["b.Multi"] });
actor({ id: "Mb", from: "Enemy_Octorok", scripts: ["b.Multi"] });
"#,
    );
    s.write(
        "src/main.js",
        r#"import { attach, call, component, query, stats } from "longshot/behaviour";
import { flags, update, flagChanged, mapLoaded } from "longshot/game";
import settings, { changed } from "longshot/settings";
import log from "longshot/log";
let h = 0x811c9dc5;
for (const c of "local/b") h = Math.imul(h ^ c.charCodeAt(0), 0x01000193) >>> 0;
const word = "M" + h.toString(16).padStart(8, "0");
const PING = word + ".Ping", ONCE = word + ".Once", FILL = word + ".Fill", LAST = word + ".Last";
// (while "fill" is up, the frame's writes are full before the calls' flags are set back, at game.update and after it)
update.on(() => {
  if (settings.get("fill") !== 2) return;
  for (let i = 0; i < 1000; i++) {
    try { flags.set(FILL, i & 1); } catch { break; }
  }
});
const ping = call(PING, (v) => log.info(`called ${v}`));
changed.on("stop", () => ping.off());
// (a listener after the call's own, in the same frame: the call's reset is queued by then)
flagChanged.on((e) => { if (e.value && settings.get("kill") === 2) ping.off(); }, { flag: PING });
const one = call(ONCE, (v) => { log.info(`once ${v}`); one.off(); });
changed.on("rearm", () => call(ONCE, (v) => log.info(`again ${v}`)));
// (every subscription taken but one, which the call takes)
changed.on("last", () => {
  const subs = [];
  try { for (;;) subs.push(mapLoaded.on(() => {})); } catch (e) { log.info(`full: ${e.name}`); }
  subs[0].off();
  call(LAST, (v) => log.info(`last ${v}`));
});
query(word + ".Ask", () => settings.get("fill") * 3);   // (its answer meets the full frame too)
attach("Enemy_Wolfos", "b.Two");
const hO = attach("Enemy_Octorok", "b.Two");
changed.on("two", () => component("b.Two", {
  onSpawn: (a) => { log.info(`two ${a.type}`); if (a.type === "Enemy_Wolfos") hO.off(); },
}));
const once = (what) => { let n = 0; return (a) => { if (n++ === 0) throw new Error(`${what}: the first`); log.info(`${what} ${a.key}`); }; };
const Count = component("b.Count", { onSpawn: once("count") });
attach("Enemy_Wolfos", component("b.Gone", { onRemoved: (a) => log.info(`removed ${a.key}`) }));
attach("Enemy_Octorok", "b.Late");
changed.on("multi", () => {
  try { component("b.Multi", { onSpawn: once("multi") }); } catch (e) { log.info(`multi threw: ${e.message}`); }
});
changed.on("go", () => {
  try { attach("Enemy_Octorok", Count); } catch (e) { log.info(`attach threw: ${e.message}`); }
  try { component("b.Late", { onSpawn: once("late") }); } catch (e) { log.info(`component threw: ${e.message}`); }
  log.info(`actors ${stats().actors}`);
});
"#,
    );
    s.write(
        "test/t.test.js",
        r#"let h = 0x811c9dc5;
for (const c of "local/b") h = Math.imul(h ^ c.charCodeAt(0), 0x01000193) >>> 0;
const word = "M" + h.toString(16).padStart(8, "0");
const PING = word + ".Ping", ONCE = word + ".Once", FILL = word + ".Fill", ASK = word + ".Ask", LAST = word + ".Last";
const MA = `Enemy_${word}_Ma`, MB = `Enemy_${word}_Mb`;
const start = (game) => game.enterMap("test-field").setFlag(PING, 0, { kind: "int" }).setFlag(ONCE, 0, { kind: "int" })
  .setFlag(FILL, 0, { kind: "int" }).setFlag(ASK, 0, { kind: "int" }).setFlag(LAST, 0, { kind: "int" });
const said = (game, p) => game.logs.map((l) => l.text).filter((t) => t.startsWith(p));
export default {
  "spawned on each actor there": async (game, assert) => {
    start(game);
    for (const k of ["o1", "o2", "o3"])
      game.setActor(k, { type: "Enemy_Octorok", life: 8, maxLife: 8 });
    await game.frames(2);
    game.setSetting("go", 2);
    await game.frames(2);
    assert.equal(said(game, "count ").length, 2, JSON.stringify(game.logs));
    assert.equal(said(game, "late ").length, 2, JSON.stringify(game.logs));
    assert.deepEqual(said(game, "actors "), ["actors 3"]);
    assert.deepEqual(said(game, "attach threw"), ["attach threw: count: the first"], "the first throw, thrown after");
    assert.deepEqual(said(game, "component threw"), ["component threw: late: the first"]);
  },
  "removed with no onSpawn": async (game, assert) => {
    start(game);
    game.setActor("w", { type: "Enemy_Wolfos", life: 20, maxLife: 20 });
    await game.frames(2);
    game.removeActor("w");
    await game.frames(2);
    assert.equal(said(game, "removed ").length, 1, JSON.stringify(game.logs));
  },
  "a call heard in an event, then again in play": async (game, assert) => {
    start(game);
    await game.frames(2);
    game.setFlag(PING, 1);   // (a tree's set)
    game.setState({ mode: "movie" });   // (the serial point that hears it: an event)
    await game.frames(2);
    assert.deepEqual(said(game, "called "), ["called 1"]);
    game.setState({ mode: "play" });
    await game.frames(2);
    assert.equal(game.flag(PING), 0, "set back in play");
    game.setFlag(PING, 1);
    await game.frames(2);
    assert.deepEqual(said(game, "called "), ["called 1", "called 1"], "the next call heard");
  },
  "a call ended while its flag waits leaves the flag alone": async (game, assert) => {
    start(game);
    await game.frames(2);
    game.setFlag(PING, 1);
    game.setState({ mode: "movie" });
    await game.frames(2);
    game.setSetting("stop", 2);
    await game.frames(2);
    game.setState({ mode: "play" });
    await game.frames(3);
    assert.deepEqual(said(game, "called "), ["called 1"]);
    assert.equal(game.flag(PING), 1, "no write of 0 after off()");
  },
  "a call that ends itself in an event leaves its flag alone": async (game, assert) => {
    start(game);
    await game.frames(2);
    game.setFlag(ONCE, 1);
    game.setState({ mode: "movie" });
    await game.frames(2);
    game.setState({ mode: "play" });
    await game.frames(3);
    assert.deepEqual(said(game, "once "), ["once 1"]);
    assert.equal(game.flag(ONCE), 1, "no write of 0 after its own off()");
    game.setSetting("rearm", 2);
    await game.frames(2);
    assert.equal(game.flag(ONCE), 0, "a new call on the flag sets it back");
    game.setFlag(ONCE, 1);
    await game.frames(2);
    assert.deepEqual(said(game, "again "), ["again 1"], "the new call heard");
  },
  "a call that ends itself in play sets its flag back, as before": async (game, assert) => {
    start(game);
    await game.frames(2);
    game.setFlag(ONCE, 1);
    await game.frames(2);
    assert.deepEqual(said(game, "once "), ["once 1"]);
    assert.equal(game.flag(ONCE), 0, "set back in its last step");
  },
  "a call heard while the frame's writes are full is set back in the next, and the mod runs on": async (game, assert) => {
    start(game);
    await game.frames(2);
    game.setSetting("fill", 2);
    await game.frames(1);
    game.setFlag(PING, 1);
    await game.frames(1);
    assert.deepEqual(said(game, "called "), ["called 1"]);
    assert.equal(game.flag(PING), 1, "no room in its frame");
    await game.frames(2);
    assert.equal(game.flag(PING), 0, "set back before the next frame's writes, full again");
    await game.frames(3);
    assert.equal(game.flag(ASK), 3, "the answer of before: no room for 6");
    game.setSetting("fill", 3);
    await game.frames(3);
    assert.equal(game.flag(ASK), 9, "the query's answer, written once there is room");
    game.setFlag(PING, 1);
    await game.frames(2);
    assert.deepEqual(said(game, "called "), ["called 1", "called 1"], "the next call heard: the mod was not stopped");
  },
  "a call takes one subscription, and is set back after an event with none left": async (game, assert) => {
    start(game);
    await game.frames(2);
    game.setSetting("last", 2);
    await game.frames(2);
    assert.deepEqual(said(game, "full: "), ["full: LimitError"], JSON.stringify(game.logs));
    game.setFlag(LAST, 1);
    game.setState({ mode: "movie" });
    await game.frames(2);
    assert.equal(game.flag(LAST), 1, "not written in the event");
    game.setState({ mode: "play" });
    await game.frames(2);
    assert.equal(game.flag(LAST), 0, "set back in play");
    game.setFlag(LAST, 1);
    await game.frames(2);
    assert.deepEqual(said(game, "last "), ["last 1", "last 1"], "the next call heard");
  },
  "types the content declared each get their spawns past a throw": async (game, assert) => {
    start(game);
    game.setActor("a1", { type: MA, life: 8, maxLife: 8 });
    game.setActor("b1", { type: MB, life: 8, maxLife: 8 });
    game.setActor("b2", { type: MB, life: 8, maxLife: 8 });
    await game.frames(2);
    game.setSetting("multi", 2);
    await game.frames(2);
    assert.deepEqual(said(game, "multi threw"), ["multi threw: multi: the first"], JSON.stringify(game.logs));
    assert.equal(said(game, "multi ").length - 1, 2, "the other two actors, of the second type too: " + JSON.stringify(game.logs));
  },
  "a call stopped in the frame the game returns to play leaves its flag": async (game, assert) => {
    start(game);
    await game.frames(2);
    game.setFlag(PING, 1);
    game.setState({ mode: "movie" });
    await game.frames(2);
    game.setState({ mode: "play" });
    game.setSetting("stop", 2);   // (off() after the update that would set it back)
    await game.frames(3);
    assert.equal(game.flag(PING), 1, "no write of 0 after off()");
  },
  "a call ended in the frame its reset was queued leaves its flag": async (game, assert) => {
    start(game);
    await game.frames(2);
    game.setSetting("kill", 2);
    await game.frames(1);
    game.setFlag(PING, 1);
    await game.frames(3);
    assert.deepEqual(said(game, "called "), ["called 1"]);
    assert.equal(game.flag(PING), 1, "no write of 0 after off()");
  },
  "a spawn waiting its turn is dropped when its type was detached": async (game, assert) => {
    start(game);
    game.setActor("w", { type: "Enemy_Wolfos", life: 20, maxLife: 20 });
    game.setActor("o", { type: "Enemy_Octorok", life: 8, maxLife: 8 });
    await game.frames(2);
    game.setSetting("two", 2);
    await game.frames(2);
    assert.deepEqual(said(game, "two "), ["two Enemy_Wolfos"], JSON.stringify(game.logs));
  },
};"#,
    );
    let r = run_dir(&s, None);
    for name in [
        "spawned on each actor there",
        "removed with no onSpawn",
        "a call heard in an event, then again in play",
        "a call ended while its flag waits leaves the flag alone",
        "a call that ends itself in an event leaves its flag alone",
        "a call that ends itself in play sets its flag back, as before",
        "a call heard while the frame's writes are full is set back in the next, and the mod runs on",
        "a call takes one subscription, and is set back after an event with none left",
        "types the content declared each get their spawns past a throw",
        "a call stopped in the frame the game returns to play leaves its flag",
        "a call ended in the frame its reset was queued leaves its flag",
        "a spawn waiting its turn is dropped when its type was detached",
    ] {
        assert_eq!(status_of(&r, name).status, Status::Passed, "{name}: {r:#?}");
    }
}

#[test]
fn equipment_cards_distinguish_reselect_switch_and_a_lost_page() {
    let s = a_mod(
        "equipment-cards",
        r#"import { has } from "longshot";
import * as items from "longshot/items";
import log from "longshot/log";
if (has("items.equipmentConfirmed")) {
  items.equipmentConfirmed.on(({ slot, item, was }) => log.info(`card ${slot} ${item} ${was}`));
}
if (has("items.setClearOnReselect")) {
  items.setClearOnReselect("weapon", true);
  items.setClearOnReselect("shield", true);
  items.setClearOnReselect("shield", true);
  try { items.setClearOnReselect("boots", true); } catch (e) { log.info(e.name); }
} else {
  log.info("no card action");
}"#,
        r#"import * as items from "longshot/items";
const sword = "Weapon_Sword_Kokiri", shield = "Weapon_Shield_Deku", next = "Weapon_Shield_Hylian";
const w = "PlayerStatus.EquipWeapon", s = "PlayerStatus.EquipShield";
async function enter(game) {
  game.allowEquipmentCards().enterMap("test-field", { age: "child" })
    .setHeld(sword, 1).setHeld(shield, 1).setHeld(next, 1).setHeld("Weapon_Sword_Master", 1)
    .setEquipment("weapon", sword).setEquipment("shield", shield);
  await game.frames(2);
}
export default {
  "missing": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(1);
    assert.ok(game.logs.some((l) => l.text === "no card action"));
  },
  "confirm": async (game, assert) => {
    await enter(game);
    assert.ok(game.logs.some((l) => l.text === "ArgumentError"));
    assert.equal(game.confirmEquipment(sword), false);
    game.menu.openPause("equipment");
    assert.equal(game.confirmEquipment("Weapon_Sword_Master"), false);
    game.setHeld("Armor_Adult_Normal", 1);
    assert.equal(game.confirmEquipment("Armor_Adult_Normal"), false);
    assert.ok(game.confirmEquipment(sword));
    assert.ok(game.confirmEquipment(shield));
    await game.frames(1);
    assert.deepEqual([game.flag(w), game.flag(s)], ["", ""]);
    assert.ok(game.confirmEquipment(sword));
    assert.ok(game.confirmEquipment(next));
    await game.frames(1);
    assert.deepEqual([game.flag(w), game.flag(s)], [sword, next]);
    assert.deepEqual(game.logs.map((l) => l.text).filter((t) => t.startsWith("card ")), [
      `card weapon ${sword} ${sword}`, `card shield ${shield} ${shield}`,
      `card weapon ${sword} null`, `card shield ${next} null`,
    ]);
  },
  "default adult tunic": async (game, assert) => {
    const normal = "Armor_Adult_Normal", goron = "Armor_Adult_Goron", zora = "Armor_Adult_Zora";
    game.allowEquipmentCards().enterMap("test-field", { age: "adult" })
      .setHeld(normal, 1).setHeld(goron, 1).setHeld(zora, 1).setEquipment("tunic", goron);
    await game.frames(2);
    game.menu.openPause("equipment");
    assert.ok(game.confirmEquipment(normal), "an adult can choose the default tunic");
    await game.frames(1);
    assert.equal(game.flag("PlayerStatus.EquipArmor"), "");
    assert.ok(game.confirmEquipment(zora));
    await game.frames(1);
    assert.equal(game.flag("PlayerStatus.EquipArmor"), zora);
    assert.deepEqual(game.logs.map((l) => l.text).filter((t) => t.startsWith("card ")), [
      `card tunic ${normal} ${goron}`, `card tunic ${zora} null`,
    ]);
  },
  "stale": async (game, assert) => {
    await enter(game);
    game.menu.openPause("equipment");
    assert.ok(game.confirmEquipment(sword));
    game.menu.closePause().openPause("equipment");
    assert.ok(game.confirmEquipment(shield));
    assert.ok(game.confirmEquipment(next));
    await game.frames(1);
    assert.deepEqual([game.flag(w), game.flag(s)], [sword, next]);
    assert.ok(game.confirmEquipment(next));
    game.setEquipment("shield", shield);
    await game.frames(1);
    assert.equal(game.flag(s), shield);
    assert.ok(game.confirmEquipment(sword));
    game.revoke("state.write");
    await game.frames(1);
    assert.equal(game.flag(w), sword);
  },
  "a regrant cannot revive a previous request": async (game, assert) => {
    await enter(game);
    game.menu.openPause("equipment");
    assert.ok(game.confirmEquipment(shield));
    game.revoke("state.write").grant("state.write");
    await game.frames(1);
    assert.equal(game.flag(s), shield);
    assert.ok(game.confirmEquipment(shield));
    await game.frames(1);
    assert.equal(game.flag(s), shield);
    items.setClearOnReselect("shield", true);
    assert.ok(game.confirmEquipment(shield));
    await game.frames(1);
    assert.equal(game.flag(s), "", "the runner can make a new request with the restored grant");
  },
  "stopping restores an unsaved clear after leaving Equipment": async (game, assert) => {
    await enter(game);
    game.saveGame(0);
    game.menu.openPause("equipment");
    assert.ok(game.confirmEquipment(shield));
    await game.frames(1);
    assert.equal(game.flag(s), "");
    game.menu.closePause();
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(s), shield);
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#""entry":"#, r#""multiplayer":"all", "entry":"#)
        .replace(r#"["state.read", "ui.hud"]"#, r#"["state.read", "state.write", "items.read", "ui.hud"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (6, 0, 0), "{r:#?}");
}

#[test]
fn equipment_cards_undo_a_clear_that_followed_an_autosave_request() {
    use api::storage::Note;
    use game_core::locations::Location;
    use host_sys::{call::CallResult, fake};

    // Let the save finish after a real confirmation has run through Services. A guard
    // waiting for all autosaves would skip the clear. Marking it saved or omitting the
    // journal write would leave the shield unequipped after the requester stopped.
    let s = a_mod(
        "equipment-save-order",
        r#"import * as items from "longshot/items";
import log from "longshot/log";
items.equipmentConfirmed.on(() => log.info("accepted"));
items.setClearOnReselect("shield", true);"#,
        r#"import log from "longshot/log";
export default { "during autosave": async (game, assert) => {
    const shield = "Weapon_Shield_Deku", slot = "PlayerStatus.EquipShield";
    game.allowEquipmentCards().enterMap("test-field", { age: "child" })
      .setHeld(shield, 1).setEquipment("shield", shield);
    await game.frames(2);
    game.saveGame(0);
    game.menu.openPause("equipment");
    log.info("save requested");
    await game.frames(1);
    assert.ok(game.confirmEquipment(shield));
    await game.frames(1);
    const confirmations = () => game.logs.filter(l => l.text === "accepted").length;
    assert.equal(confirmations(), 1);
    assert.equal(game.flag(slot), shield, "a save note arrived during eligibility");
    await game.frames(1);
    assert.equal(game.flag(slot), "");
    assert.equal(confirmations(), 1, "retry only the write");
    log.info("save finished");
    await game.frames(2);
    game.menu.closePause();
    await game.turnOff();
    await game.frames(2);
    assert.equal(game.flag(slot), shield);
} };"#,
    );
    let manifest = MANIFEST
        .replace(r#""entry":"#, r#""multiplayer":"all", "entry":"#)
        .replace(r#"["state.read", "ui.hud"]"#, r#"["state.read", "state.write", "items.read", "ui.hud"]"#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let text =
        api::manifest::file::read(s.path(), usize::MAX).expect("read").expect("a mod.toml").json().expect("json");
    let manifest = Arc::new(api::manifest::parse(&text, api::manifest::Reader::Player).expect("a manifest"));
    let _one = ONE_GAME.lock().unwrap_or_else(PoisonError::into_inner);
    let root = std::fs::canonicalize(s.path()).expect("the folder");
    let mut session = session::Session::new(&root, manifest);
    let notes = session.services().storage.borrow().notes();
    let mut sent = Vec::new();
    let report = session
        .run(find_tests(&root), None, 0, &mut |line| {
            if line.ends_with("save requested") {
                sent.push(Note::Request);
                notes.note(Note::Request);
                // Stage the save inside the first eligibility query, after save_frame
                // and before the clear. The next frame must retry the same decision.
                let during = notes.clone();
                let first = std::cell::Cell::new(true);
                fake::add_function(Location::items_shortcutAllowed.addr(), move |_| {
                    if first.replace(false) {
                        during.note(Note::Staged(0));
                    }
                    CallResult { x0: 1, ..Default::default() }
                });
            } else if line.ends_with("save finished") {
                sent.push(Note::Written(0));
                notes.note(Note::Written(0));
            }
        })
        .expect("a run");
    assert_eq!(report["tests"][0]["status"], "passed", "{report}");
    assert_eq!(sent, [Note::Request, Note::Written(0)]);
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

/// `read.actorName` names an actor with no name of its own as the game's reader does: as the actor its ActorInfo row
/// names (`ActorName`: an adult as the child it was).
#[test]
fn an_actor_with_no_name_of_its_own_is_named_as_its_row_says() {
    let s = a_mod(
        "actor-name-row",
        r#"import { update } from "longshot/game";
import { read } from "longshot/content";
import log from "longshot/log";
let n = 0;
update.on(async () => {
  if (++n !== 2) return;
  const names = [];
  for (const actor of ["Npc_Test_Adult", "Npc_Test_Own", "Npc_Own", "Npc_NoRow", "Npc_Test_Staged", "Npc_Test_Big"]) {
    names.push(await read.actorName(actor));
  }
  log.info(`names ${JSON.stringify(names)}`);
});"#,
        r#"export default {
  "named as the game names them": async (game, assert) => {
    game.contentData({
      tables: { ActorInfo: [
        { __RowId: "Npc_Test_Adult", ActorName: "Npc_Test_Child" },
        { __RowId: "Npc_Test_Child", ActorName: "Npc_Test_Child" },
        { __RowId: "Npc_Test_Own", ActorName: "Npc_Test_Child" },
        { __RowId: "Npc_Own" },
        { __RowId: "Npc_Test_Staged", ActorName: "Npc_Test_Child" },
        { __RowId: "Npc_Test_Big", ActorName: "Npc_Test_Child", Notes: "x".repeat(256 * 1024 + 1) },
      ] },
      texts: { USen: { "ActorMsg/Npc.msbt": {
        Npc_Test_Child_Name: "Tester", Npc_Test_Own_Name: "Own", Npc_Own_Name: "Owner", Npc_Test_Other_Name: "Other",
      } } },
      language: "en-US",
    });
    game.enterMap("test-field");
    await game.waitFor(() => game.logs.some((l) => l.text.startsWith("names ")), 60);
    const read = game.logs.find((l) => l.text.startsWith("names ")).text;
    assert.equal(read, 'names ["Tester","Own","Owner",null,"Other","Tester"]',
      "the adult as the child; its own name first; a row that names none: its own; the content stage's row over " +
      `the test's; a row past the JSON limit (read: ${read})`);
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
        r#"import { changeActor } from "longshot/content";
changeActor({ actor: "Npc_Test_Staged", rows: { ActorInfo: { ActorName: "Npc_Test_Other" } } });"#,
    );
    let r = run_dir(&s, None);
    let t = status_of(&r, "named as the game names them");
    assert_eq!(t.status, Status::Passed, "{t:?}");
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

/// `game.navmesh(areas)`: `nav.closest` answered from flat areas (the closest point within the radius, null past it),
/// `has("nav.closest")` true while one is set; none at the start, as a build without the query.
#[test]
fn the_fake_games_navmesh_answers_nav_closest() {
    let s = Scratch::new("navmesh");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/n", "name": "N", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import nav from "longshot/nav";
import { has } from "longshot";
import { state, update } from "longshot/game";
import log from "longshot/log";
let said = false, asked = false;
update.on(() => {
  if (!state().map || asked) return;
  if (!has("nav.closest")) { if (!said) log.info("no navmesh query"); said = true; return; }
  asked = true;
  (async () => {
    for (const p of [{ x: 3, y: 0.5, z: 4 }, { x: 12, y: 0, z: 0 }, { x: 40, y: 0, z: 0 }]) {
      const r = await nav.closest(p, { radius: 8 });
      log.info(r ? `at ${r.position.x} ${r.position.y} ${r.position.z} (${r.distance.toFixed(1)})` : "none");
    }
  })();
});
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "the closest point of the areas": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(3);
    game.navmesh([{ min: { x: 0, z: 0 }, max: { x: 10, z: 10 }, y: 2 }]);
    await game.frames(12);
    assert.deepEqual(game.logs.map((l) => l.text),
      ["no navmesh query", "at 3 2 4 (1.5)", "at 10 2 0 (2.8)", "none"]);
  },
};
"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the closest point of the areas").status, Status::Passed, "{r:#?}");
}

/// `game.navmesh(areas)` answers `nav.path` too: within one area straight, across areas through the middle of where
/// they meet, null when no area joins the ends; `has("nav.path")` while a navmesh is set.
#[test]
fn the_fake_games_navmesh_answers_nav_path() {
    let s = Scratch::new("navmesh-path");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/p", "name": "P", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["state.read"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import nav from "longshot/nav";
import { has } from "longshot";
import { state, update } from "longshot/game";
import log from "longshot/log";
let asked = false;
update.on(() => {
  if (!state().map || asked || !has("nav.path")) return;
  asked = true;
  (async () => {
    for (const to of [{ x: 8, y: 0, z: 8 }, { x: 29, y: 0, z: 5 }, { x: 55, y: 0, z: 5 }]) {
      const r = await nav.path({ x: 2, y: 0, z: 2 }, to);
      log.info(r ? `${r.points.map((p) => `${p.x},${p.z}`).join(" ")} ${r.length.toFixed(1)} ${r.complete}` : "none");
    }
  })();
});
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "paths through the areas": async (game, assert) => {
    game.enterMap("test-field");
    game.navmesh([
      { min: { x: 0, z: 0 }, max: { x: 10, z: 10 }, y: 0 },
      { min: { x: 10, z: 4 }, max: { x: 30, z: 6 }, y: 0 },
      { min: { x: 50, z: 0 }, max: { x: 60, z: 10 }, y: 0 },
    ]);
    await game.frames(12);
    assert.deepEqual(game.logs.map((l) => l.text), ["2,2 8,8 8.5 true", "2,2 10,5 29,5 27.5 true", "none"]);
  },
};
"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "paths through the areas").status, Status::Passed, "{r:#?}");
}

#[test]
fn a_refused_ninth_travel_keeps_the_eighth_waiting() {
    let s = a_mod(
        "travel-capacity",
        r#"import { state, update } from "longshot/game";
import { setAge } from "longshot/player";
import { travel } from "longshot/world";
import log from "longshot/log";
const age = () => setAge("adult");
const warp = () => travel("Hyrule Field");
let asked = false;
update.on(() => {
  const map = state().map;
  if (asked || !map) return;
  asked = true;
  const [first, last] = map === "age-last" ? [warp, age] : [age, warp];
  for (let i = 1; i <= 9; i++) {
    const request = i === 9 ? last() : first();
    request.then((r) => log.info(`trip ${i} ${r.done} ${r.why}`));
  }
});"#,
        r#"async function fill(game, assert, map) {
  game.enterMap(map);
  await game.frames(4);
  const replies = game.logs.map((l) => l.text).filter((t) => t.startsWith("trip ")).sort();
  for (let i = 1; i <= 7; i++) assert.ok(replies[i - 1].startsWith(`trip ${i} false replaced by a later travel`));
  // The fake game never takes a trip. Only the eighth should still be waiting.
  assert.deepEqual(replies.slice(7), ["trip 9 false too many travels waiting"]);
}
export default {
  "age overflow": (game, assert) => fill(game, assert, "age-last"),
  "map overflow": (game, assert) => fill(game, assert, "map-last"),
};"#,
    );
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "multiplayer": "all", "entry": "src/main.js", "permissions": ["state.read", "state.write"] }"#,
        ),
    );
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (2, 0, 0), "{r:#?}");
}

/// The script submits both public calls. Only the Rust test takes the real queue's request,
/// through the same fake-only helper the loader tests use. No testing API action is added.
#[test]
fn guarded_travel_takes_the_requested_age_destination_and_starter_once() {
    use game_core::actors::{self, ActorRef};
    use game_core::travel::{Ask, DESTINATIONS, Outcome, fake_answer};
    let s = a_mod_granted(
        "travel-take",
        r#"["state.read", "state.write", "actors.read"]"#,
        r#"import actors from "longshot/actors";
import log from "longshot/log";
import { setAge } from "longshot/player";
import { travel } from "longshot/world";
export default {
  "each guarded trip is handed to the game once": async (game, assert) => {
    game.enterMap("field");
    game.setActor("door", { file: "Obj_Test_Door" });
    game.setActor("other", { file: "Obj_Other" });
    await game.frames(3);
    const replies = [];
    const record = r => replies.push([r.done, r.map, r.why]);
    setAge("adult", { whileHere: true }).then(record);
    log.info("take guarded age");
    await game.frames(4);
    assert.deepEqual(replies, [[true, "adult arrival", null]]);
    const [door] = actors.list({ file: "Obj_Test_Door" });
    travel("Kakariko Village", { whileHere: true, starter: door.key }).then(record);
    log.info("take guarded map");
    await game.frames(5);
    assert.deepEqual(replies, [[true, "adult arrival", null], [true, "map arrival", null]]);
  },
};"#,
    );
    let text =
        api::manifest::file::read(s.path(), usize::MAX).expect("read").expect("a mod.toml").json().expect("json");
    let manifest = Arc::new(api::manifest::parse(&text, api::manifest::Reader::Player).expect("a manifest"));
    let _one = ONE_GAME.lock().unwrap_or_else(PoisonError::into_inner);
    let root = std::fs::canonicalize(s.path()).expect("the folder");
    let mut session = session::Session::new(&root, manifest);
    let main = game_sites::MainThread::for_tests();
    let mut taken = Vec::new();
    let report = session
        .run(find_tests(&root), None, 0, &mut |line| {
            let (expected, map) = if line.ends_with("take guarded age") {
                (Ask::Age { adult: true }, "adult arrival")
            } else if line.ends_with("take guarded map") {
                let index = DESTINATIONS.iter().position(|d| d.name == "Kakariko Village").expect("destination");
                let door = (0..actors::count(&main))
                    .filter_map(|i| actors::at(&main, i))
                    .find(|a| a.file == "Obj_Test_Door")
                    .expect("listed door");
                let starter = ActorRef { address: door.address, serial: door.serial };
                (Ask::Teleport(index, Some(starter)), "map arrival")
            } else {
                return;
            };
            let (ticket, ask) = fake_answer(Outcome::Sent { map: map.into(), accepted: true }).expect("waiting trip");
            assert_eq!(ask, expected);
            assert!(fake_answer(Outcome::AlreadyThatAge).is_none(), "nothing else waiting");
            taken.push(ticket);
        })
        .expect("a run");
    assert_eq!(report["tests"][0]["status"], "passed", "{report}");
    assert_eq!(taken.len(), 2);
    assert_ne!(taken[0], taken[1]);
}

/// Unlike a mod with an empty entry, this parent is loaded for its data and never starts a script.
/// The same test runner observes its own previous request after each lifecycle change.
#[test]
fn guarded_travel_follows_a_loaded_parent_without_an_entry() {
    let s = Scratch::new("travel-no-entry");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/no-entry", "name": "No entry", "version": "0.1.0", "api": "0.1",
  "multiplayer": "all", "permissions": ["state.read", "state.write"] }"#,
        ),
    );
    s.write(
        "test/t.test.js",
        r#"import { has } from "longshot/permissions";
import { setAge } from "longshot/player";
import { travel } from "longshot/world";
const here = { whileHere: true };
function replies(trip) {
  const results = [];
  trip.then(r => results.push([r.done, r.map]));
  return results;
}
async function start(game, assert) {
  game.enterMap("field");
  await game.frames(2);
  assert.ok(has("state.write"));
}
function restart(change) {
  return async (game, assert) => {
    await start(game, assert);
    const old = replies(setAge("adult", here));
    await game.frames(3);
    assert.deepEqual(old, [], "the runner can wait while its parent is loaded");
    await change(game, assert);
    await game.frames(3);
    assert.ok(has("state.write"));
    assert.deepEqual(old, [[false, null]], "one reply before submitting anything else");
    const next = replies(travel("Hyrule Field", here));
    await game.frames(3);
    assert.deepEqual(next, [], "the new request waits");
    game.toTitle();
    await game.frames(3);
    assert.deepEqual(next, [[false, null]]);
    assert.deepEqual(old, [[false, null]], "the old reply never repeats");
  };
}
export default {
  "off and on": restart(async (game, assert) => {
    await game.turnOff();
    assert.ok(!has("state.write"));
    await game.turnOn();
  }),
  "hot reload without a frame off": restart(async game => {
    await game.hotReload();
  }),
  "fresh start on the same map": restart(game => {
    game.fresh();
    game.enterMap("field");
  }),
  "a default trip still waits through the switch": async (game, assert) => {
    await start(game, assert);
    const original = replies(setAge("adult"));
    await game.turnOff();
    await game.turnOn();
    await game.frames(3);
    assert.deepEqual(original, []);
    const later = replies(travel("Hyrule Field"));
    await game.frames(3);
    assert.deepEqual(original, [[false, null]]);
    assert.deepEqual(later, []);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (4, 0, 0), "{r:#?}");
}

#[test]
fn guarded_travel_only_waits_here() {
    let s = a_mod(
        "travel-here",
        "",
        r#"import { has, NotAvailableError } from "longshot";
import { setAge } from "longshot/player";
import { travel } from "longshot/world";
import { has as permitted } from "longshot/permissions";
const guard = { whileHere: true };
const age = () => setAge("adult", guard);
const warp = () => travel("Hyrule Field", guard);
function replies(request) {
  const out = [];
  request.then(r => out.push([r.done, r.map, r.why]));
  return out;
}
const ended = [[false, null, "the trip was replaced or its original play context ended"]];
async function start(game, assert) {
  game.enterMap("field");
  await game.frames(2);
  assert.ok(has("player.setAge.whileHere") && has("world.travel.whileHere"));
}
function leaving(request, change) {
  return async (game, assert) => {
    await start(game, assert);
    const result = replies(request());
    await game.frames(3);
    assert.deepEqual(result, []);
    change(game);
    await game.frames(3);
    game.enterMap("field");
    await game.frames(3);
    assert.deepEqual(result, ended);
  };
}
export default {
  "new map": leaving(age, g => g.enterMap("house")),
  "new age": leaving(warp, g => g.setState({ age: "adult" })),
  "loading": leaving(age, g => g.setState({ loading: true })),
  "event": leaving(warp, g => g.setState({ mode: "movie" })),
  "player lost": leaving(age, g => g.setPlayer(null)),
  "title": leaving(warp, g => g.toTitle()),
  "missing guards never submit a default trip": async (game, assert) => {
    await start(game, assert);
    const original = replies(setAge("adult"));
    for (const [feature, request] of [["player.setAge.whileHere", age], ["world.travel.whileHere", warp]]) {
      game.removeFeature(feature);
      assert.ok(!has(feature));
      let missing = false;
      try { await request(); } catch (e) { missing = e instanceof NotAvailableError; }
      assert.ok(missing);
    }
    await game.frames(3);
    assert.deepEqual(original, []);
  },
  "same map and slot loaded again": async (game, assert) => {
    await start(game, assert);
    game.saveGame(0);
    game.loadSlot(0);
    await game.frames(4);
    const result = replies(age());
    await game.frames(3);
    assert.deepEqual(result, []);
    game.loadSlot(0);
    await game.frames(3);
    assert.deepEqual(result, ended);
  },
  "restored grant starts fresh": async (game, assert) => {
    await start(game, assert);
    const old = replies(age());
    await game.frames(2);
    assert.deepEqual(old, []);
    game.revoke("state.write").grant("state.write");
    await game.frames(3);
    assert.ok(permitted("state.write"));
    assert.deepEqual(old, ended);
    const next = replies(warp());
    await game.frames(3);
    assert.deepEqual(next, []);
  },
  "no origin leaves a default trip in place": async (game, assert) => {
    game.toTitle();
    await game.frames(2);
    const original = replies(setAge("adult"));
    const missing = replies(warp());
    await game.frames(3);
    assert.deepEqual(missing, [[false, null, "not in play"]]);
    game.enterMap("field");
    await game.frames(3);
    assert.deepEqual(original, []);
    const unguarded = replies(travel("Hyrule Field", { whileHere: false }));
    game.enterMap("house");
    await game.frames(3);
    assert.equal(original.length, 1);
    assert.deepEqual(unguarded, []);
  },
  "full queue leaves a guarded request in place": async (game, assert) => {
    await start(game, assert);
    for (let i = 0; i < 7; i++) setAge("child");
    const last = replies(warp());
    const refused = replies(age());
    await game.frames(3);
    assert.deepEqual(last, []);
    assert.deepEqual(refused, [[false, null, "too many travels waiting"]]);
    game.toTitle();
    await game.frames(3);
    assert.deepEqual(last, ended);
  },
};"#,
    );
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "multiplayer": "all", "entry": "src/main.js", "permissions": ["state.read", "state.write"] }"#,
        ),
    );
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (11, 0, 0), "{r:#?}");
}

#[test]
fn a_travels_starter_is_a_listed_actor() {
    let s = Scratch::new("travel-starter");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "multiplayer": "all", "entry": "src/main.js", "permissions": ["state.read", "state.write"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import { has } from "longshot";
import { state, update } from "longshot/game";
import world from "longshot/world";
import log from "longshot/log";
let done = false;
update.on(() => {
  if (done || !state().map || !has("world.travel.starter")) return;
  done = true;
  try { world.travel("Hyrule Field", { starter: "a door" }); } catch (e) { log.info(e.message); }
  world.travel("Hyrule Field", { starter: "999999.1" }).then((r) => log.info(`${r.done} ${r.why}`));
});
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "a starter's key": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(4);
    assert.deepEqual(game.logs.map((l) => l.text), [
      'longshot/world travel(): options.starter "a door" is no actor\'s key (actors.list\'s `key`)',
      "false its starter actor is not listed now"]);
  },
};
"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "a starter's key").status, Status::Passed, "{r:#?}");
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

#[test]
fn under_game_hud_is_opt_in_and_only_for_hud_mounts() {
    let s = a_mod(
        "under-game-hud",
        r#"
import { Box, h, mount } from "longshot/ui";
import { has } from "longshot";
import log from "longshot/log";
const element = h(Box, {style: {size: {width: 20, height: 10}}});
if (has("ui.hud.underGameHud")) mount(element, {surface: "hud", underGameHud: true});
mount(element, {surface: "hud"});
for (const opts of [{surface: "window", underGameHud: true}, {surface: "hud", underGameHud: 1}]) {
  try { mount(element, opts); } catch (e) { log.info(e.name); }
}
"#,
        r#"export default {
  "only one HUD requests the earlier layer": async (game, assert) => {
    await game.frames(2);
    assert.deepEqual(game.logs.map((l) => l.text), ["TypeError", "TypeError"]);
    assert.deepEqual(game.ui.tree().map((r) => !!r.underGameHud), [true, false]);
  },
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(r.counts(), (1, 0, 0), "{r:#?}");
}

#[test]
fn a_keyless_grant_settles_after_its_event_across_a_save() {
    let s = Scratch::new("keyless-promise");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/g", "name": "G", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "entry": "src/main.js", "permissions": ["items.read", "items.grant", "state.read"], "multiplayer": "all",
  "settings": [{ "id": "go", "type": "text", "label": "Go" }] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"import { grant, granted } from "longshot/items";
import log from "longshot/log";
import { changed } from "longshot/settings";
changed.on(() => { void grant("Item_Bomb").then((r) => log.info("promise " + r)); });
granted.on((e) => { if (e.mod === "local/g") log.info("event"); });"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "a grant reports before it settles": async (game, assert) => {
    game.enterMap("test-field");
    game.saveGame(2);
    await game.frames(3);
    game.setSetting("go", "yes");
    for (let i=0; i<8 && !game.grants.some((g) => g.state==="given"); i++) await game.frames(1);
    assert.deepEqual(game.grants.map((g) => g.state), ["given"], "the item reached the inventory");
    const said = () => game.logs.map((l) => l.text).filter((t) => t.startsWith("promise ") || t === "event");
    assert.deepEqual(said(), [], "the next poll has not happened yet");
    game.saveGame(2);
    await game.frames(4);
    assert.deepEqual(said(), ["event", "promise given"], "a save between give and poll reordered the public mod callbacks");
  }
};"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(r.tests.len(), 1, "{r:#?}");
    assert_eq!(r.tests[0].status, Status::Passed, "{r:#?}");
}

/// The shared claims in the fake game: `claimSharedBy` puts another mod beside the mod under test in `items.rewards`
/// (its rewards let in), `claimHeldBy` one that holds it alone (a randomizer: the mod's first reward a ClaimError), and
/// `claimHeldBy(claim, null)` sends every other holder away, a shared claim's too; `claims` lists `items.prices` (the
/// fake game has no prices' site: its claim alone).
#[test]
fn the_fake_game_plays_a_shared_claim() {
    let s = a_mod(
        "shared-claim",
        r#"import { rewards } from "longshot/rules";
rewards.add({ where: { location: "KokiriForest/00a1b2c3d4e5f607" }, give: { item: "Item_Bomb" } });"#,
        r#"export default {
  "beside a mod that shares them": async (game, assert) => {
    game.claimSharedBy("items.rewards", "other/campaign").claimSharedBy("items.prices", "other/campaign");
    await game.frames(1);
    assert.equal(game.dropFor("KokiriForest/00a1b2c3d4e5f607", "Item_Arrow"), "Item_Bomb", "its reward let in");
    assert.equal(game.claims["items.rewards"], "other/campaign", "the first holder");
    assert.equal(game.claims["items.prices"], "other/campaign");
    game.claimHeldBy("items.rewards", null).claimHeldBy("items.prices", null);
    assert.equal(game.claims["items.rewards"], "local/t", "the others gone: the mod alone");
  },
  "a mod that holds them alone": async (game, assert) => {
    game.claimHeldBy("items.rewards", "other/randomizer");
    await assert.rejects(game.frames(1), /ClaimError/);
  },
};"#,
    );
    let manifest = MANIFEST
        .replace(r#""ui.hud"]"#, r#""ui.hud", "state.write"]"#)
        .replace(r#""entry": "src/main.js","#, r#""entry": "src/main.js", "multiplayer": "all","#);
    s.write("mod.toml", crate::testing::toml_of(&manifest));
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "beside a mod that shares them").status, Status::Passed, "{r:#?}");
    assert_eq!(status_of(&r, "a mod that holds them alone").status, Status::Passed, "{r:#?}");
}

#[test]
fn game_hold_map_is_served_in_the_fake_game_whose_mod_calls_it() {
    // (the game serves holdMap only at a start whose loading mods may call it; the tested mod is such a mod)
    let s = Scratch::new("hold-map");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "multiplayer": "all", "entry": "src/main.js", "permissions": ["state.read", "state.write"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import { has } from "longshot";
import { holdMap, mapLoaded } from "longshot/game";
import log from "longshot/log";
mapLoaded.on(() => {
  log.info(`has ${has("game.holdMap")}`);
  const h = holdMap();
  h.release();
  log.info("let go");
});
"#,
    );
    s.write(
        "test/t.test.js",
        r#"export default {
  "the map held": async (game, assert) => {
    game.enterMap("HyruleField_Child");
    await game.frames(1);
    game.enterMap("KokiriForest_Child");
    await game.frames(130);
    assert.deepEqual(game.logs.map((l) => l.text), ["has true", "let go"]);
  },
};
"#,
    );
    let r = run_dir(&s, None);
    assert_eq!(status_of(&r, "the map held").status, Status::Passed, "{r:#?}");
}

/// A hold in the fake game lasts as in the game: over the frames its mod takes, with a second one taken meanwhile, for
/// 10 seconds at most; and a load that ends with no map (back to the title) ends its holds, none is taken there.
#[test]
fn game_hold_map_lasts_in_the_fake_game_until_it_is_released_or_its_time_is_up() {
    let s = Scratch::new("hold-map-frames");
    s.write(
        "mod.toml",
        crate::testing::toml_of(
            r#"{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "multiplayer": "all", "entry": "src/main.js", "permissions": ["state.read", "state.write"] }"#,
        ),
    );
    s.write(
        "src/main.js",
        r#"
import { flags, frame, holdMap, mapLoaded, mapLoading } from "longshot/game";
import log from "longshot/log";
let n = -1;
let holds = [];
const take = (when) => {
  try {
    holds.push(holdMap());
    log.info(`${when}: held`);
  } catch (e) {
    log.info(`${when}: ${e.name}`);
  }
};
const held = () => flags.get("Longshot_MapHold");
mapLoading.on(() => {
  n = -1;
  holds = [];
  take("loading");
});
mapLoaded.on(({ map }) => {
  if (map === "KokiriForest_Child") n = 0;
});
frame.on(() => {
  if (n < 0) return;
  n += 1;
  if (n === 5) take("5 frames on");
  if (n === 6) holds[0].release();
  if (n === 10) log.info(`one left: ${held()}`);
  if (n === 11) holds[1].release();
  if (n === 15) {
    log.info(`none left: ${held()}`);
    take("after");
  }
});
"#,
    );
    s.write(
        "test/t.test.js",
        r#"import { holdMap } from "longshot/game";
const said = (game) => game.logs.map((l) => l.text);
const load = async (game, map) => {
  game.setState({ loading: true });
  await game.frames(3);
  game.setState({ map, loading: false });
};
export default {
  "held over its frames": async (game, assert) => {
    game.enterMap("HyruleField_Child");
    await game.frames(2);
    await load(game, "KokiriForest_Child");
    await game.frames(30);
    assert.deepEqual(said(game), [
      "loading: held", "5 frames on: held", "one left: 1", "none left: 0", "after: ContextError",
    ]);
  },
  "ten seconds at most": async (game, assert) => {
    game.enterMap("HyruleField_Child");
    await game.frames(2);
    await load(game, "Market_Child");
    await game.frames(590);
    assert.equal(game.flag("Longshot_MapHold"), 1);
    await game.frames(20);
    assert.equal(game.flag("Longshot_MapHold"), 0);
  },
  "none on the title": async (game, assert) => {
    game.enterMap("HyruleField_Child");
    await game.frames(2);
    // (the way to that map from the last test's was a load too)
    const before = said(game).length;
    game.setState({ loading: true });
    await game.frames(3);
    assert.deepEqual(said(game).slice(before), ["loading: held"]);
    game.toTitle();
    await game.frames(2);
    let threw = "nothing";
    try {
      holdMap();
    } catch (e) {
      threw = e.name;
    }
    assert.equal(threw, "ContextError");
  },
};
"#,
    );
    let r = run_dir(&s, None);
    for name in ["held over its frames", "ten seconds at most", "none on the title"] {
        assert_eq!(status_of(&r, name).status, Status::Passed, "{name}: {r:#?}");
    }
}

#[test]
fn game_hold_map_is_not_served_in_the_fake_game_where_the_game_would_not_serve_it() {
    // (the loader's rule: no loading mod asks state.write with a script naming holdMap, so the game would not serve
    // it: a mod reaching it by a name it builds, or one without state.write, finds it absent in its tests too)
    let hold = |name: &str, permissions: &str, call: &str, threw: &str| {
        let s = Scratch::new(name);
        s.write(
            "mod.toml",
            crate::testing::toml_of(&format!(
                r#"{{ "id": "local/t", "name": "T", "version": "0.1.0", "api": "0.1", "runtime": "js",
  "multiplayer": "all", "entry": "src/main.js", "permissions": {permissions} }}"#
            )),
        );
        s.write(
            "src/main.js",
            format!(
                r#"
import {{ has }} from "longshot";
import * as game from "longshot/game";
import log from "longshot/log";
game.mapLoaded.on(() => {{
  log.info(`has ${{has("game." + "{call}")}}`);
  try {{
    game["{call}"]().release();
    log.info("held");
  }} catch (e) {{
    log.info(`threw ${{e.name}}`);
  }}
}});
"#
            ),
        );
        s.write(
            "test/t.test.js",
            format!(
                r#"export default {{
  "the map not held": async (game, assert) => {{
    game.enterMap("HyruleField_Child");
    await game.frames(1);
    game.enterMap("KokiriForest_Child");
    await game.frames(130);
    assert.deepEqual(game.logs.map((l) => l.text), ["has false", "threw {threw}"]);
  }},
}};
"#
            ),
        );
        let r = run_dir(&s, None);
        assert_eq!(status_of(&r, "the map not held").status, Status::Passed, "{name}: {r:#?}");
    };
    // (state.write, but its script never names it: the name built as it runs)
    hold("hold-map-unnamed", r#"["state.read", "state.write"]"#, r#"hold" + "Map"#, "NotAvailableError");
    // (its script names it, without state.write: not served, has() false; its call refused for the permission first,
    // as the game refuses it)
    hold("hold-map-no-write", r#"["state.read"]"#, "holdMap", "PermissionError");
}
