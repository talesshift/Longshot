# Scripting mods: the author's guide

> **Preview, API 0.x: runs in the game, little played yet.** The game loads script mods: each in its own QuickJS-ng
> interpreter, with the budgets below, its `frame` and `update` events at the frame's serial point, and the log.
> `game.state()`, `game.flags` and `player.state()` read the game's own services
> ([Modding API Plan](https://git.magicbean.dev/MagicBeanDev/Longshot/wiki/Modding-API-Plan), milestone M3), but not
> every field is sure yet: `game.state.timeOfDay` (the world's clock), `player.state.velocity` (his controller's) and
> `player.state.maxRupees` (the wallet's flag) are read from the game's code and wait for a game run to confirm them,
> and `map` is the game's own name of the map until Longshot's name list exists; and few real mods have been played
> with yet.
> While the API is 0.x, a new minor version may change or remove anything here.
> Mods that replace the game's files work today: see [Using mods](../user/using-mods.md).

<!-- generated:version -->
This guide describes API **0.1**.
<!-- /generated:version -->
The tables marked *from the schema* below are written by the API's generator, as are the [reference](reference.md)
and the [permission table](permissions.md), so they always say what the API really has.

**Contents:** [What a script mod is](#what-a-script-mod-is) · [Getting started](#getting-started) ·
[How TypeScript runs](#how-typescript-runs) · [Checking types](#checking-types) · [Plain JavaScript](#plain-javascript) ·
[Testing with the fake game](#testing-with-the-fake-game) · [The dev loop](#the-dev-loop) ·
[The API](#the-api) · [Worked examples](#worked-examples) · [Permissions](#permissions) ·
[When your code runs](#when-your-code-runs-phases-and-threads) · [Supporting several game builds](#supporting-several-game-builds) ·
[What a script cannot do](#what-a-script-cannot-do) · [Errors](#errors) · [Running it in the game](#running-it-in-the-game) ·
[Coming later](#coming-later)

## What a script mod is

A mod is a folder with a manifest, `mod.toml`. A **script mod** also carries a script: ES modules that run inside the
game, each mod in its own sandboxed interpreter, and reach the game only through the API's modules
(`import { update } from "longshot/game"`), and only with the permissions the player granted. There is no global to
reach for: what a module does not import, it does not touch. Write the script in TypeScript or in plain JavaScript:
the game runs either as you wrote it, with **no build step**.

The game compiles a TypeScript module to JavaScript itself, as it loads it ([How TypeScript runs](#how-typescript-runs)).
It does not need Node, and neither do the tools: the launcher's builder answers `Longshot.exe mod check`, `test`,
`pack` and the rest ([the tools](tools.md)), on the game's own compiler and script engine. Nothing needs Node or npm;
TypeScript 7's `tsgo`, the type checker, is optional.

## Getting started

Write a mod in **TypeScript**: the editor and `tsgo` know the whole API, so a misspelt call, a missing permission's
function or a `null` map is red before anything runs. Your `src/` is what the game runs: the game strips the types and
compiles the JSX of each module when it loads it, and `Longshot.exe mod test` runs the same sources over the fake game,
on the same engine and compiled by the same compiler. (A mod can also be [plain JavaScript](#plain-javascript).)

`Longshot.exe mod init heart-log` makes the folder below, but the test: `mod.toml`, `src/main.ts`, `tsconfig.json`,
`types/`, a `.gitignore` and a README ([init](tools.md#init)).

### The folder

```
heart-log/
  mod.toml            the manifest; its "entry" is the source, src/main.ts
  tsconfig.json       the settings below
  types/              the API's types, written by mod init and mod types (not shipped, not committed)
  src/
    main.ts           the entry module: what the game loads (and what a package holds)
  test/
    hearts.test.ts    tests, run over the fake game (mod test) and in the game's test mode
```

The repository has this mod complete in [`docs/modding/examples/heart-log`](examples/heart-log): copy it to
start. [The other examples](examples.md) show timers, flags, dependencies and what each fault looks like.

### The manifest

```toml
id = "local/heart-log"
name = "Heart Log"
version = "0.1.0"
license = "GPL-3.0-or-later"
api = "0.1"
runtime = "js"
entry = "src/main.ts"
permissions = ["state.read"]
requires = ["player.state.life", "player.state.maxLife"]

[game]
builds = ["*"]
```

| Field | What to put |
|---|---|
| `id` | `owner/name`. Before you publish, the owner is `local`; a published mod goes out under your own name |
| `api` | The API version you wrote for: `version.api` in the game, the one `types/longshot.d.ts` was written for. The game checks it before it reads a line of your code: while the API is 0.x, a mod written for another minor version stays off, and the log and the Mods tab say so (never an import that fails) |
| `runtime`, `entry` | `"js"` and the module that runs first: its source, `src/main.ts` (or `.tsx`, or a `.js`) |
| `permissions` | What the mod needs, from the [permission table](#permissions). The player is asked for these when enabling it |
| `requires` | [Features](#supporting-several-game-builds) the mod cannot run without: on a game build that lacks one, the mod stays off and says why |

The full manifest (dependencies, settings, saves, multiplayer) is in the
[spec's section 5.2](https://git.magicbean.dev/MagicBeanDev/Longshot/wiki/Modding-API-Spec#52-the-manifest) and
[the manifest guide](manifest.md); the fake game reads only the fields above.

### The script

`src/main.ts`:

```ts
import { update } from "longshot/game";
import player from "longshot/player";
import log from "longshot/log";

let last: number | null = null;

update.on(() => {
  const p = player.state();
  if (!p) {                // no Link: the title screen, loading
    last = null;
    return;
  }
  if (p.life !== last) {
    log.info(`hearts: ${p.life / 4} / ${p.maxLife / 4}`);   // life is in quarter hearts
    last = p.life;
  }
});
```

The module's top level runs once, when the mod starts: that is where you subscribe to events. After that, your code
runs only inside event callbacks, at fixed points of the game's frame ([below](#when-your-code-runs-phases-and-threads)).

Every module of the API has named exports and a default export, its namespace object: `import log from
"longshot/log"; log.info(...)` and `import { info } from "longshot/log"; info(...)` are the same function. Use
whichever reads better.

A mod imports its own files by relative path, by the file's real name: `import { format } from "./format.ts"` in
`src/main.ts` imports `src/format.ts`, and `"./panel.tsx"` a `.tsx` (the template's `tsconfig.json` has
`allowImportingTsExtensions` for it, which tsgo allows with `noEmit`). The older forms still load: `./format.js` is
`format.js` when the mod has it, else `format.ts`, else `format.tsx` (`.mjs`: `.mts`), and `./format` with no extension
is the first of `format.ts`, `.tsx`, `.js` and `.mjs` the mod has. `mod check` warns about an older form that loads a
TypeScript file, naming its `.ts` form. Nothing else resolves: no `node:` modules, no bare npm names, no
`longshot/...` module this API version does not have, and no `import()`: a mod's modules are its static imports. An
npm package that is plain JavaScript is copied into the mod's `vendor/`, its imports rewritten to it, by
`Longshot.exe mod vendor` ([vendor](tools.md#vendor)). `mod check` refuses a package whose scripts come to more than
2 MB together; the game reads a module of up to 8 MB.

A JSON file of the mod's is a module too, imported with its attribute: its default export is the file's value.

```ts
import log from "longshot/log";
import items from "../data/items.json" with { type: "json" };   // in src/main.ts: the mod's data/items.json

for (const item of items.rewards) log.info(item.name);
```

The `with { type: "json" }` is needed (without it the import is refused, as in a browser and in Node), the file is
strict JSON (no comments, no trailing commas) of at most 4 MB, and its path follows the rules of the mod's other
files: inside its folder, never through a link, no `.` name. Two modules that import the same file get the same value.
TypeScript types it from the file (`resolveJsonModule`, in the settings below). A file read at run time, or one that is
not JSON, is [`longshot/files`](data-files.md)'s.

### How TypeScript runs

The game compiles each `.ts`, `.mts` and `.tsx` module the first time it loads it, with [oxc](https://oxc.rs)'s
transformer, built into the game. It compiles one file at a time and checks no types:

- it strips the types (and `import type`, and type-only exports);
- it compiles an `enum`, a `namespace` and a parameter property (`constructor(private x: number)`) to plain JavaScript,
  as TypeScript does for a file compiled alone;
- it compiles a `.tsx`'s JSX for `longshot/ui`'s runtime (`longshot/ui/jsx-runtime`, React's automatic runtime: no
  import of a `React` needed; [Mods' UI](ui.md));
- it lowers what is newer than ES2023, the language the game's QuickJS-ng runs: `using` and `await using` work (oxc's
  helper for them, `usingCtx`, comes with the game), and a module that needs any other of oxc's runtime helpers is
  refused, naming it;
- as TypeScript does, it drops an import none of whose names the module uses (write `import "./x.ts"` for a module you
  import for what it does when it loads);
- it keeps a source map of the module, so a fault names your source's line and column: `at tick (src/main.ts:12:5)`.

The compiled module is kept in the game folder's `modcache/js/` (a system mod's never is: it is compiled from its
trusted files at each start), by its source's hash and the compiler's version: the
next start loads it from there, and a changed file (a [hot reload](dev.md)) is compiled again. A file that does not
parse is the mod's fault, named by its place: `src/main.ts:3:7: Expected a semicolon or an implicit semicolon after a
statement, but found none`. A `.js` file is loaded as you wrote it.

Your `tsconfig.json` changes nothing of this: the game and the fake game compile with the options above whatever it
says. It is your type checker's settings, and the editor's.

### TypeScript settings

`Longshot.exe mod types` (and `mod init`, and `mod check --types`) writes the API's types into the mod's `types/`:
`types/longshot.d.ts`, the whole API as TypeScript module declarations (`declare module "longshot/game"` and the rest)
with every member's permission, version and errors in its documentation; `types/longshot-testing.d.ts`, the test
API; and `types/longshot-env.d.ts`, the mod's own ([below](#checking-types)). Generated from the same schema as the
game's own bindings, they cannot disagree with them; they are the API of the Longshot that wrote them, so run `mod
types` again after an update. `tsconfig.json`, as `mod init` writes it:

```jsonc
{
  "compilerOptions": {
    "target": "ES2023",                 // the language QuickJS-ng runs in the game (spec 7.2)
    "lib": ["ES2023"],                  // the language alone: no DOM, no Node, as in the game (the API's types add `using`)
    "module": "ESNext",
    "moduleDetection": "force",         // every file is a module, as the game loads it
    "moduleResolution": "Bundler",      // imports name a file as it is: ./x.ts, as the game finds it
    "allowImportingTsExtensions": true, // (with noEmit, below)
    "jsx": "react-jsx",                 // a .tsx: longshot/ui's JSX runtime, as the game compiles it
    "jsxImportSource": "longshot/ui",
    "types": [],
    "strict": true,
    "isolatedModules": true,            // each file compiles alone, as the game compiles it
    "verbatimModuleSyntax": true,       // a type-only import says so (import type)
    "resolveJsonModule": true,          // import t from "./t.json" with { type: "json" }, typed from the file
    "noEmit": true                      // tsgo only checks: the game compiles src/
  },
  "include": ["src", "test", "types"]   // types/: the API's, written by Longshot.exe mod types
}
```

No `package.json` and no install: your editor reads `types/` through `include`, and marks a wrong call red as you
type.

A field a game build can lack is typed `Opt<Feature, T>`: `T | null`, unless your manifest `requires` that feature.
`mod types` writes `types/longshot-env.d.ts` from `mod.toml`'s `requires` (and its `settings`, each id with its value's
type: [settings](settings.md)), and with it in your project `player.state()!.life` is a `number` rather than `number |
null`. Run `mod types` again after changing `requires` or `settings` (`check --types` writes it too). `types/` is
yours and never ships; the `.gitignore` `mod init` writes leaves it out:

```ts
// types/longshot-env.d.ts, written by Longshot.exe mod types from mod.toml's "requires"
export {};
declare module "longshot" {
  interface RequiredFeatures {
    "player.state.life": true;
    "player.state.maxLife": true;
  }
}
```

> **No packages to install.** There are no `@longshot` packages on npm, and nothing should fetch the `@longshot` scope
> from the public registry: nobody there owns it. The types come from `Longshot.exe mod types`.

### Checking types

```sh
Longshot.exe mod check --types   # mod.toml, its modules compiled and linked, the lint rules, then tsgo --noEmit
```

Nothing checks your types before the game runs the mod: the game, like the fake game, only strips them. A type
error is a mistake the game finds when the line runs, or never. Checking is optional, and recommended:
`Longshot.exe mod check [folder]` reads `mod.toml`, compiles your modules with the game's compiler and links them
without running them (so an import of a file that is not there, of a name a module does not export, or of an API module
this version does not have fails here), and applies the lint rules (the permissions the code uses against those it
declares, `mod:` imports, data reads, budgets). With `--types` it writes `types/` as `mod types` does, then runs
TypeScript 7's `tsgo --noEmit -p <folder>` with your `tsconfig.json`: the mod's own (`node_modules/.bin`), else one on
the PATH. Without tsgo it says so and exits 77 ([check](tools.md#check)).

There is no build command: the game compiles your sources, so there is nothing to build, and no `dist/` to keep
in step with them.

### Plain JavaScript

A mod can be plain JavaScript: `mod.toml`, a `main.js` beside it (`entry = "main.js"`) or in `src/`, and tests in
`test/*.test.js`. The game loads it as it is, `Longshot.exe mod test` runs it as it is, and `mod pack` packs the
folder. Write the same code without the types. To have the editor check it anyway, use the `tsconfig.json` above with
`"allowJs": true`, `"checkJs": true` and `"include": ["*.js", "test"]`, and give types in JSDoc (`/** @type {number |
null} */`). Every example is TypeScript, even [`misbehaving`](examples/misbehaving), which passes the API
wrong types on purpose: each such call carries a `// @ts-expect-error`, so `tsgo` checks that the types still refuse it,
and the game runs it as written.

## Testing with the fake game

`Longshot.exe mod test` runs your mod's tests against the **fake game**: your mod on the game's own script engine,
compiled by the game's own compiler, through the API's own services, with the game under them faked in Rust. Your
script sees what it would see in the game (its own runtime, only the `longshot` modules to import, built-ins frozen,
no `eval`) while a test scripts the game's state and steps its frames. No game, no dump, any PC.

> **The fake game is not the game's sandbox.** `mod test` runs your mod's code and its tests on your PC, outside the
> game's process sandbox. Run it on your own mods and mods you trust, as you would run any other program
> ([what the tools run](tools.md#what-the-tools-run-on-your-pc)). The sandbox described
> [below](#what-a-script-cannot-do) is the game's.

```sh
Longshot.exe mod test                         # in the mod's folder
Longshot.exe mod test --filter hearts --echo  # the tests whose name has "hearts"; the mod's log lines as they come
```

Nothing is built first: the fake game compiles your `src/` and your tests as the game would, so a test runs the very
JavaScript the game would. Nothing checks types here (`mod check --types` does).

The same test files run in the real game too, in its test mode ([testing](testing.md#in-the-game)). A test reaches
the state it needs through the setup API (`game.loadSave`, `game.teleport`, `game.press`, `game.waitFor`, ...), which
both places have; one that needs the fake game's own helpers marks itself `{ fake: true, run }`. [Testing your
mod](testing.md) has all of it.

A test file is `test/<anything>.test.ts` (or `.test.js` in a JavaScript mod). Its default export maps each test's name
to a function, which gets a fresh fake game for your mod (not started yet) and an `assert` with `node:assert/strict`'s
calls. `satisfies Tests` types both:

```ts
import type { Tests } from "longshot/testing";
export default {
  "logs the hearts once, then when they change": async (game, assert) => {
    game.enterMap("test-field").setPlayer({ life: 12, maxLife: 12 });
    await game.frames(3);
    game.setPlayer({ life: 10 });
    await game.frames(3);
    assert.deepEqual(game.logs.map((l) => l.text), ["hearts: 3 / 3", "hearts: 2.5 / 3"]);
  },

  "cannot subscribe without state.read": async (game, assert) => {
    game.revoke("state.read");
    await assert.rejects(game.start(), /PermissionError/);
  },
} satisfies Tests;
```

A test imports your own modules as `src/` does, by path with an extension: `import { count } from
"../src/format.ts"`. Import only types from `longshot/testing` (`import type`): nothing of it runs. Make up map and
flag names: tests, like everything you publish, carry nothing taken from the game's files.

### The fake game

| Call | What it does |
|---|---|
| `await game.start()` | Loads the mod: runs its entry module. `frames()` does it when you have not |
| `await game.frames(n, { dt })` | Steps `n` game frames (default 1), each firing the frame's events in order, then lets the mod's promises settle. `dt`: seconds a frame (default 1/60) |
| `game.enterMap(map, { age, timeOfDay })` | Puts Link in a map: mode `play`, and Link there (`player.state()` is no longer null) |
| `game.toTitle()` | Back to the title screen: no map, no Link, no playthrough in `storage.save` |
| `game.setState({...})` | Any of [GameState](reference.md#gamestate-record)'s fields but `frame` |
| `game.setPlayer({...})` | Any of [PlayerState](reference.md#playerstate-record)'s fields but `frame`; `position` and `velocity` may be partial. `setPlayer(null)` takes Link away |
| `game.setFlag(name, value, { kind })` | A flag, which exists from then on (`flags.get` refuses names never set). `kind` is the game's kind of flag, which decides whether a mod may write it: `"bool"` (a switch), `"int"` (a counter, the default), `"enum"` (written only once `game.setGameDataList({ enums })` lists its values' names), or `"uint"`, `"float"`, `"text"` ([Writes](writes.md)); an array flag's values as a list, of `kind` `"boolarray"`, `"intarray"`, `"uintarray"` or `"enumarray"` (its values' names, as `setGameDataList({ enumArrays })` lists them) |
| `game.flag(name)` | A flag as the game holds it now, after the mod's writes (an array flag: `undefined`, read it with `flags.getArray`). Link's `PlayerStatus.Life`, `.MaxLife` and `.CurrentRupee` are his `setPlayer` values while he is there (`player.state()` not null) |
| `game.writes` | Every write the mod tried: `{ frame, call, flag, before, value, result }`, `result` `"ok"` or the error's name |
| `game.setVersion({ longshot, gameBuild })` | What `version` says (before `start()`: it is the same for the whole session; `game.fresh()` puts it back, so give it again after one) |
| `game.skipCutscenes(on)` | The player's Debug > Skip cinematics, off until a test turns it on (`skipsCutscenes()` of `longshot/game`, which [`longshot/cinematics`](cinematics.md) follows) |
| `game.checkPlace(id, { map, resets })`, `game.takeItem(item, count, reason)`, `game.setHeld(item, count)`, `game.setMost(item, most)` | Items: a place checked, an item taken, what Link holds, the most he holds; `saveGame` and `loadSlot` (below) keep and give back the mod's grants as the game's saves do ([the items guide](items.md#in-the-fake-game)) |
| `game.grant(...)`, `game.revoke(...)` | Permissions. A test starts with the manifest's |
| `game.removeFeature(...)` | Makes this build lack features, to test your fallback |
| `game.saveGame(slot)`, `loadSlot(slot)`, `reload()`, `copySlot(a, b)`, `deleteSlot(slot)` | The game's save moments, for `storage.save` ([storage](storage.md#testing-it)) |
| `game.storedData(scope, slot)`, `game.seedStorage(...)`, `game.storageSnapshot()` | What a mod stored; data as an earlier version left it; the disk, for a restart (`new FakeGame({ storage })`) |
| `game.logs` | Every line the mod logged: `{ level, text, frame }` (and the game's own line when lines were dropped) |
| `game.faults`, `game.frame`, `game.time` | Callbacks that threw or ran out of time; frames and fake seconds so far |
| `game.fresh({ strict: false })` | The game started again for the mod (a new world, its disk kept), counting faults as the game does instead of failing the test at the first. `mod test` hands each test a strict game ([testing](testing.md#the-fake-game-is-strict-a-fault-fails-frames)) |

By default a callback that throws fails the test, with the mod's own stack. The fake game checks every value against
the schema both ways: an argument of the wrong type throws `ArgumentError` in your script, as in the game, and a
`setPlayer({ life: "full" })` in a test fails at once. A mod.toml whose `api` is not the fake game's version is
refused before the mod's code is read, as the game refuses it.

Time limits: a test's code between two of the game's steps may run 10 s at most, to catch a loop that never ends; a
mod's 50 ms budget would fail a test on a slow PC, so it is the game's to enforce (see [Running it in the
game](#running-it-in-the-game)). Workers ([workers](workers.md)) and a fake server
for the network (`game.net.server`: [the network](net.md)) are there, and so are the mod's settings (`game.setSetting`,
`game.setting`: [settings](settings.md)).

## The dev loop

The loop is: edit, `Longshot.exe mod check --types` (and your editor's red marks), `mod test` against the fake game,
`mod run` to play the game with the mod's folder linked in (it reloads the mod when a file changes), and a git
repository, a mods index or `pack` to share it ([running your own mod index](publishing.md)). The commands are the builder's ([the
tools](tools.md)).

| Command | Does |
|---|---|
| `Longshot.exe mod init [folder] [--id OWNER/NAME]` | A new mod: `mod.toml`, `src/main.ts`, `tsconfig.json`, `types/` ([the tools](tools.md#init)) |
| `Longshot.exe mod check [folder] [--types]` | `mod.toml`, its modules compiled with the game's compiler and linked, the lint rules; `--types`: then `tsgo --noEmit` ([Checking types](#checking-types)) |
| `Longshot.exe mod types [folder]` | The API's types written into `types/`, with `types/longshot-env.d.ts` from the manifest ([the tools](tools.md#types)) |
| `Longshot.exe mod format [folder] [--check]` | The sources formatted ([the tools](tools.md#format)) |
| `Longshot.exe mod test [folder] [--filter TEXT] [--echo]` | Runs the tests over the fake game ([testing](testing.md)) |
| `Longshot.exe mod run [folder] [-- game arguments]` | Plays the game with the mod's folder linked in, in dev mode ([the tools](tools.md#run)) |
| `Longshot.exe mod pack [folder] [--out FILE]` | Packs `<owner>.<name>_<version>.lsmod`: `mod.toml`, `src/` and the assets |

Screen effects' shaders are compiled with glslang by hand ([glslang](tools.md#screen-effects-glslang)). The game's test
mode runs the tests in the real game ([testing](testing.md#in-the-game)). While the game runs, `status`, `log`,
`reload`, `restart`, `eval`, `shot` and the input commands talk to it ([the running game](tools.md#the-running-game)).

`pack` puts in `mod.toml`, `src/` (what the game compiles and runs; not its `*.test.ts` or `.d.ts` files)
and the mod's other files (its data, assets, README, LICENSE, a library's `mod.d.ts`, `vendor/`), and leaves out
`test/`, `tests/`, `types/`, `node_modules/`, dot files, the npm and TypeScript project files, `AGENTS.md` and
`CLAUDE.md` ([packages](packages.md)). It checks the mod first, as `check` does, and reads the package back with the
game's own archive reader, so a name or a size the game would refuse fails here ([pack](tools.md#pack)).

In the game, a folder mod reloads when its files change ([hot reload](dev.md), for everyone), keeping what you ask it
to across the reload (`dev.keep`), and the mod inspector (F8) shows each mod's frame time, heap and faults;
the mod's log lines and faults are in the game's log (`longshot_log.txt`: `Longshot.exe mod where` prints its path). A fault's line,
and a warning or error you log with an error's stack, name your source's line and column (`at tick (src/main.ts:12:5)`):
the game keeps the source map of every module it compiles ([source maps](dev.md#source-maps)).

## The API

The API is a few modules, each imported by name. *From the schema:*

<!-- generated:modules -->
| Module | What it is | Exports | Permission | Reference |
|---|---|---|---|---|
| `longshot` | The API itself: its version, `has()`, the error classes, the types the other modules share, and `stopping`, before the player's switch in the Mods tab stops the mod. | `LongshotError`, `ArgumentError`, `ContextError`, `PermissionError`, `NotAvailableError`, `UnknownNameError`, `ClaimError`, `StaleHandleError`, `ModCallError`, `NetError`, `MemoryError`, `NewerDataError`, `QuotaError`, `WriteRefusedError`, `LimitError`, `NotFoundError`, `HostError`, `SettingsHostError`, `ModsHostError`, `version`, `has`, `stopping` | `none` | [longshot](reference.md#longshot) |
| `longshot/game` | The game as a whole: its state, its flags, and the events of its frame. | `state`, `skipsCutscenes`, `after`, `pause`, `holdMap`, `frame`, `update`, `mapLoading`, `mapLoaded`, `saveWriting`, `flagChanged`, `paused`, `songPlayed`, `songbookPreview`, `flagsChanged`, `textShown`, `flags`, `pauseMenu`, `titleMenu` | `camera.write`, `none`, `state.read`, `state.write`, `ui.pausemenu`, `ui.titlemenu` | [longshot/game](reference.md#longshotgame) |
| `longshot/player` | Link. | `state`, `actor`, `target`, `attention`, `blockLockOn`, `preferTarget`, `clearPreferredTarget`, `setAttentionScoring`, `clearAttentionScoring`, `magic`, `refillMagic`, `setFullMagicHighlight`, `set`, `setPosition`, `kill`, `resetAirPeak`, `speeds`, `setSpeedRate`, `clearSpeedRate`, `roll`, `setRollRate`, `clearRollRate`, `setAge`, `provideStat` | `actors.read`, `state.read`, `state.write` | [longshot/player](reference.md#longshotplayer) |
| `longshot/log` | The mod's log. | `debug`, `info`, `warn`, `error` | `none` | [longshot/log](reference.md#longshotlog) |
| `longshot/ui` | Custom UI (spec 11) includes components and hooks over the game's primitives (Box, Text, Pressable, List, Slider, Window, World, Slot ...), interned styles with state blocks and the player's theme tokens. | [ui.md](ui.md) | (none) | [longshot/ui](reference.md#longshotui) |
| `longshot/ui/jsx-runtime` | The JSX runtime TSX compiles to (`jsxImportSource: "longshot/ui"`, spec 11.2): jsx, jsxs and Fragment. | [ui.md](ui.md) | (none) | [longshot/ui/jsx-runtime](reference.md#longshotuijsx-runtime) |
| `longshot/ui/kit` | The kit, where a mod takes its controls from: Button, Checkbox, Choice, Slider, Keybind, TextInput, Tabs, Row, Column, Card, Section, Badge, Progress, SettingRow, PauseMenu and the rest, TypeScript Longshot ships over `longshot/ui`'s primitives and styles, compiled by the game at its first import. | [ui.md](ui.md) | (none) | [longshot/ui/kit](reference.md#longshotuikit) |
| `longshot/storage` | The mod's own data (spec 9.5, 9.6): `global`, `profile` and `save`, each a `Store`. | `global`, `profile`, `save`, `saves` | `state.read`, `storage` | [longshot/storage](reference.md#longshotstorage) |
| `longshot/items` | Items (spec 9.1): the places Link checks, the items that reach his inventory, and items a mod gives. | `grant`, `pending`, `held`, `remove`, `equipmentEligible`, `setEquipment`, `clearEquipment`, `setClearOnReselect`, `equipmentWorn`, `setEquipmentWorn`, `setAccessoryWorn`, `nativeItemEligible`, `nativeItemSelected`, `selectNativeItem`, `setQuickSelectHidden`, `setUsableCount`, `registerUsable`, `isSelected`, `checked`, `granted`, `equipmentConfirmed`, `equipmentChanged`, `checksReset` | `input.write`, `items.grant`, `items.read`, `state.write` | [longshot/items](reference.md#longshotitems) |
| `longshot/settings` | The mod's declared settings (spec 11.5): their values, which the player sets in the mod's page of the Mods tab (or the launcher), and `changed`. | `get`, `set`, `setHints`, `setLocked`, `changed`, `pressed`, `readChanged` | `none`, `settings.read` | [longshot/settings](reference.md#longshotsettings) |
| `longshot/permissions` | The permissions the player granted the mod, and asking for an optional one at run time (spec 12.4). | `has`, `request`, `changed` | `none` | [longshot/permissions](reference.md#longshotpermissions) |
| `longshot/dev` | Helpers for making a mod: values that survive a hot reload, and `reloading` (spec 7.6). | `keep`, `enabled`, `reloading` | `none` | [longshot/dev](reference.md#longshotdev) |
| `longshot/i18n` | A mod's translations: `t`, its `strings/<lang>.json` texts in the menu's language, with an English fallback. | `t`, `tGame`, `gameLang`, `lang`, `langs` | `none` | [longshot/i18n](reference.md#longshoti18n) |
| `longshot/time` | Real-time timers: `after` and `every`, in seconds of the clock on the wall, menus and loading included. | `after`, `every`, `now`, `gameStarted` | `none` | [longshot/time](reference.md#longshottime) |
| `longshot/input` | The controller (spec 9.9): the mod's actions from its keybind settings, the pad as the game reads it, a filter on what the game reads, timed presses, rumble, and the mouse for a mod's own window. | `action`, `press`, `rumble`, `pad`, `pointer` | `input.read`, `input.write`, `none` | [longshot/input](reference.md#longshotinput) |
| `longshot/camera` | The camera (spec 9.10): its view each frame, and a view a mod sets in its place under the claim `camera`. | `state`, `override`, `setFovScale`, `setAutoTurn`, `setLockOnMode`, `follow` | `camera.write`, `state.read` | [longshot/camera](reference.md#longshotcamera) |
| `longshot/rules` | Data rules (spec 8.2): values a mod sets ahead of time that the game applies on its own threads, never a script call on a hot path: what Link takes, what the other actors take, what a placement (a chest) gives, what a shop asks, and what a pickup heals, a fall does and a rupee gain adds. | `remove`, `damageTaken`, `damageDealt`, `rewards`, `skips`, `actorLife`, `prices`, `heals`, `falls`, `rupees`, `bottles`, `grappleBounces`, `grappleReach` | `state.write` | [longshot/rules](reference.md#longshotrules) |
| `longshot/actors` | The game's live actors (spec 9.3): a frozen list each frame, handles, their events (spawned, removed, died, damaged, lifted, thrown, dropped), writes to them, actors a mod spawns or attaches to another's bone, and answers to their behaviour's questions. | `animSlots`, `list`, `info`, `alive`, `damage`, `setLife`, `setPosition`, `setRotation`, `setVelocity`, `setVisible`, `light`, `spawn`, `remove`, `despawn`, `attach`, `detach`, `attached`, `pose`, `poseBone`, `setPose`, `clearPose`, `freeze`, `direct`, `letGo`, `materials`, `setMaterialVisible`, `animation`, `faceNames`, `sounds`, `playSound`, `play`, `stopAnimation`, `expression`, `setAnimRate`, `clearAnimRate`, `setAnimVar`, `setAnimationRules`, `clearAnimationRules`, `answer`, `removed`, `spawned`, `died`, `damaged`, `guarded`, `lifted`, `thrown`, `dropped`, `animated` | `actors.animate`, `actors.pose`, `actors.read`, `actors.remove`, `actors.sound`, `actors.spawn`, `actors.write`, `none` | [longshot/actors](reference.md#longshotactors) |
| `longshot/world` | The game's world (spec 9): a ray against its own collision, answered after the game's next physics step. | `ray`, `rayAll`, `cast`, `overlap`, `destinations`, `travel`, `states`, `state`, `setState` | `state.read`, `state.write` | [longshot/world](reference.md#longshotworld) |
| `longshot/nav` | The game's navmesh, where its characters walk: the closest point on it to a position, answered after the game's next navmesh update (docs/modding/nav.md). | `closest`, `path` | `state.read` | [longshot/nav](reference.md#longshotnav) |
| `longshot/gfx` | Graphics of the mod's own (spec 10): screen effects, GLSL fragment shaders run over the picture before or after the upscaler (docs/modding/gfx.md), the world layer, `gfx.world`: lines, boxes, circles and billboards drawn inside the 3D scene (docs/modding/world.md), the game's own particle effects replaced or hidden by name, `gfx.particles`, and its own screen effects (vignette, blurs, the defeat's darkness) softened or turned off, `gfx.setPost`. | `effect`, `outputEffect`, `coat`, `setPost`, `renderer`, `screenshot`, `setReShadeSplit`, `model`, `world`, `programs`, `particles` | `gfx.afterdraw`, `gfx.capture`, `gfx.coat`, `gfx.constants`, `gfx.curve`, `gfx.material`, `gfx.particles`, `gfx.pipeline`, `gfx.post`, `gfx.seen`, `gfx.shader`, `gfx.world`, `none` | [longshot/gfx](reference.md#longshotgfx) |
| `longshot/memory` | The unsafe tier (spec 8.3, 12.4): the running game's memory by address. | `read`, `write`, `regions` | `memory.read`, `memory.write` | [longshot/memory](reference.md#longshotmemory) |
| `longshot/romfs` | The game's own files (its RomFS) as the game is served them, the mods' layers included (spec 6.1, 12.5): read by path, with a size cap. | `read`, `size`, `load` | `romfs.read` | [longshot/romfs](reference.md#longshotromfs) |
| `longshot/hooks` | The unsafe tier's hooks (spec 8.3): the mod's own sites, declared in its `sites.toml` and built into the game by Restart to apply, heard here. | `listen`, `sites`, `publish`, `setRules`, `captures`, `call`, `setValue` | `hooks.call`, `hooks.observe`, `hooks.unsafe` | [longshot/hooks](reference.md#longshothooks) |
| `longshot/content` | The content stage (spec 6.2): what a mod adds to the game (items, actors, models, placements, texts, flags, behaviour trees), declared once by its `content` module while the game starts; and, from a mod's entry, facts read from the game's data after the mods' changes (`read`). | `item`, `actor`, `model`, `modelOf`, `prop`, `place`, `change`, `changeActor`, `text`, `flag`, `tree`, `messages`, `sound`, `alias`, `serve`, `animationFile`, `path`, `patrol`, `schedule`, `patch`, `particleLimit`, `read` | `content.add`, `content.patch`, `content.read` | [longshot/content](reference.md#longshotcontent) |
| `longshot/audio` | The mod's own sounds: WAV and Ogg Vorbis files of its folder, played over the game's sound, as they are or placed in the world (at a point, or on an actor) and heard from the camera. | `load`, `setGroupVolume`, `duck`, `play`, `playAt`, `playOn`, `routeToPad` | `audio`, `audio.game`, `audio.pad` | [longshot/audio](reference.md#longshotaudio) |
| `longshot/files` | The mod's own files, read-only and with no permission: its data beside its scripts (JSON, text, bytes), read off the game's thread, and the files it has (`list`, `exists`, `size`). | `text`, `bytes`, `json`, `textSync`, `bytesSync`, `list`, `exists`, `size` | `none` | [longshot/files](reference.md#longshotfiles) |
| `longshot/mods` | Other mods (spec 9.8): their exports (`import ... from "mod:owner/name"`, or `load()` for an optional one), their events, registries several mods add to, and claims. | [mods-together.md](mods-together.md) | `mods.inspect`, `mods.control` | [longshot/mods](reference.md#longshotmods) |
| `longshot/net` | The network (spec 9.4): WebSockets and HTTPS to the origins the manifest's `net` declares and the player granted, made by Longshot's network engine (Longshot's builder when the game is confined); what arrives is heard at a serial phase. | [net.md](net.md) | `net:<origin>`, `net:*`, `net.lan` | [longshot/net](reference.md#longshotnet) |
| `longshot/ipc` | Local IPC (spec 9.4.1): a Unix socket or a Windows named pipe of another program on this PC, one the manifest's `ipc` declares, opened by Longshot's network engine (Longshot's builder when the game is confined); its bytes are heard at a serial phase. | [ipc.md](ipc.md) | `ipc` | [longshot/ipc](reference.md#longshotipc) |
| `longshot/worker` | Workers (spec 7.4): a mod starts an interpreter of its own on a host thread for heavy work, and the two talk by messages. | [workers.md](workers.md) | (none) | [longshot/worker](reference.md#longshotworker) |
| `longshot/behaviour` | Scripted components (the actor kit): a mod's own behaviour, attached to actor types (its new actors' `scripts`, or `attach()` for the game's), run from the actors' events and the frame's snapshot at the rate the component asks, each actor with a state of its own. | [behaviour.md](behaviour.md) | `actors.read` | [longshot/behaviour](reference.md#longshotbehaviour) |
| `longshot/cinematics` | A mod's own cutscenes: scenes in files (shots, or a cinematic made in Blender), each played as what starts it comes (a flag, a map, a death, a hit, an item, a chest, a song), or by `scenes.play`. | [cinematics.md](cinematics.md) | `state.read`, `state.write`, `camera.write`, `input.write`, `actors.read`, `actors.write`, `actors.animate`, `items.read`, `gfx.world`, `audio`, `storage` | [longshot/cinematics](reference.md#longshotcinematics) |
| `longshot/cinematics/content` | What a mod's scenes declare from its content module (`declareEnds`: the game's cutscenes they end early), and the readers of their files. | [cinematics.md](cinematics.md) | `content.add`, `content.patch` | [longshot/cinematics/content](reference.md#longshotcinematicscontent) |
| `longshot/settings-host` | The Insert menu's settings as the renderer declares them, and the player's changes to them: for Longshot's own menu, a system mod (`settings.host`, which a player's mod cannot hold). | `state`, `decls`, `rows`, `texts`, `set`, `press`, `putText`, `putPad`, `putKeybind`, `status`, `open`, `answer`, `binding`, `bindQuestion`, `bind`, `reset`, `changed`, `rowsChanged` | `settings.host` | [longshot/settings-host](reference.md#longshotsettings-host) |
| `longshot/settings-host/store` | The settings host's rows, declarations and status kept for the mod, pushed by the game (`rowsChanged`, `changed`), and hooks over them: useRow, useDecls, useRows, useStatus, useMenu. | [ui.md](ui.md) | (none) | [longshot/settings-host/store](reference.md#longshotsettings-hoststore) |
| `longshot/mods-host` | The Mods tab's data and edits: for Longshot's own Mods tab, a system mod (`mods.host`, which a player's mod cannot hold). | `state`, `tab`, `settings`, `find`, `options`, `startupFailed`, `setMods`, `edit`, `restartToApply`, `profileChanged`, `stateChanged` | `mods.host` | [longshot/mods-host](reference.md#longshotmods-host) |
| `longshot/benchmark` | The built-in benchmark's run: for Longshot's own benchmark, a system mod (`benchmark`, which a player's mod cannot hold). | `run`, `request`, `noon`, `finish`, `stop`, `copy`, `openLogs`, `play`, `playback` | `benchmark` | [longshot/benchmark](reference.md#longshotbenchmark) |
| `longshot/progress-host` | The story's progress and the collectibles of the save being played, and the changes to them: for Longshot's own Progress and Collectibles pages, a system mod (`progress.host`, which a player's mod cannot hold). | `state`, `catalog`, `values`, `uses`, `set`, `group`, `watch`, `changed` | `progress.host` | [longshot/progress-host](reference.md#longshotprogress-host) |
| `longshot/stats` | The renderer's frame statistics, read only (`stats.read`): the frame rate, the frame time, the graph's columns, where the time goes, the renderer's counters; and what this PC renders with (`stats.system`). | `frame`, `graph`, `history`, `system`, `modTime`, `mods` | `mods.inspect`, `none`, `stats.read`, `stats.system` | [longshot/stats](reference.md#longshotstats) |
| `longshot/progress` | The Progress catalogue (what there is to do in the game, each line by a named id) and each line's state in the save being played, evaluated by the game for every mod. | `catalogue`, `details`, `lists`, `text`, `states`, `changed` | `none`, `state.read` | [longshot/progress](reference.md#longshotprogress) |
| `longshot/map` | The game's map screens (the pause map and the minimap): what they show, the mod's own marker layers on them, the game's own icons, where things are on screen, and the map cursor. | `screen`, `pageAt`, `layer`, `add`, `gameIcons`, `override`, `toScreen`, `fromScreen`, `markerAt`, `setFloor`, `changed`, `focused`, `chosen`, `cursor` | `map.draw`, `state.read` | [longshot/map](reference.md#longshotmap) |
| `longshot/navi` | Navi's voice: the lines this game has, and one played at the mod's ask. | `lines`, `say` | `navi`, `none` | [longshot/navi](reference.md#longshotnavi) |
<!-- /generated:modules -->

Every function is listed with its arguments, result, permission and errors in the [reference](reference.md).
Some conventions hold everywhere:

- **Imports, not a global.** A module's exports are the same on every game build of an API version: a function whose
  feature this build lacks is still there, and throws `NotAvailableError` when called (so an import never fails
  because of the game build).
- **Values are copies, frozen.** `game.state()` and `player.state()` return frozen records; within one game frame
  they return the same object (its `frame` field says which frame), and the next frame a new one. Keeping one keeps
  a snapshot, not a live view.
- **Nothing is a made-up 0.** Where there is no value there is `null`: `player.state()` is `null` when there is no
  Link, and a field whose feature this build lacks reads `null`.
- **Units are the game's, written down**: metres, metres a second, seconds, quarter hearts, hours of the in-game day.
  The types name them (`QuarterHearts`, `Seconds`, `Hours`), and positions and velocities are always `{ x, y, z }`.
- **Names, not numbers**: maps and flags by name. The game's files do not name its flags, so Longshot ships a name
  list the community extends.
- **Events are values.** `frame` and `update` are objects; `update.on(listener)` subscribes.
- **Room to grow.** A function that will gain options takes a trailing options record now (an event's `on(listener,
  options)`), so later options are new fields, not new arguments.
- **Nothing blocks.** Every call answers at once; one that has to wait for the player, the game or another mod
  (`permissions.request`, `actors.spawn`, `net.fetch`, a call to another mod) returns a Promise. Storage does not wait: reads come from memory and writes reach the disk in the background ([storage](storage.md)).
- **Data is JSON's.** A [`value`](reference.md#values) (what `storage` keeps) is null, booleans, finite numbers,
  strings, lists and plain objects (`Value` in the types); anything else is refused with `ArgumentError`, never quietly
  changed.

## Worked examples

### Reading the game's state

```js
import { state } from "longshot/game";
import log from "longshot/log";

const s = state();
if (s.mode === "play")
  log.info(`in ${s.map} as ${s.age} Link, at ${s.timeOfDay?.toFixed(1)} h`);
```

`map` and `age` are `null` on the title screen, and `timeOfDay` too (or on a build without
`game.state.timeOfDay`): check before using them.

### A speedrun-style timer

Both events of a frame carry the real seconds since the previous one (`dt`). A timer that needs nothing of the
game's state can use `frame`, which needs no permission; this one counts only the time spent in play, not in menus
or loading, so it reads the state in `update`:

```js
import game from "longshot/game";
import log from "longshot/log";

let seconds = 0;
game.update.on((e) => {
  if (game.state().mode === "play")
    seconds += e.dt;
  if (e.frame % 600 === 0)
    log.info(`in play for ${seconds.toFixed(1)} s`);
});
```

### Reading a flag

```js
import { flags } from "longshot/game";
import log from "longshot/log";

if (flags.has("PlayerStatus.Life"))
  log.info("life flag:", flags.get("PlayerStatus.Life"));
```

`get` throws `UnknownNameError` (its `list` is `"flags"`, its `value` the name) for a name the build's list does not
have; `has` asks first. A switch reads 0 or 1.

**Float flags** keep fractional values. With `state.read`, `flags.getFloat(name)` returns the number in the game's
units, or `null` before the flags are ready or when the value is unreadable or non-finite. Use `flags.kind` to
check the name and kind first. Once the flags are ready, a missing name or another kind throws `UnknownNameError`.
Malformed content flag names such as `:9Seen` throw `UnknownNameError` even during startup.
The existing `flags.get`, `flags.has`, `flags.getMany` and flag change events still cover whole numbers only.

```js
import { flags } from "longshot/game";
import log from "longshot/log";

const trial = "DreamWorld_TimeTrial.Enemy_DungeonBoss_Gohma";
const best = trial + ".BestTimeFrame";
if (flags.kind(best) === "floatingPoint" && flags.get(trial + ".HaveRecordedTime") === 1) {
  const frames = flags.getFloat(best);
  if (frames !== null) log.info("Gohma best time (raw BestTimeFrame)", frames);
}
```

**Array flags** hold a list of switches, numbers or an enum's values, its length fixed for the run:
`flags.getArray(name)` reads it all at once (a switch 0 or 1, an enum value's hash), `flags.enumArray(name)` an enum
array's values by name, and `flags.kind` says `booleanArray`, `integerArray`, `naturalArray` or `enumerationArray`. The
game keeps some records as arrays side by side, slot `i` of each the same record: the ten Hyrule Field Big Poes are
`PoeBigInfoData`, each slot's spot in `FenceId` (1 to 10, -1 for none yet), its bottle in `BottleType` and whether it
was sold in `IsCompleted`. `get`, `getMany` and the flag change events do not read arrays.

```js
import { flags } from "longshot/game";

// (a spot's Big Poe is caught once it is in a bottle or sold)
const caught = new Set();
const spots = flags.getArray("PoeBigInfoData.FenceId");
const sold = flags.getArray("PoeBigInfoData.IsCompleted");
const bottle = flags.enumArray("PoeBigInfoData.BottleType");
spots?.forEach((spot, i) => {
  if (spot > 0 && (sold?.[i] === 1 || (bottle?.[i] ?? "Empty") !== "Empty")) caught.add(spot);
});
```

**Text flags** hold a name, not a number, so `get` does not read them: `flags.text(name)` does. Link's equipment is
kept this way, by the game's own actor names: `PlayerStatus.EquipHeadArmor` is the mask on the D-pad's up,
`PlayerStatus.EquipBoot` the boots on its down, `PlayerStatus.EquipOcarina` the ocarina on its left, and
`PlayerStatus.EquipWeapon`, `PlayerStatus.EquipShield` and `PlayerStatus.EquipArmor`, by their names his sword,
shield and tunic (only the mask's has been seen set in a game run; a new game reads `""` for these three, its Kokiri
tunic included). An empty string means the flag holds no text; for `PlayerStatus.EquipHeadArmor` that is no mask on
D-pad up. A mask is on the
D-pad once the player equips it on the pause menu's Equipment page (a mask given goes to the pouch only), and stays
there while D-pad up takes it off and puts it on again: whether he wears it now is the switch
`PlayerStatus.IsActiveHeadArmor`, which `get` reads.

```js
import { flags } from "longshot/game";

const mask = flags.text("PlayerStatus.EquipHeadArmor");   // "Armor_Child_Mask_Keaton"; "" when none; null before the title screen
const worn = mask && flags.get("PlayerStatus.IsActiveHeadArmor") === 1 ? mask : null;
```

To hear when what he wears changes, rather than read these each frame, listen to `items.equipmentChanged`
(`items.read`): once for each slot that changed, with what he wears there now and what he wore, a mask or boots only
while they are on.

```js
import { equipmentChanged } from "longshot/items";

let hood = false;
equipmentChanged.on(({ slot, item }) => {
  if (slot === "accessory") hood = item === "Armor_Child_Mask_Bunny";
});
```

### The game's checks: BoolExp flags and enum values

The game's own checks (a door that opens after a quest step, a line said once a sage is freed) mostly ask two kinds
of flag that `get` does not answer well:

- **BoolExp flags** (names ending `_Exp`) are never stored: each is a rule over other flags, worked out when asked.
  `flags.evaluate(name)` works it out now, as the game would: `true`, `false`, or `null` when it cannot be answered
  (the flags not made yet, before the title screen, or a kind Longshot does not read).
- **The rules come from the player's own game** (its `GameDataList`), read once on a thread of its own as the game
  starts. In the first frames, until it is read, `evaluate` and `enumValue` answer `null` and `enumValues` an empty
  list.
- **Enum flags** hold one of a list of names, such as a challenge's step (`Step_SageOfForest`: `NotReady`, `Ready`,
  `Step01`, ..., `Complete`). `get` gives the value's hash; `flags.enumValue(name)` gives its name, and
  `flags.enumValues(name)` all the names in the game's order, so "after a step" (the game's checks: strictly after) is an index compare.

```js
import { flags } from "longshot/game";
import log from "longshot/log";

log.info("forest sage freed:", flags.evaluate("SageOfForest_IsCompleted_Exp"));
const steps = flags.enumValues("Step_DoorOfTime");
const now = flags.enumValue("Step_DoorOfTime");
if (now !== null && steps.indexOf(now) >= steps.indexOf("Step03")) log.info("the door's quest is at Step03 or later");
```

Both read the rules and the names from the player's own game (its `GameDataList`); a name it does not have throws
`UnknownNameError`. The flows' queries that ask them are `GameDataActor`'s `EventQueryIsGameDataBoolExp`
(`GameDataName`) and `ChallengeSystemActor`'s `EventExecuteProgressChallengeStep` (`ChallengeName`, `StepName`):
`longshot/game`'s `flowStep`, where the build has it, shows them as the game asks.

### Changing the game

With the permission `state.write` as well, a mod can set a flag and Link's life and rupees, in play only and within
each flag's range ([Writes](writes.md) has the rules, the flags no mod writes, and what a write means for a save):

```js
import { update } from "longshot/game";
import player from "longshot/player";

update.on(() => {
  const p = player.state();
  if (!p || p.life === null || p.maxLife === null) return;
  if (p.life < p.maxLife) player.set({ life: p.maxLife });   // 0 to maxLife: outside it, ArgumentError (never clamped)
});
```

`player.set` and `flags.set` return `false` and write nothing outside play (a "not now", not an error). A write that is
taken is made after every mod's `update` listeners: reads within a frame see that frame's state, and the write takes
effect by the next frame.

### Stopping a subscription

```js
import { update } from "longshot/game";
import player from "longshot/player";
import log from "longshot/log";

const sub = update.on(() => {
  if ((player.state()?.rupees ?? 0) >= 100) {
    log.info("rich!");
    sub.off();            // no more calls
  }
});
```

A subscription is disposable too, so one that should last only while a block runs can be `using`:

```js
{
  using watch = update.on(check);
  // ...
}                         // off() here, however the block is left
```

When the mod is stopped (disabled, updated, reloaded), every subscription it made ends by itself. The player turns a
script mod off and on in the Mods tab while playing: `stopping` from `longshot` is its last callback, and
storage and settings are kept ([When the player turns your mod off](#when-the-player-turns-your-mod-off)).

### Logging

`log.debug`, `info`, `warn` and `error` take any number of values and join them with spaces, as `console.log` does.
Lines go to the game's log under your mod's id and to the Mods tab, `debug` lines too. Logging never
throws: past 100 lines a second the mod's lines are dropped and counted, and when the second is over the log says how
many were dropped. So do not log every frame. In a test, `game.logs` has them all.

## Permissions

Your manifest lists the permissions the mod needs (`permissions`) and those it may ask for while it runs
(`optionalPermissions`). A call without its permission throws `PermissionError`, whose `permission` names it.
*From the schema:*

<!-- generated:permissions -->
| Permission | The player is told | Risk |
|---|---|---|
| `state.read` | Can see what happens in your game | low |
| `settings.read` | Can see the settings of other mods it names | low |
| `storage` | Can keep its own data on this PC | low |
| `state.write` | Can change your game and what gets saved | medium |
| `actors.read` | Can see the characters and enemies around you | low |
| `actors.write` | Can change the characters, enemies and things around you: their health, where they are, which way they face, how they move, whether they are seen, what they hold on to and what their behaviour is told | high |
| `actors.pose` | Can change how characters stand: turn, move and scale the bones of their bodies | low |
| `actors.animate` | Can change how characters move: play their animations and faces, change how fast they play and cancel the game's own | medium |
| `actors.spawn` | Can make characters, enemies and things appear in your game, and take away the ones it made | high |
| `actors.remove` | Can take away characters, enemies and things that are in your game | high |
| `items.read` | Can see the items you find and the places you take them from | low |
| `input.read` | Can see the buttons you press on your controller | low |
| `input.write` | Can press buttons for you, and change what your controller does | medium |
| `camera.write` | Can move the camera, pause the game and hide its HUD | medium |
| `content.add` | Can add new items, characters and places to your game | medium |
| `content.read` | Can read the names and data of the game's actors and texts | low |
| `items.grant` | Can give you items, and keeps a list of what it gave | medium |
| `audio` | Can play its own sounds | low |
| `audio.game` | Can change how loud the game's own music, sounds and voices are | low |
| `audio.pad` | Can choose which of the game's sounds play from your controller's speaker | low |
| `ui.hud` | Can draw on your screen over the game | low |
| `ui.pausemenu` | Can add pages and buttons to the game's pause menu | low |
| `ui.titlemenu` | Can replace the title screen's Continue, choose which of your saves it loads and add an entry of its own to the title screen's list | medium |
| `ui.window` | Can open its own windows | low |
| `ui.settings` | Can show its own page in the Mods tab | low |
| `gfx.world` | Can draw its own shapes and labels in the game's world | low |
| `gfx.shader` | Can run its own graphics effects on your GPU | medium |
| `gfx.coat` | Can cover the game's world with a coat of one colour (snow) | low |
| `gfx.capture` | Can save screenshots of the game to your screenshots folder | medium |
| `gfx.seen` | Can tell which of the game's graphics programs were drawn lately | low |
| `gfx.material` | Can replace the surface shading of matching objects with a shader supplied by the mod | medium |
| `gfx.afterdraw` | Can run its own graphics effects on the game's images while it draws | medium |
| `gfx.pipeline` | Can change how the game's graphics are drawn (depth bias) | low |
| `gfx.curve` | Can change the colours of the game's picture (its tone map) | low |
| `gfx.constants` | Can change numbers the game's graphics programs read (draw distances) | medium |
| `gfx.particles` | Can hide or change the game's own particle effects (sparks, dust, smoke) | low |
| `gfx.post` | Can soften or turn off the game's own screen effects (vignette, blur, the dark that closes in on defeat) | low |
| `net:<origin>` | Can talk to <origin> | medium |
| `net:*` | Can talk to any server on the internet | high |
| `net.lan` | Can talk to devices on your home network | high |
| `mods.inspect` | Can see how your other mods run: their time, memory, faults and log | medium, [system mods only](system-mods.md#system-only-permissions) |
| `mods.control` | Can restart your other mods and switch them on and off | high, [system mods only](system-mods.md#system-only-permissions) |
| `romfs.read` | Can read the game's own files on this PC (never with the network) | high |
| `memory.read` | Can read all of the running game's memory. Full access to the running game: only for mods you trust | unsafe |
| `memory.write` | Can change the running game's memory directly, which can run any code on your PC, as you, with full access to your files: only for mods whose source you trust | unsafe |
| `hooks.unsafe` | Hooks the game's own code where Longshot never named a place. Full access to the running game: only for mods you trust | unsafe |
| `ipc` | Can talk to other programs on this PC through the local sockets or pipes it names | unsafe, [system mods only](system-mods.md#system-only-permissions) |
| `discord.status` | Can change your Discord status, which your Discord friends see | medium |
| `gfx.textures` | Can change how the game looks with its own pictures | low |
| `content.patch` | Can change the game's data in checked ways | low |
| `save.flags` | Can change what your game saves and how | high |
| `exefs` | Changes the game's own code. Full access to the running game: only for mods you trust | unsafe |
| `settings.host` | Can change every setting of the Insert menu | high, [system mods only](system-mods.md#system-only-permissions) |
| `mods.host` | Can switch your mods on and off, change their settings and permissions, and restart the game | high, [system mods only](system-mods.md#system-only-permissions) |
| `hooks.observe` | Can see what happens at places in the game's code Longshot names | low |
| `hooks.change` | Can change values at places in the game's code Longshot names | medium |
| `stats.read` | Can see how fast the game runs: its frame rate and frame times | low |
| `stats.system` | Can see what this PC is: the names of its processor, graphics card and driver, which can identify it (never with the network) | medium |
| `benchmark` | Can restart the game into Longshot's benchmark and end the benchmark's run | high, [system mods only](system-mods.md#system-only-permissions) |
| `hooks.call` | Can run the game's own functions with values it chooses, which can run any code on your PC, as you, with full access to your files: only for mods whose source you trust | unsafe |
| `map.draw` | Can draw its own markers on the map and the minimap, show or hide the game's own map icons, and move the map's cursor and floor | low |
| `navi` | Can make Navi say one of her lines | low |
| `actors.sound` | Can make the game's characters and objects play their own sounds | low |
| `progress.host` | Can change your save's story progress, chests and collectibles | high, [system mods only](system-mods.md#system-only-permissions) |
<!-- /generated:permissions -->

The [permission table](permissions.md) lists which members need each one. Logging, `has`, `version`, the `frame`
event, [settings](settings.md), `longshot/permissions`, `longshot/dev`, `longshot/time` and `longshot`'s `stopping` need
none.

### The permission prompt

The game asks the player, in its own window over everything (a mod cannot draw over it, and only the player's keys,
mouse and controller answer it), with the mod's name and version and what each permission lets it do, in the words
above, marked by their risk. **Not now** is chosen first; **Allow** grants them. It takes nothing for its first 0.75 s,
then nothing until every key, button and mouse button is up, and a move and a confirm in one press take the move alone:
what the player was doing in the game as it appeared cannot answer it. It asks:

- when the player turns the mod on in the Mods tab: Not now leaves it off;
- when a mod that is on (from the launcher, or an older list) has not been granted its `permissions`: it waits, whole,
  until the player answers (below);
- when a new version asks for more than the player granted the old one: it waits for those, the same way;
- when the mod asks for an optional permission while it runs (below).

**A mod that waits is not in the game at all.** Until the player allows what its `permissions` require, nothing of it
loads: not its script, and not its files, patches, textures, themes, languages, content module or own save folder
either. A mod that depends on it waits too, and its line in the Mods tab names the mod it waits for. After **Allow**:

- a mod that can join a running game (a script with no files the game reads at its start, no saves of its own and no
  game language) starts at once, and then the mods that need it;
- any other loads at the next start: the prompt says so before the answer, and the game offers the restart as the menu
  closes.

After **Deny** it stays out for this run, and the next start asks again; so does its switch, turned off and on. A mod
with [saves of its own](manifest.md) says in the prompt that this run uses the player's own saves. Three things differ:

- A development mod ([`mod run`](tools.md#run)) keeps its files in the game while its script waits.
- Code patches built into the game that have no switch of their own stay in it while the question is open.
- A game in the [sandbox](../dev/reference/sandbox.md) cannot keep a yes to an unsafe permission past the run. A mod
  that would only load at the next start is therefore not asked about in the game: its line says to allow it in the
  launcher.

**A mod of low-risk permissions is never asked.** When every permission in its `permissions` is of the low risk and
nothing in its manifest is a way off the PC (`net`, a `net:` permission, `net.lan`, `ipc`, `discord.status`, required or
optional), the game grants them as it is turned on or starts, with no prompt, and lists them on its **Permissions**
page. They are kept in the `profile.json` entry's `"unasked"`, never in `"granted"`, which keeps the player's yes alone
(an older Longshot reads `"granted"` only, so it asks). A mod that reads the game, draws over it, keeps its own data
and has keys of its own ([actions](input.md#actions-keys-and-buttons-the-player-binds) need no permission) starts at
once. Its request of a low optional one is granted at the next frame without asking; a medium or riskier one is asked
as for any mod. One the player took back on its page is kept in the entry's `"takenBack"` and never given without
asking again: its request of it is asked, and so is a new version that requires it (at the switch, at the start). A
mod holds what it was given without asking only while it is such a mod and each permission is still of the low risk:
one medium permission in `permissions`, or a way off the PC in either list, and the mod is asked for everything it
lacks, what it was given without asking included, so the player sees what it reads before it can send anything; a
permission rated above low since is asked for too.

While it runs holding a grant given without asking, from its start to its stop (taking the grant back does not end
it: the script keeps what it read), its data [stays on the PC](mods-together.md#game-data-stays-on-the-pc): nothing it
gives other mods reaches one with a way off the PC, and a mod it gives anything to stays on the PC in turn. Such a mod
gains no way off the PC while it runs: its `request()` of one settles `false` without asking, and one granted on its
page applies from its next start.

The player's grants are kept in the profile's `profile.json` (`"granted"`, per mod; `"unasked"` and `"takenBack"`
above beside it), but the unsafe tier's (`native`, `memory.read`,
`memory.write`, `hooks.unsafe`, `exefs`), which are kept in the profile's `trust.json` beside it, where the game cannot write while a script
mod runs ([the trust file](../dev/reference/sandbox.md#the-trust-file)). While a script mod runs, a yes to one of those
lasts the run (it is asked again at the next start) and taking one back is kept; a start with no script mod on keeps
the yes. The Mods tab lists them on the mod's page: its **Permissions** line opens a page of them, each with its risk.
An optional one can be switched there (granting asks for Enter a second time), which the mod hears; a
required one goes with the mod's switch. A UI surface's permission taken back hides that surface's mounts from the next
frame. A mod turned on again after Not now is asked again, and starts as soon as it is allowed.

### Asking while it runs

```tsx
import permissions from "longshot/permissions";
import { mount, Hud, Text } from "longshot/ui";

async function showBadge() {
  if (!permissions.has("ui.hud") && !(await permissions.request("ui.hud"))) return;   // the player said no
  mount(<Hud region="top-right"><Text>Hello</Text></Hud>);
}
showBadge();
```

- `has(permission)` says whether it is granted now.
- `request(permission)` asks the player for one of the manifest's (`optionalPermissions`, or a `permissions` one
  taken back): a `Promise<boolean>` that settles at a later frame with their answer (a mod of low-risk permissions is
  granted a low one without a prompt, [above](#the-permission-prompt)); at the next frame, without asking,
  `true` when it is granted already and `false` when the player said no to it earlier in this session (the game asks
  once) or this Longshot does not have it. A name the manifest does not list is `ArgumentError`. A mod may have 4
  requests waiting at once, and all mods together 32 (`LimitError`).
- `changed` fires (order 14) with `{ permission, granted }` when the player grants or takes back one while the mod runs,
  in the prompt or the Mods tab. A permission taken back stops what needed it from the next call: its events are no
  longer delivered and its calls throw `PermissionError`.

### Async functions and Promises

`request` is an **async** function: it returns a Promise the game settles later (so are `actors.spawn`, the network's
`fetch` and calls to another mod). The game settles them at a
serial point, in the acquire phase before `frame`, and runs what waits on each (`then`, the rest of an `async` function
after its `await`) at once, under that frame's budget for the mod, as any listener; at most 64 settlements (or 2 ms of
them) a frame, all mods together, the rest at the next frame in their order. So the code after an `await` runs on
the main thread, at a serial point, as the rest of your code does: nothing changes under it but what the game does
between frames. A Promise of a mod that stops is never settled. Each such Promise carries its `call` number (`p.call`),
the game's number of that call, which a log line or a later answer can name. What `state.write` allows, and refuses, is in [Writes](writes.md).

## When your code runs: phases and threads

The game updates its world on several threads at once. Your script never runs on those: it runs only at **serial
points** of the frame, on the game's main thread, one callback at a time and in the same order every frame. So you
never need locks, and mods cannot race each other or the game.

A frame's serial points are its **phases**. API 0.1 has one, *from the schema:*

<!-- generated:phases -->
| Phase | Thread | Where |
|---|---|---|
| `acquire` | main | The main thread's window acquire, reached once per game frame in play, menus, pause, loading and movies (Modding API Plan, S1). Frames the renderer generates do not reach it. The game's background threads (actor creation and deletion, loading, placement) keep running through it, so each service says what is consistent here. |
<!-- /generated:phases -->

and these events, in the order they fire within a frame, *from the schema:*

<!-- generated:events -->
| Event | Module | Fires | Thread | Order | Permission | Carries |
|---|---|---|---|---|---|---|
| `frame.on(listener)` | `longshot/game` | at the `acquire` phase | main | 0 | `none` | [Frame](reference.md#frame-record) |
| `save.loaded.on(listener)` | `longshot/storage` | at the `acquire` phase | main | 1 | `storage` | [SaveLoaded](reference.md#saveloaded-record) |
| `update.on(listener)` | `longshot/game` | at the `acquire` phase | main | 2 | `state.read` | [Frame](reference.md#frame-record) |
| `checked.on(listener)` | `longshot/items` | at the `acquire` phase | main | 3 | `items.read` | [ItemCheckedEvent](reference.md#itemcheckedevent-record) |
| `granted.on(listener)` | `longshot/items` | at the `acquire` phase | main | 4 | `items.read` | [ItemGrantedEvent](reference.md#itemgrantedevent-record) |
| `removed.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 5 | `actors.read` | [ActorEvent](reference.md#actorevent-record) |
| `spawned.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 6 | `actors.read` | [ActorEvent](reference.md#actorevent-record) |
| `died.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 7 | `actors.read` | [ActorEvent](reference.md#actorevent-record) |
| `lifted.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 8 | `actors.read` | [ActorLiftEvent](reference.md#actorliftevent-record) |
| `thrown.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 9 | `actors.read` | [ActorLiftEvent](reference.md#actorliftevent-record) |
| `dropped.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 10 | `actors.read` | [ActorLiftEvent](reference.md#actorliftevent-record) |
| `damaged.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 11 | `actors.read` | [ActorDamage](reference.md#actordamage-record) |
| `changed.on(listener)` | `longshot/settings` | at the `acquire` phase | main | 12 | `none` | [SettingChanged](reference.md#settingchanged-record) |
| `readChanged.on(listener)` | `longshot/settings` | at the `acquire` phase | main | 13 | `settings.read` | [SettingReadChanged](reference.md#settingreadchanged-record) |
| `changed.on(listener)` | `longshot/permissions` | at the `acquire` phase | main | 14 | `none` | [PermissionChanged](reference.md#permissionchanged-record) |
| `reloading.on(listener)` | `longshot/dev` | at the `acquire` phase | main | 18 | `none` | [Reloading](reference.md#reloading-record) |
| `stopping.on(listener)` | `longshot` | at the `acquire` phase | main | 19 | `none` | [Stopping](reference.md#stopping-record) |
| `mapLoading.on(listener)` | `longshot/game` | at the `acquire` phase | main | 20 | `state.read` | [MapLoading](reference.md#maploading-record) |
| `mapLoaded.on(listener)` | `longshot/game` | at the `acquire` phase | main | 21 | `state.read` | [MapLoaded](reference.md#maploaded-record) |
| `saveWriting.on(listener)` | `longshot/game` | at the `acquire` phase | main | 22 | `state.read` | [SaveWriting](reference.md#savewriting-record) |
| `flagChanged.on(listener)` | `longshot/game` | at the `acquire` phase | main | 23 | `state.read` | [FlagChange](reference.md#flagchange-record) |
| `paused.on(listener)` | `longshot/game` | at the `acquire` phase | main | 24 | `state.read` | [GamePaused](reference.md#gamepaused-record) |
| `changed.on(listener)` | `longshot/settings-host` | at the `acquire` phase | main | 25 | `settings.host` | [SettingsHostChanged](reference.md#settingshostchanged-record) |
| `rowsChanged.on(listener)` | `longshot/settings-host` | at the `acquire` phase | main | 26 | `settings.host` | [SettingsHostRowsChanged](reference.md#settingshostrowschanged-record) |
| `profileChanged.on(listener)` | `longshot/mods-host` | at the `acquire` phase | main | 27 | `mods.host` | [ModsHostProfileChanged](reference.md#modshostprofilechanged-record) |
| `stateChanged.on(listener)` | `longshot/mods-host` | at the `acquire` phase | main | 28 | `mods.host` | [ModsHostStateChanged](reference.md#modshoststatechanged-record) |
| `songPlayed.on(listener)` | `longshot/game` | at the `acquire` phase | main | 29 | `state.read` | [SongPlayed](reference.md#songplayed-record) |
| `animated.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 30 | `actors.read` | [ActorAnimation](reference.md#actoranimation-record) |
| `guarded.on(listener)` | `longshot/actors` | at the `acquire` phase | main | 32 | `actors.read` | [ActorGuard](reference.md#actorguard-record) |
| `flagsChanged.on(listener)` | `longshot/game` | at the `acquire` phase | main | 33 | `state.read` | [FlagsChange](reference.md#flagschange-record) |
| `checksReset.on(listener)` | `longshot/items` | at the `acquire` phase | main | 34 | `items.read` | [ItemChecksReset](reference.md#itemchecksreset-record) |
| `changed.on(listener)` | `longshot/progress` | at the `acquire` phase | main | 35 | `state.read` | [ProgressChange](reference.md#progresschange-record) |
| `changed.on(listener)` | `longshot/map` | at the `acquire` phase | main | 37 | `state.read` | [MapChange](reference.md#mapchange-record) |
| `focused.on(listener)` | `longshot/map` | at the `acquire` phase | main | 38 | `state.read` | [MapTarget](reference.md#maptarget-record) |
| `chosen.on(listener)` | `longshot/map` | at the `acquire` phase | main | 39 | `state.read` | [MapTarget](reference.md#maptarget-record) |
| `equipmentChanged.on(listener)` | `longshot/items` | at the `acquire` phase | main | 43 | `items.read` | [EquipmentChangedEvent](reference.md#equipmentchangedevent-record) |
| `changed.on(listener)` | `longshot/progress-host` | at the `acquire` phase | main | 44 | `progress.host` | [ProgressHostChanged](reference.md#progresshostchanged-record) |
| `titleMenu.entryFocusChanged.on(listener)` | `longshot/game` | at the `acquire` phase | main | 45 | `ui.titlemenu` | [TitleEntryFocus](reference.md#titleentryfocus-record) |
| `titleMenu.entryPressed.on(listener)` | `longshot/game` | at the `acquire` phase | main | 46 | `ui.titlemenu` | [TitleEntryPress](reference.md#titleentrypress-record) |
| `save.flagChanged.on(listener)` | `longshot/storage` | at the `acquire` phase | main | 48 | `storage` | [SaveFlagChange](reference.md#saveflagchange-record) |
| `pressed.on(listener)` | `longshot/settings` | at the `acquire` phase | main | 49 | `none` | [SettingPressed](reference.md#settingpressed-record) |
| `songbookPreview.on(listener)` | `longshot/game` | at the `acquire` phase | main | 50 | `state.read` | [SongbookPreview](reference.md#songbookpreview-record) |
| `equipmentConfirmed.on(listener)` | `longshot/items` | at the `acquire` phase | main | 51 | `items.read` | [EquipmentConfirmation](reference.md#equipmentconfirmation-record) |
<!-- /generated:events -->

What that means for you:

- **`frame` and `update` fire once per game frame**, in play, in menus, while paused, while loading and during movies.
  Check `state().mode` when you only care about play. `items`' events fire after them, once for each check or item
  since the last frame (the game makes those on its own threads), and not at all in a frame without one.
- **`frame` comes first, then `update`.** Use `frame` for things that only count time (timers, your own animation)
  and `update` to read the game's state. Both carry the same `{ frame, dt }`.
- **Frames the renderer generates do not count.** With frame generation or a high frame rate on, you still get one
  call per *game* frame.
- **The game's background threads** (creating and removing actors, loading, placing objects) keep running at these
  points. Each part of the API says what is consistent there; for API 0.1 everything you can read is.
- Within a phase, each event goes to every mod that subscribed, mods in load order and each mod's listeners in the
  order it subscribed, then to the next event.

## Supporting several game builds

A part of the API that depends on a hook into the game's code can be missing on a game build until that hook is
mapped for it. Such parts are **features**: a namespace, a function, an event, or a field of a record, named by its
path (`game.flags.get`, `game.update`, `player.state.life`). `has(name)` says whether one exists here, and a
manifest's `requires` keeps the mod off a build that lacks one. The types list exactly these names (`Feature`), so
TypeScript catches a typo; at run time `has()` takes any text and says `false` for a name this API version does not
have, so a mod written for a newer API runs on an older game and asks rather than throws. *From the schema:*

<!-- generated:features -->
`actors`,
`actors.alive`,
`actors.animated`,
`actors.animation`,
`actors.answer`,
`actors.attach`,
`actors.attached`,
`actors.clearAnimRate`,
`actors.clearAnimationRules`,
`actors.clearPose`,
`actors.damage`,
`actors.damaged`,
`actors.despawn`,
`actors.detach`,
`actors.died`,
`actors.direct`,
`actors.dropped`,
`actors.expression`,
`actors.faceNames`,
`actors.freeze`,
`actors.guarded`,
`actors.info`,
`actors.info.behaviour`,
`actors.info.directedBy`,
`actors.info.target`,
`actors.letGo`,
`actors.lifted`,
`actors.lifted.lifter`,
`actors.light`,
`actors.list`,
`actors.materials`,
`actors.play`,
`actors.playSound`,
`actors.pose`,
`actors.poseBone`,
`actors.remove`,
`actors.removed`,
`actors.setAnimRate`,
`actors.setAnimVar`,
`actors.setAnimationRules`,
`actors.setLife`,
`actors.setMaterialVisible`,
`actors.setPose`,
`actors.setPosition`,
`actors.setRotation`,
`actors.setVelocity`,
`actors.setVisible`,
`actors.sounds`,
`actors.spawn`,
`actors.spawned`,
`actors.stopAnimation`,
`actors.thrown`,
`audio`,
`audio.duck`,
`audio.load`,
`audio.play`,
`audio.playAt`,
`audio.playOn`,
`audio.routeToPad`,
`audio.setGroupVolume`,
`benchmark`,
`benchmark.copy`,
`benchmark.finish`,
`benchmark.noon`,
`benchmark.openLogs`,
`benchmark.play`,
`benchmark.playback`,
`benchmark.request`,
`benchmark.run`,
`benchmark.stop`,
`camera`,
`camera.follow`,
`camera.override`,
`camera.override.collide`,
`camera.override.drivePlayerFacing`,
`camera.override.lens`,
`camera.override.near`,
`camera.override.roll`,
`camera.setAutoTurn`,
`camera.setFovScale`,
`camera.setLockOnMode`,
`camera.state`,
`camera.state.fov`,
`content`,
`content.actor`,
`content.actor.character`,
`content.actor.commands`,
`content.actor.gameAnimations`,
`content.actor.gameParams`,
`content.actor.madeAnimations`,
`content.actor.talk`,
`content.alias`,
`content.animationFile`,
`content.change`,
`content.changeActor`,
`content.changeActor.commands`,
`content.changeActor.gameParams`,
`content.changeActor.sounds`,
`content.flag`,
`content.flag.saved`,
`content.item`,
`content.item.gameParams`,
`content.item.independentSlot`,
`content.item.lateName`,
`content.messages`,
`content.model`,
`content.modelOf`,
`content.particleLimit`,
`content.patch`,
`content.patch.assetSources`,
`content.patch.flagItem`,
`content.patch.flowActor`,
`content.patch.flowCalls`,
`content.patch.flowCase`,
`content.patch.from`,
`content.patch.vector`,
`content.path`,
`content.patrol`,
`content.place`,
`content.place.bakeable`,
`content.prop`,
`content.read`,
`content.read.actorName`,
`content.read.component`,
`content.read.item`,
`content.read.mapFrame`,
`content.read.mapName`,
`content.read.mapPages`,
`content.read.mapPagesSync`,
`content.read.mapParam`,
`content.read.mapParamSync`,
`content.read.placements`,
`content.read.placementsSync`,
`content.read.row`,
`content.read.rowSync`,
`content.read.text`,
`content.read.version`,
`content.schedule`,
`content.schedule.states`,
`content.serve`,
`content.sound`,
`content.text`,
`content.tree`,
`dev`,
`dev.enabled`,
`dev.keep`,
`dev.reloading`,
`exefs.choice`,
`files`,
`files.bytes`,
`files.bytesSync`,
`files.exists`,
`files.json`,
`files.list`,
`files.size`,
`files.text`,
`files.textSync`,
`game`,
`game.after`,
`game.flagChanged`,
`game.flags`,
`game.flags.enumArray`,
`game.flags.enumValue`,
`game.flags.enumValues`,
`game.flags.evaluate`,
`game.flags.exists`,
`game.flags.get`,
`game.flags.getArray`,
`game.flags.getFloat`,
`game.flags.getMany`,
`game.flags.has`,
`game.flags.kind`,
`game.flags.placement`,
`game.flags.placements`,
`game.flags.set`,
`game.flags.set.enum`,
`game.flags.text`,
`game.flagsChanged`,
`game.frame`,
`game.holdMap`,
`game.mapLoaded`,
`game.mapLoading`,
`game.pause`,
`game.pauseMenu`,
`game.pauseMenu.addButton`,
`game.pauseMenu.addFooterButton`,
`game.pauseMenu.addPage`,
`game.paused`,
`game.saveWriting`,
`game.skipsCutscenes`,
`game.songPlayed`,
`game.songbookPreview`,
`game.state`,
`game.state.timeOfDay`,
`game.textShown`,
`game.titleMenu`,
`game.titleMenu.entry`,
`game.titleMenu.entryFocusChanged`,
`game.titleMenu.entryPressed`,
`game.titleMenu.removeEntry`,
`game.titleMenu.replaceButton`,
`game.titleMenu.setCapture`,
`game.titleMenu.setEntry`,
`game.update`,
`gfx`,
`gfx.coat`,
`gfx.effect`,
`gfx.model`,
`gfx.outputEffect`,
`gfx.particles`,
`gfx.particles.hide`,
`gfx.particles.replace`,
`gfx.programs`,
`gfx.programs.afterDraw`,
`gfx.programs.blendHistory`,
`gfx.programs.overridePipeline`,
`gfx.programs.patchCurve`,
`gfx.programs.preloadMaterial`,
`gfx.programs.replaceMaterial`,
`gfx.programs.scaleConstant`,
`gfx.programs.seen`,
`gfx.programs.watch`,
`gfx.renderer`,
`gfx.screenshot`,
`gfx.setPost`,
`gfx.setReShadeSplit`,
`gfx.world`,
`gfx.world.billboard`,
`gfx.world.box`,
`gfx.world.circle`,
`gfx.world.line`,
`gfx.world.model`,
`hooks`,
`hooks.call`,
`hooks.captures`,
`hooks.listen`,
`hooks.publish`,
`hooks.setRules`,
`hooks.setValue`,
`hooks.sites`,
`i18n`,
`i18n.gameLang`,
`i18n.lang`,
`i18n.langs`,
`i18n.t`,
`i18n.tGame`,
`input`,
`input.action`,
`input.pad`,
`input.pad.device`,
`input.pad.intercept`,
`input.pad.state`,
`input.pad.transform`,
`input.pointer`,
`input.pointer.capture`,
`input.press`,
`input.rumble`,
`ipc`,
`ipc.connect`,
`items`,
`items.checked`,
`items.checksReset`,
`items.clearEquipment`,
`items.equipmentChanged`,
`items.equipmentConfirmed`,
`items.equipmentEligible`,
`items.equipmentWorn`,
`items.grant`,
`items.granted`,
`items.held`,
`items.isSelected`,
`items.nativeItemEligible`,
`items.nativeItemSelected`,
`items.pending`,
`items.registerUsable`,
`items.remove`,
`items.selectNativeItem`,
`items.setAccessoryWorn`,
`items.setClearOnReselect`,
`items.setEquipment`,
`items.setEquipmentWorn`,
`items.setQuickSelectHidden`,
`items.setUsableCount`,
`log`,
`log.debug`,
`log.error`,
`log.info`,
`log.warn`,
`map`,
`map.add`,
`map.changed`,
`map.chosen`,
`map.cursor`,
`map.cursor.disable`,
`map.cursor.enable`,
`map.cursor.position`,
`map.focused`,
`map.fromScreen`,
`map.gameIcons`,
`map.layer`,
`map.layer.file`,
`map.layer.minimap`,
`map.markerAt`,
`map.override`,
`map.pageAt`,
`map.screen`,
`map.setFloor`,
`map.toScreen`,
`memory`,
`memory.read`,
`memory.regions`,
`memory.write`,
`mods`,
`modsHost`,
`modsHost.edit`,
`modsHost.find`,
`modsHost.options`,
`modsHost.profileChanged`,
`modsHost.restartToApply`,
`modsHost.setMods`,
`modsHost.settings`,
`modsHost.startupFailed`,
`modsHost.state`,
`modsHost.stateChanged`,
`modsHost.tab`,
`nav`,
`nav.closest`,
`nav.path`,
`navi`,
`navi.lines`,
`navi.say`,
`net`,
`net.connect`,
`net.fetch`,
`permissions`,
`permissions.changed`,
`permissions.has`,
`permissions.request`,
`player`,
`player.actor`,
`player.attention`,
`player.blockLockOn`,
`player.clearAttentionScoring`,
`player.clearPreferredTarget`,
`player.clearRollRate`,
`player.clearSpeedRate`,
`player.kill`,
`player.magic`,
`player.preferTarget`,
`player.provideStat`,
`player.refillMagic`,
`player.resetAirPeak`,
`player.roll`,
`player.set`,
`player.setAge`,
`player.setAge.whileHere`,
`player.setAttentionScoring`,
`player.setAttentionScoring.directLockSwitch`,
`player.setFullMagicHighlight`,
`player.setPosition`,
`player.setRollRate`,
`player.setSpeedRate`,
`player.speeds`,
`player.state`,
`player.state.airPeakY`,
`player.state.gait`,
`player.state.heartPieces`,
`player.state.life`,
`player.state.maxLife`,
`player.state.maxRupees`,
`player.state.position`,
`player.state.rolling`,
`player.state.rupees`,
`player.state.skulltulas`,
`player.state.velocity`,
`player.target`,
`progress`,
`progress.catalogue`,
`progress.changed`,
`progress.details`,
`progress.lists`,
`progress.states`,
`progress.text`,
`progressHost`,
`progressHost.catalog`,
`progressHost.changed`,
`progressHost.group`,
`progressHost.set`,
`progressHost.state`,
`progressHost.uses`,
`progressHost.values`,
`progressHost.watch`,
`romfs`,
`romfs.load`,
`romfs.read`,
`romfs.size`,
`rules`,
`rules.actorLife`,
`rules.actorLife.add`,
`rules.bottles`,
`rules.bottles.add`,
`rules.damageDealt`,
`rules.damageDealt.add`,
`rules.damageTaken`,
`rules.damageTaken.add`,
`rules.falls`,
`rules.falls.add`,
`rules.grappleBounces`,
`rules.grappleBounces.add`,
`rules.grappleReach`,
`rules.grappleReach.add`,
`rules.grappleReach.addExtreme`,
`rules.heals`,
`rules.heals.add`,
`rules.prices`,
`rules.prices.add`,
`rules.remove`,
`rules.rewards`,
`rules.rewards.add`,
`rules.rupees`,
`rules.rupees.add`,
`rules.skips`,
`rules.skips.add`,
`settings`,
`settings.changed`,
`settings.get`,
`settings.get.layout`,
`settings.get.presetValues`,
`settings.pressed`,
`settings.readChanged`,
`settings.set`,
`settings.setHints`,
`settings.setLocked`,
`settingsHost`,
`settingsHost.answer`,
`settingsHost.bind`,
`settingsHost.bindQuestion`,
`settingsHost.binding`,
`settingsHost.changed`,
`settingsHost.decls`,
`settingsHost.open`,
`settingsHost.press`,
`settingsHost.putKeybind`,
`settingsHost.putPad`,
`settingsHost.putText`,
`settingsHost.reset`,
`settingsHost.rows`,
`settingsHost.rowsChanged`,
`settingsHost.set`,
`settingsHost.state`,
`settingsHost.status`,
`settingsHost.texts`,
`stats`,
`stats.frame`,
`stats.graph`,
`stats.history`,
`stats.modTime`,
`stats.mods`,
`stats.system`,
`stopping`,
`storage`,
`storage.global`,
`storage.global.dataVersion`,
`storage.global.get`,
`storage.global.has`,
`storage.global.keys`,
`storage.global.remove`,
`storage.global.set`,
`storage.global.setDataVersion`,
`storage.global.usedBytes`,
`storage.profile`,
`storage.profile.dataVersion`,
`storage.profile.get`,
`storage.profile.has`,
`storage.profile.keys`,
`storage.profile.remove`,
`storage.profile.set`,
`storage.profile.setDataVersion`,
`storage.profile.usedBytes`,
`storage.save`,
`storage.save.dataVersion`,
`storage.save.flagChanged`,
`storage.save.flags`,
`storage.save.flags.get`,
`storage.save.flags.has`,
`storage.save.flags.names`,
`storage.save.flags.of`,
`storage.save.flags.set`,
`storage.save.get`,
`storage.save.has`,
`storage.save.keys`,
`storage.save.loaded`,
`storage.save.remove`,
`storage.save.set`,
`storage.save.setDataVersion`,
`storage.save.slot`,
`storage.save.usedBytes`,
`storage.saves`,
`storage.saves.current`,
`storage.saves.profile`,
`storage.saves.slots`,
`storage.saves.slots.playTime`,
`storage.saves.start`,
`storage.saves.titleSkip`,
`time`,
`time.after`,
`time.every`,
`time.gameStarted`,
`time.now`,
`ui.buttonPrompt.gameIcon`,
`ui.hud.lockOn`,
`ui.hud.underGameHud`,
`ui.icon.commonTexture`,
`ui.surface.map`,
`ui.surface.minimap`,
`worker`,
`world`,
`world.cast`,
`world.destinations`,
`world.overlap`,
`world.ray`,
`world.rayAll`,
`world.setState`,
`world.state`,
`world.states`,
`world.travel`,
`world.travel.starter`,
`world.travel.whileHere`
<!-- /generated:features -->

```js
import { has } from "longshot";
import { update } from "longshot/game";
import log from "longshot/log";

if (has("player.state.rupees"))
  update.on(showRupees);
else
  log.warn("this game build has no rupee count; the rupee display is off");
```

Calling a function or subscribing to an event the build lacks throws `NotAvailableError`, whose `feature` names it.
A record field whose feature is missing (such as `life` without `player.state.life`) reads `null`. Put the feature
in `requires` if your mod cannot do without it; with `Longshot.exe mod types`, TypeScript then knows it is never `null`.

## What a script cannot do

In the game, the script runs in a sandbox with nothing but the language and the `longshot` modules. The fake game
gives your script the same environment, so a mod that reaches for more fails in your tests too, but it does not
enforce it against a mod that tries to escape (see [the warning above](#testing-with-the-fake-game)):

- no files but its own, read-only ([`longshot/files`](data-files.md), JSON imports), no network but what
  `longshot/net` allows, no `process`, no `require`, no timers of the browser's or Node's kind;
- no `eval` or `new Function`, no `SharedArrayBuffer`, `Atomics` or `WebAssembly`;
- **built-in prototypes are frozen**, and so are the API's modules. Assigning over an inherited property throws: in
  an `Error` subclass, write `name = "MyError";` as a class field (or use `Object.defineProperty`) rather than
  `this.name = ...` in the constructor;
- one interpreter per mod: two mods never share an object;
- budgets: 50 ms of CPU time a callback (hard hang guard; sustained overruns past 5 ms/frame are tracked by a wall-time-drained leaky bucket), 64 MB of heap; a mod that faults 3 times in a minute is stopped for the session and named
  ([the limits](#the-limits)).

## Errors

The API's errors are classes of the module `longshot`, so a mod tells them apart with `instanceof`. Each extends
`LongshotError` (itself an `Error`), and its `name` is its class's. *From the schema:*

<!-- generated:errors -->
| Error | When | Fields |
|---|---|---|
| `LongshotError` | What every error of the API extends (itself an `Error`). Never thrown as itself. |  |
| `ArgumentError` | An argument has the wrong type, is out of range, is missing or is one too many. The message names it. |  |
| `ContextError` | The call is not allowed where it was made, for example a game call from a worker, or from a stopped mod. |  |
| `PermissionError` | The mod does not hold the permission the call needs. The message names the permission. | `permission` |
| `NotAvailableError` | The feature does not exist in this game build (`has()` says false). The message names the feature. | `feature` |
| `UnknownNameError` | A name (a flag, a map, an item) is not in this game build's name list. | `list`, `value` |
| `ClaimError` | Another mod holds the exclusive claim this call needs (spec 9.8: `camera`, `input.pad`, `items.rewards`, `items.prices`, `audio.groups`, `map.game-icons`), or names it in its manifest's `claims`; or the call needs a claim the mod's own manifest must name, and it does not (`map.game-icons`: `holder` is then empty). Of a shared claim (`items.rewards`, `items.prices`: several mods hold it at once), also another running mod's rule at the place this one names; the message names both mods and the place. Nothing was taken. A claim is held from the call that takes it until its handle is released or the mod stops. | `claim`, `holder` |
| `StaleHandleError` | The handle is no longer live: it was released (its `release()`, or the end of its `using` block), or the mod stopped (spec 9.2). Releasing it again is no error; anything else it is asked is. |  |
| `ModCallError` | A call to another mod's export failed (spec 9.8): the mod is not running or stopped during the call, the export is not one it has, a value could not cross, or the export threw (the message says what it threw). | `mod`, `reason` |
| `NetError` | A connection or a request failed or was refused by the network's rules (spec 9.4): an address on your own network without `net.lan`, a redirect to an origin not granted, a failed handshake, an unreachable server. | `url`, `reason` |
| `MemoryError` | Guest memory refused a read or a write (`longshot/memory`): the range is not memory the game was given, is Longshot's own, is the game's code (compiled ahead of time: never written) or is read-only. The message names the range. | `address`, `reason` |
| `NewerDataError` | The mod's stored data was written by a newer version of the mod (or a newer Longshot) than the one running: it is kept as it is and not handed to this one (Modding API spec 9.6). The message names the versions. | `scope`, `version` |
| `QuotaError` | A `Store`'s `set` would pass its scope's quota of bytes or of keys: refused, with nothing changed (spec 9.5, 12.6). The message says how much. | `scope` |
| `WriteRefusedError` | Longshot refuses this change to the game, whenever it is asked: the flag is on the deny list, it is of a kind no mod writes, or it is an enum whose values are not known (the reference's Writes). A write refused only for now (the game not in play) is not an error: the call returns false. The message says why. | `flag`, `reason` |
| `LimitError` | A limit of the sandbox was hit (Modding API Spec 12.6), for example more than 1,024 subscriptions at once. |  |
| `NotFoundError` | The mod has no file of that path (`longshot/files`): none there, a folder where a file was asked for, or one whose name differs in case from the path's (paths are compared as written, on every system). The message names the path. |  |
| `HostError` | Longshot broke its own promise: a value the host returned failed the API's checks. A bug in Longshot, worth reporting; any call can throw it. (Not the interpreter's own InternalError, which is what running out of memory or time looks like, and which a mod cannot catch.) |  |
| `SettingsHostError` | A change of the Insert menu's settings was refused (`longshot/settings-host`): `code` says why, `text` in a sentence to show the player. | `code`, `text` |
| `ModsHostError` | An edit of the Mods tab was refused (`longshot/mods-host`): `code` says why, `text` in a sentence to show the player. | `code`, `text` |
<!-- /generated:errors -->

```js
import { UnknownNameError } from "longshot";
import { flags } from "longshot/game";

try {
  flags.get(name);
} catch (e) {
  if (!(e instanceof UnknownNameError)) throw e;
  // e.list === "flags", e.value === name
}
```

Each mod has its own classes (they are made in its own interpreter), so an error never crosses between two mods as
the same class. `HostError` is a bug in Longshot, not in your mod; QuickJS's own `InternalError` (out of memory, out
of time) cannot be caught at all.

## Running it in the game

Put the mod's folder in the profile's `mods` folder, as it is (`Longshot.exe mod run` instead links the mod's own
folder in where it is, as a development mod): there is no build first, since the game compiles `src/` as it loads it.
It goes in directly as `mods/<name>/` (a manual mod), or as `mods/<owner>/<name>/` of its id ([Ids](manifest.md#ids)
says why a folder elsewhere is refused); or put in its package from `Longshot.exe mod pack` (a
`.lsmod`, or a `.zip` with `mod.toml` at its root). The game gives it a row in the Insert menu's Mods tab under its
id: at once when it is running and the mod is one that [can be added while it runs](dev.md#mods-added-and-removed),
else at its next start. Then:

1. **It is off until you turn it on.** A mod found for the first time stays off until the player has seen what it asks
   for. Turn it on in the Mods tab (or in the profile's `profile.json`): a script mod with nothing else
   starts at once, any other at the next start. The game confines itself at every start ([the
   sandbox](../dev/reference/sandbox.md)), and a player's script mod runs only in a confined game: in one the
   system could not confine (the log's `sandbox:` lines say why), every script mod waits
   ([lifecycle](#which-mods-switch-at-once)).
2. **Its dependencies are resolved** as [the manifest guide](manifest.md#how-the-resolver-decides) says: a mod that
   does not load is named in the log (`mods: <id>: not loaded: ...`) and in its Mods tab row, with the reason code.
   A mod written for another API version is one of them (`api`): it never gets as far as an import.
3. **Its permissions must be granted.** The game asks for them in [its own window](#the-permission-prompt), or, for
   a mod of low-risk permissions with no way off the PC, grants them without asking. The grants
   are kept in the profile's `profile.json`, in the mod's entry, where a test setup can also write them by hand:

   ```json
   { "mods": [ { "id": "local/heart-log", "path": "mods/heart-log", "on": true, "granted": ["state.read"] } ] }
   ```

   A mod whose `permissions` are not all granted does not start, and the log and its Mods tab row say which are
   missing. `optionalPermissions` are granted the same way, or not at all. A permission named in `granted` but not in
   the manifest is not given.
4. **A package is unpacked** once into the game folder's `modcache/packages/<sha256>`, with every check of
   [packages](packages.md); a folder mod is read where it is. The folder at `<owner>/<name>/` of its id wins over every other copy of it; copies in two places with none there load neither ([packages](packages.md)).
5. **From the first frame**, one mod a frame in load order, the game makes the mod's interpreter on its main thread and
   runs the entry module; the log
   says `script runtime: started <id> <version>`, or why it did not start (the module threw, an import failed, it ran
   too long). From then on its callbacks run at the frame's serial point, mods in load order.

Lines your mod logs go to the game's log as `mod runtime: <id>: <text>` (one line each: control characters become
spaces), `log.debug` lines too. A folder mod reloads when its files change, dev mode
or not ([hot reload](dev.md)); a script mod's switch in the Mods tab applies at once ([lifecycle](#when-the-player-turns-your-mod-off)).

### The limits

| Limit | What happens past it |
|---|---|
| 64 MB of heap a mod | The allocation fails with an out-of-memory error the script cannot catch: the callback faults |
| Time | Every budget below is your script's own **CPU time**: the time your script's thread ran in user mode, never the clock on the wall nor the kernel's time for it. A PC that is loaded, swapping or reading its disk takes the thread off its core, or into the kernel to fetch its pages back (zram's decompression), and that time is not your mod's: it is shown in the fault's line ("in the kernel"), never counted. On Windows, which tells user time apart only in 15.6 ms steps, the budgets count the thread's whole CPU time: time off its core is still not yours, the kernel's work on your thread is, and the line shows about 0 in the kernel. Major page faults are logged as information (at most every 10 seconds a mod), never a fault. The API's work for a call runs on your mod's thread, in the frame, so it is your time: a costly call is no way round the budget. What a service does on another thread (`romfs.load`'s read of the file, a worker) is not counted, nor is a compile: your TypeScript's, as the game loads it, and a shader's in `gfx.effect()` ([gfx](gfx.md#cost-and-the-budget)). The wall clock is only a guard against a real hang: 10 times the budget, at least 5 seconds (a fault) |
| 50 ms a callback | Interrupted, uncatchable; a fault. Once the 50 ms have passed, the interpreter checks at its next step (a call, or a loop going round), so a loop of slow built-ins stops after the one it is in. Regular expressions are interrupted too. Most other built-ins and the API's own code are not checked while they run: a callback that ran past 50 ms inside one (a large sort, maths on a huge BigInt) is counted as a fault when it returns, and the frame it ran in is that much late. BigInts can be up to a million bits, and converting one that size to text takes seconds: keep them small |
| 4,194,304 elements for `Array.prototype` methods | Most of the engine's array methods do not check the clock while they walk a length, so a length above this (an array-like `{ length: 2 ** 53 - 1 }`, or `a.length = 2 ** 32 - 1`, or a string that long used as the array) throws `RangeError` before they start. On a Proxy, those methods check its `length` at each read; the ones that check the clock as they walk (`every`, `some`, `forEach`, `map`, `filter`, `reduce`, `reduceRight`, the `find` methods, `includes`, `indexOf`, `lastIndexOf`) check it once before they start, and the callback budget stops them after. `concat` caps the length of its result and copies in steps the interrupt sees, so the callback budget can stop it. `flat` and `flatMap` have no cap: they run in steps the callback budget stops. A mutating method (`reverse`, `splice`, `sort`...) called on an object whose `length` is not a plain number of its own, a Proxy excepted, throws `TypeError` |
| Long searches and sorts | Built-ins whose own loops grow with the square of their input are done in steps the interrupt sees past a size, with the same answers: a string's `indexOf`, `lastIndexOf`, `includes`, `split`, `replace` and `replaceAll` once the string's length times the needle's passes 2^24, an array's `indexOf`, `lastIndexOf` and `includes` of a string longer than 4,096, an array's default `sort` and `toSorted` (the spec's comparison, as a function), and a typed array's default sort past 65,536 elements. They are slower there than the engine's own, and interrupted at 50 ms like your code |
| Promise jobs | Run after the callback that queued them, within its 50 ms; what is left when the time is up stays queued for the mod's next callback, and the call counts as a fault |
| 2 ms of one mod's script in a frame | Warned about in the log, at most every 10 seconds |
| 50 ms of one mod's script in a frame | A fault: the callback that crosses it is interrupted there, and the mod's callbacks after it wait for the next frame. Sustained per-frame overruns past 5 ms/frame (drained by wall time between bursts) log a slowdown warning once per mod instance |
| 4 ms of every mod's script together in a frame | Warned about in the log |
| 3 faults in a minute | The mod is stopped for the session: its subscriptions end, its interpreter is freed, and the log and the Mods tab say why. A built-in mod (`system/`) starts again by itself 5 s later, rate-limited by a 60 s cooldown between automatic attempts |
| One call 500 ms past its budget | The mod is stopped at once, as for 3 faults: a built-in or API call that held the game that long, where nothing could interrupt it |
| 1 s for the entry module, its imports included | The mod does not start |
| 100 log lines a second | The rest of that second's lines are dropped and counted; the log says how many once the second is over. Nothing is thrown |
| 1,024 subscriptions at once | `LimitError` is thrown (a slot freed by `off()` is used again) |

A fault is a callback that threw, was interrupted, ran out of memory or left a rejected promise that nothing handled.
One slow moment is one fault: a callback that faulted for its time is not counted again for its frame's 50 ms.

A warning or a fault for time says where the time went, so you can tell your script from a busy PC:

```
local/enemy-names: fault in longshot/game update listener: it ran 56.1 ms of CPU, over the 50 ms a callback may (56.1 ms
of CPU, 64.8 ms on the wall clock: the API's calls 52.0 ms, 49.0 ms of CPU (3, the most actors.list 50.0 ms in 1, 48.0 ms
of CPU), the garbage collector
0.0 ms (0 runs), its own JavaScript ~12.8 ms; 0.1 ms in the kernel (not counted), 0 major page faults)
```

The API's calls count the making of their results as script objects (a `list()` of 500 actors is 500 objects: filter
it in the call, [Actors](actors.md)). Your own JavaScript is the rest of the wall-clock time. Major page faults (Linux)
are pages read back from the disk while it ran: a PC that is swapping. The garbage collector runs at the frame's end,
after your callbacks, when your heap grew by half since the last run; its time is in your frame's warning, never a
fault.
One faulting callback does not stop the others, and does not stop the mod until the third in a minute.

## When the player turns your mod off

The player switches mods on and off in the game's Mods tab **while they play**, with no restart (Modding API spec
7.6). This page is what that means for a mod's code: what runs when it is turned off, what is kept, and what is
not. The event is `stopping` of the module `longshot` (its [reference](reference.md#stopping)).

### Which mods switch at once

Most mods switch **while the game runs**:

- a **script mod** (`runtime = "js"` and an `entry`): its script stops (below) or starts afresh at the next frame;
- a mod with **files** (a `romfs` or `patches` folder) or a **content module** (`content`), with a script or without,
  packed or a folder: the game's file layers are rebuilt at the frame of the switch (as for
  [hot reload](dev.md#files-content-and-patches)), so its files and its content stage's outputs are served, or the
  game's own again, from the next time the game reads them. A file it already holds is not read again, and no game run
  has seen a visible change: when the map you are in loaded one of them the Mods tab says parts of the change may need a
  restart to show (dev mode [reloads the map](dev.md#files-content-and-patches) instead). Turned on, a content module runs as at the start, once the mod loads;
- its **cheats** (`cheats/`, in a mod with no code): they run only while the mod is on (their file is read at the start
  whether it is on or off);
- its [**ReShade presets**](reshade.md) (`reshade/`): they leave the preset row when the mod is off, and a mod of
  presets alone switches at once;
- a **move** in the Mods tab of a mod whose place only orders the file layers (files, cheats or a content module, and no
  script): the layers are rebuilt in the new order.

These still take effect at the **next start**, and the Mods tab says "Takes effect when you restart":

- **code**: ExeFS patches or code modules (`exefs/`), a mod's own hook sites
  (`sites.toml`). The game's code is translated ahead of time with them in it; a mod's patches that the build made a
  switch are chosen once, before any of the game's code runs, and what they wrote into the game's data cannot be taken
  back while it runs;
- a **texture pack** (`gfx.textures`): the renderer chooses its replacements, and makes their textures, at the start;
- a mod that a mod of those needs (a required dependency): the one that needs it cannot stop while the game runs, so
  neither can it. Between mods that switch, turning one off stops the mods that need it first, as below;
- a **move** of a mod with code, a texture pack or a script, past another such: code's bytes go in in the build's
  order, a texture pack's replacements in the start's, and scripts load in the order the start resolved;
- a **cheat file** or a mod's `mod.toml` changed while the game runs (its cheats and its permissions, settings and
  entry are read at the start);
- what a file needs **more room** for in the resource size table than the game set at the start (a file that grew, or
  a new file): the game reads that table once. The file keeps its old bytes until the next start, as with hot reload,
  while the rest of the mod switches;
- any switch with `HOS_MODS_WATCH=0` (nothing is rebuilt), and in the game's test mode.

Nothing in `mod.toml` asks for one or the other: it follows from what the mod has.

The [sandbox](../dev/reference/sandbox.md) is off by default. With `HOS_SANDBOX=1` the game is confined at its start, and
a player's script mod starts only in a confined game. One that the system could not confine (a kernel without Landlock, a Windows drive with no
permissions to grant: the log's `sandbox:` lines say which) holds a script mod turned on instead: its row says "the game is
not confined: a script mod waits", and so does a content module's (its script runs too); a mod of files alone loads.
With the sandbox off (the default) every script mod starts, unconfined.

### What happens when it is turned off

At the frame the player turns it off, after the frame's other events (`dev.reloading`'s place, then `stopping`, order
18 of [the frame's order](api-schema.md#the-frames-order)):

1. `stopping` fires, once, with `{ reason, mod }`:
   - `reason: "disabled"`: the player turned this mod off (`mod` is its own id);
   - `reason: "dependency"`: the player turned off a mod it needs (`mod` is that one's id), which stops this one too.
     The mods that need others stop first: a library's `stopping` comes after its dependents'.
2. The mod is stopped as any stop does it: every subscription and timer ends, its UI is unmounted, its claims
   (`camera`, `input.pad`) are given back and the camera and the HUD are the game's again, its input filters and
   actions go, its data rules leave the game's table at the next frame, its workers and sockets close, calls to its
   exports are refused (`ModCallError`, `not-running`), and Promises it waits for are never settled.
3. Its interpreter is freed. Nothing of its code runs again until it is turned on.

```ts
import { stopping } from "longshot";
import { state } from "longshot/game";
import { save } from "longshot/storage";
import log from "longshot/log";

stopping.on(({ reason, mod }) => {
  save.set("lastMap", state().map);   // storage is kept: the next start reads it back
  log.info(`stopping (${reason}${reason === "dependency" ? `: ${mod} was turned off` : ""})`);
});
```

What a `stopping` listener may do: read the game, write storage and settings, log. It runs under the same 50 ms as
every callback. What it may not count on:

- **Writes are not made.** A `flags.set` or `player.set` asked in the listener is refused at the frame's writes (as a
  `dev.reloading` listener's): the mod is stopped by then. What the mod changed before and the game has not saved is
  undone as it stops ([below](#undoing-a-mods-changes)).
- **No later frame.** Timers set, Promises started and UI mounted in the listener never run or show.
- **It is not called for every stop.** A mod stopped for its faults (three in a minute) gets no `stopping`, nor does
  one stopped for a reload (its files changed, or the mod inspector's Reload: that is `dev.reloading`), nor does any mod when the game quits. Keep what must
  survive in storage as you go, not only in `stopping`.

### Undoing a mod's changes

Every change a mod makes to what the game saves is noted as it is made: a flag (`game.flags.set`, `player.set`,
`world.setState`), an item given (`items.grant`, once the game took it) or taken (`items.remove`), the game's memory
(`memory.write`), and whether a placed actor comes back (`actors.despawn`'s `respawn`: the placement's saved flag, noted
when the game is asked at Link's update). Other writes to actors are not: the game saves none of them (an actor taken
away by `despawn` itself is not brought back by an undo; only its placement's flag is put back). **A mod that stops
undoes its changes the game has not saved yet**, whatever stopped it (the player's switch, its faults, a failed start,
a reload):

- They are put back at the next frame's writes, newest first, each **only where the game still has the mod's value**:
  a flag the game or another mod changed since, or an item Link has used since, is left as it is.
- **Changes already in a save stay.** The game's save (asked, then written) keeps the changes made before it; a save
  loaded drops the changes not in it from the record (the game's state they describe is gone), so nothing of them is
  undone later.
- Items need play (the pouch): out of play their undo waits for it. An item counts what the game's pouch showed moved
  (a grant of five bombs with room for one counts one; a gift's item, `rewards.gift`, is the one undone), and its undo
  counts as done once the pouch shows it, a frame later. Rupees (the wallet) and bottles (their slots) are not undone.
  A grant with a key whose item an undo took back is given again at the mod's next start, unless a save asked before
  the undo holds it. A save made from the pause menu holds every change made before it: a mod stopped just before it
  keeps them, as saved.
- The mod's page in the Mods tab says what its stop did, on its **Changes** line while it is off: for example
  "Turned off: 12 changes undone, 3 kept (already saved)" (and how many were left as the game has them now, or wait
  for play).
- A very large memory write (past 4 KiB), or more than 4,096 changes of every mod together, are not all kept: the count
  then says "+" (at least that many).

Nothing in a mod's code takes part: it is the player's choice, the game's own record.

### What is kept

- **Storage** (`longshot/storage`) and **settings** (`longshot/settings`): on the disk and in the game, untouched by a
  stop. The next start reads them back as they were.
- **The player's grants**: in the profile's `profile.json` (the unsafe tier's in its `trust.json`), as they were. Turned on again, the mod is not asked again for what it was
  granted; one it lacks is asked for first (the permission prompt), and it starts once the player allows it.
- **Its switch**: in `profile.json` (`"on"`), as the Mods tab always kept it, so the next start has it the same.

Nothing else is: values in variables, `dev.keep`'s values (those are kept across a reload only) and handles
all end with the interpreter.

### Turned on again

Turned on, the mod starts as at the start of the game: the resolver checks it against the mods that run now (its
dependencies on and loaded, no claim or incompatibility with one that runs), and its entry module runs **afresh** in a
new interpreter at the next frame, one mod a frame in load order. A mod that cannot load now stays On in `profile.json`
and its line says why ("Not loaded: a mod it needs is off"); it starts by itself once that changes, for example when
the player turns its library back on.

A mod stopped for its faults can be started again from the Mods tab (the **Start again** line of its page): the same fresh
start.

### Testing it

The fake game does the same: `game.turnOff()` fires `stopping` with `{ reason: "disabled", mod: <its id> }` (or
`game.turnOff({ reason: "dependency", mod: "owner/lib" })`) and stops the mod, and `game.turnOn()` runs its entry
module again in a new realm, its storage and settings kept.

```ts
import type { Tests } from "longshot/testing";

export default {
  "keeps its count across being turned off": async (game, assert) => {
    await game.frames(1);
    await game.turnOff();
    assert.ok(game.stopped && game.turnedOff);
    await game.turnOn();   // (its entry module again: what it stored is read back)
    await game.frames(1);
  },
} satisfies Tests;
```

## Coming later

The [spec](https://git.magicbean.dev/MagicBeanDev/Longshot/wiki/Modding-API-Spec) describes the whole API; each
module arrives when the game service under it exists. Here now: `longshot/ui` (HUD, windows, a settings page, slots:
[Mods' UI](ui.md)), [settings](settings.md), the permission prompt, timers and [dev mode](dev.md), writing flags and
Link's values ([writes](writes.md)), [items](items.md), [input](input.md) and the [camera](camera.md), damage and reward
[rules](rules.md), [actors](actors.md) (writes, spawning, attaching, answers) and [scripted components](behaviour.md),
[content](content.md), [sounds](audio.md), [screen effects](gfx.md) and [world drawing](world.md),
[mods working together](mods-together.md), [the network](net.md), [workers](workers.md), [local IPC](ipc.md) for
system mods, and the [unsafe tier](unsafe.md). Still to come: the rest of items (the whole
inventory: [the items guide](items.md) has what is here), and multiplayer with co-op
([#68](https://git.magicbean.dev/MagicBeanDev/Longshot/pulls/68)). Later and additive: `once()`, and filters on more
events (the actors' have them). How the API is put together, for people working on Longshot itself, is in
[The API schema](api-schema.md).
