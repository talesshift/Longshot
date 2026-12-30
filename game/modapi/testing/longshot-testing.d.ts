// The test API's types: `import type { Tests, FakeGame } from "longshot/testing"` in a mod's tests
// (docs/modding/testing.md). Written by hand beside the runner they describe (runner.js, and the fake game of
// `Longshot.exe mod test`: game/crates/modtool/src/testing_game/); `Longshot.exe mod types` writes this file into a
// mod's types/ folder (types/longshot-testing.d.ts). Types only: a test imports them with `import type`.
declare module "longshot/testing" {
  import type { ActorInfo, ActorQuery, Age, EquipmentSlot, ErrorName, Feature, Gait, GameState, GrantResult, ItemReason, LiftState,
    PadButton, PadButtons, PauseMenuStockTab, PauseMenuFooterShortcut, Permission, PlayerState, Rotation, Song, SongSource, Stick, Value, Vec3,
    Version } from "longshot";

  /** longshot/stats' StatsDetail. */
  export type StatsDetail = "fps" | "frameTime" | "graph" | "breakdown" | "dev";
  /** The frame statistics a test gives the fake renderer (FakeGame.frameStats): FrameStats' fields, the parts as lists. */
  export interface FakeStats {
    detail?: StatsDetail;
    fps?: number;
    gameFps?: number;
    frameGeneration?: boolean;
    frameGenerationBy?: string;
    /** "MFG Unlocker": the renderer found it loaded beside the game (LsFrameStats.framegen_with 1); left out: nothing. */
    frameGenerationWith?: string;
    targetMs?: number;
    frameMs?: number;
    lowFps?: number;
    /** FrameParts' seven, in its order: game, renderer, gpuPresent, pacing, renderThread, gpuFence, mainThread. */
    parts?: readonly number[];
    /** RenderThreadParts' three (recording, gpuSlot, idle); left out: no render thread. */
    renderThread?: readonly number[];
    gpuMs?: number;
    shadersBuilt?: number;
    drawsLeftOut?: number;
    scroll?: number;
    columns?: readonly { ms: number; id?: number; parts?: readonly number[]; renderThread?: readonly number[];
      marked?: boolean }[];
    /** DevStats' eleven texts in its order (vram, textures, draws, dispatches, passes, skipped, uploads, pipelines,
     *  slotWaits, submits, writeBacks). */
    dev?: readonly string[];
    vramOver?: boolean;
    /** DLSS 5's two Dev lines while it runs (nrTime, nrVram); left out: it does not run. */
    nr?: readonly string[];
    version?: string;
    cpu?: string;
    gpu?: string;
    driver?: string;
    render?: readonly string[];
    /** The newest column's slot's start, ms on the present clock (longshot/time now()): stats.history's columns are
     *  stamped back from it a slot (62.5 ms) each. Left out: now, less `scroll` of a slot. */
    slotAt?: number;
    /** The raw frames stats.history(since, true) gives, oldest first: `at` their present, ms on the present clock. */
    samples?: readonly { at: number; ms: number; parts?: readonly number[]; renderThread?: readonly number[];
      marked?: boolean }[];
  }
  export interface LogLine {
    readonly level: "debug" | "info" | "warn" | "error";
    readonly text: string;
    readonly frame: number;
    /** The number of the mod's worker that logged it (longshot/worker); absent for the mod's own lines. */
    readonly worker?: number;
  }

  export interface Fault {
    readonly frame: number;
    readonly time: number;
    readonly where: string;
    readonly name: string;
    readonly message: string;
    readonly stack: string;
  }

  /** One write the mod tried (game.flags.set, player.set): the fake game's twin of the game's dev-mode trace. */
  export interface WriteRecord {
    readonly frame: number;
    readonly call: "game.flags.set" | "player.set";
    readonly flag: string;
    /** The flag's value before, or null when the write was refused before it was read. */
    readonly before: number | null;
    readonly value: number;
    /** "ok" (taken: made after that frame's update), "later" (not in play: the call returned false), or the name of the
     *  error the mod got. */
    readonly result: "ok" | "later" | ErrorName;
  }

  export type ArrayFlagKind = "boolarray" | "intarray" | "enumarray" | "uintarray";
  export type FlagKind = "bool" | "int" | "enum" | "uint" | "float" | "text" | ArrayFlagKind;

  /** mod.toml as the fake game read it (spec 5.2; docs/modding/manifest.md has every field). */
  export interface Manifest {
    readonly id: string;
    readonly version?: string;
    readonly api: string;
    readonly runtime: "js";
    readonly entry: string;
    readonly permissions?: readonly string[];
    readonly requires?: readonly string[];
    readonly dependencies?: readonly string[];
    /** The entry module's exports other mods may call (docs/modding/mods-together.md). */
    readonly exports?: readonly string[];
    /** The servers the mod talks to: "wss://host[:port]", "https://host[:port]" or "*" (docs/modding/net.md). */
    readonly net?: readonly string[];
    /** (Longshot's own system mods only) The local endpoints the mod may connect to (docs/modding/ipc.md). */
    readonly ipc?: readonly string[];
    readonly claims?: readonly string[];
    readonly [field: string]: unknown;
  }

  // ---- mods together, the network ----

  /** A mod stood in by plain functions (`game.fakeMod`), for a test without the other mod's folder. */
  export interface FakeModStandIn {
    readonly manifest: Manifest;
    readonly running: boolean;
    /** Every call another mod made to it. */
    readonly calls: { readonly caller: string; readonly name: string; readonly args: Value[] }[];
    /** Every event it heard (with `on`). */
    readonly heard: { readonly name: string; readonly data: Value; readonly from: string }[];
    /** Emits its event (heard as "<id>:<name>") at the next serial phase. */
    emit(name: string, data: Value): this;
    /** Hears a mod's event by its full name ("owner/name:event"). */
    on(fullName: string, fn: (data: Value, from: string) => void): this;
    /** Adds an entry to a registry; the function returned removes it. */
    addEntry(registry: string, entry: Value): () => void;
    /** Stops it: calls to it are refused (not-running), its entries go. */
    stop(): this;
  }

  /** A mod `game.addMod` runs beside the tested one: its own part of the game. */
  export interface AddedFakeMod extends Pick<FakeGame, "modDir" | "manifest" | "logs" | "faults" | "granted" | "started"
    | "stopped" | "stop"> {
    readonly id: string;
    /** Why the game did not load it, as the resolver says ("dependency-disabled: <id>": a mod it needs is switched off,
     *  game.switches); null when it loaded. */
    readonly notLoaded: string | null;
  }

  export interface FakeModSpec {
    /** Its manifest's name, what the player reads (inspect()'s name); none: its id. */
    name?: string;
    /** Its exports: each gets the arguments copied, `this.caller` the calling mod; what it returns is copied back. */
    exports?: { [name: string]: (this: { caller: string }, ...args: any[]) => Value | void | Promise<Value | void> };
    permissions?: string[];
    claims?: string[];
    version?: string;
    net?: string[];
  }

  /** One message a mod sent to a fake server's socket. */
  export interface NetMessage {
    readonly text: string | null;
    readonly bytes: Uint8Array | null;
  }

  /** The server's side of one WebSocket a mod opened. */
  export interface FakeServerSocket {
    readonly url: string;
    /** The protocols the mod offered. */
    readonly protocols: readonly string[];
    /** The protocol chosen: set it in the connect handler. */
    protocol: string;
    readonly open: boolean;
    /** Every message the mod sent on it. */
    readonly messages: NetMessage[];
    on(event: "message", fn: (message: NetMessage) => void): this;
    /** The mod closed it, or stopped (1001). */
    on(event: "close", fn: (code: number, reason: string) => void): this;
    /** A message to the mod (text or binary), heard at the next serial phase. Over 1 MiB, the socket closes (1009). */
    send(data: string | Uint8Array): this;
    close(code?: number, reason?: string): this;
  }

  export interface FakeRequest {
    readonly method: string;
    readonly url: string;
    /** The path, without the query. */
    readonly path: string;
    readonly query: string;
    /** Names in lower case. */
    readonly headers: { readonly [name: string]: string };
    readonly body: Uint8Array | null;
    readonly text: string | null;
  }

  export interface FakeResponse {
    /** 200 when left out; 301, 302, 303, 307 or 308 with a `location` header redirects (checked against the grant). */
    status?: number;
    headers?: { [name: string]: string };
    body?: string | Uint8Array | null;
  }

  /** A fake server at one origin. */
  export interface FakeServer {
    readonly origin: string;
    /** On the player's own network: only a mod with net.lan reaches it. */
    readonly local: boolean;
    readonly sockets: FakeServerSocket[];
    readonly requests: FakeRequest[];
    /** Each WebSocket a mod opens; returning false refuses the handshake. */
    on(event: "connect", fn: (socket: FakeServerSocket) => boolean | void): this;
    /** An HTTPS route (no route: 404). */
    route(method: string, path: string, handler: (request: FakeRequest) => FakeResponse | Promise<FakeResponse>): this;
  }

  /** The fake network: the servers a test scripts. Nothing reaches the real network. */
  export interface FakeNet {
    /** The server at an origin ("wss://echo.example.org"); { local: true } for one on the player's own network. */
    server(origin: string, options?: { local?: boolean }): FakeServer;
  }
  export interface FakeGameOptions {
    modDir?: string;
    manifest?: Manifest;
    /** The permissions granted (default: the manifest's, and "net:<origin>" for each origin of its "net"). */
    grant?: (Permission | `net:${string}`)[];
    strict?: boolean;
    dt?: number;
    echo?: boolean;
    /** The mod's stored data as an earlier game left it (`storageSnapshot()`): a restart. */
    storage?: StorageSnapshot;
    /** The content stage's fake RomFS: its file names (FakeRomfs's mals, tables, flags, actors, maps). */
    romfs?: Partial<Pick<FakeRomfs, "mals" | "tables" | "flags" | "actors" | "maps">>;
    /** longshot_options.ini's lines (key -> text), there from the start: the settings kept there read them. */
    optionsFile?: { [key: string]: string };
    /** mods.json's switches (id -> on) the game's mods start by; a mod with none takes its default. */
    switches?: { [id: string]: boolean };
    /** (addMod) the player has switched it off: it is there, never started, and a mod that needs it does not load. */
    off?: boolean;
    /** What longshot/time gameStarted() gives, Unix seconds. */
    gameStarted?: number;
    /** Claims another mod holds, as `{ camera: "other/mod" }` (spec 9.8). */
    claims?: { [claim: string]: string };
    /** The game can be paused by a mod (game.pause): true, as the game build Longshot knows; false for one without it. */
    pausable?: boolean;
    /** The game's HUD can be hidden by a mod (longshot/ui hideGameHud): true, as that build; false for one without it. */
    hudHidable?: boolean;
    /** The game runs game.textShown's filters (showText); false, as in the game today. */
    textShown?: boolean;
    /** Dev mode (the game started by `longshot mod run`, or a test run): what `dev.enabled()` says. Default false. */
    dev?: boolean;
  }

  /** What the game reads from the controller in a frame. */
  export interface PadRead {
    readonly connected: boolean;
    readonly buttons: PadButtons;
    readonly left: Stick;
    readonly right: Stick;
    /** The mods' transform (input.pad.transform) of what the sticks leave out, null with none: the native mouse
     *  camera's factors and the motion sensor's axes reversed. The sticks above are already transformed. */
    readonly transform: null | { readonly mouse: { readonly x: number; readonly y: number };
      readonly motion: { readonly x: boolean; readonly y: boolean; readonly z: boolean } };
  }

  /** The controller (longshot/input): what the player holds, and what the game reads after the mod. */
  export interface FakeInput {
    /** What the player holds from now on; a field left out is kept. */
    setPad(pad: { buttons?: Partial<Record<PadButton, boolean>>; left?: Partial<Stick>; right?: Partial<Stick>;
      connected?: boolean }): FakeGame;
    /** A key down or up, by a Keybind's names ("F6", "A", "Num1", "Space"): only the mod's actions see keys, while the game
     *  has the input; while a window of the mod's has it, a key the mod binds closes that window (and, held through the
     *  close, presses no action until let go). */
    holdKey(name: string): FakeGame;
    releaseKey(name: string): FakeGame;
    /** A key pressed and let go before the game's next frame reads it (the control bridge's presses, a quick tap): the
     *  mod's action is pressed once all the same, and while a window of the mod's has the input it closes it. */
    tapKey(name: string): FakeGame;
    /** The mouse moves before the next frame (a pointer capture's `moved`). */
    movePointer(dx: number, dy: number): FakeGame;
    /** What the game reads this frame: after the filters, the consumed buttons, the presses and the transforms. */
    readonly gameReads: PadRead;
    readonly presses: ReadonlyArray<{ readonly frame: number; readonly button: PadButton; readonly seconds: number }>;
    readonly rumbles: ReadonlyArray<{ readonly frame: number; readonly strength: number; readonly seconds: number }>;
  }

  /** The camera (longshot/camera). */
  export interface FakeCamera {
    /** The game's camera from now on, or null: none (the title screen, a load). */
    set(view: null | { position?: Vec3; target?: Vec3; fov?: number | null }): FakeGame;
    /** The view the game would draw: the override's while one is on; null with no camera. near is the override's near
     *  plane in metres (null: the game's, as with no override), drivesPlayerFacing whether the rig turns the game's camera
     *  with it (drivePlayerFacing), roll the override's roll in degrees (0: level), lens its lens as CameraLens gives one
     *  ({ zoom, x, y }, a tile's worked out; null: none). */
    readonly view: null | { readonly position: Vec3; readonly target: Vec3; readonly fov: number | null;
      readonly overridden: boolean; readonly near?: number | null; readonly drivesPlayerFacing?: boolean;
      readonly roll: number; readonly lens: null | { readonly zoom: number; readonly x: number; readonly y: number } };
    /** Nudges applied via `camera.nudge`, in order. */
    readonly nudges: readonly { readonly yaw: number; readonly pitch: number }[];
    /** Sets fake `camera.lookDelta()` telemetry fields for the next frames. */
    setLookDelta(delta: { mouseDx?: number; mouseDy?: number; stickActive?: boolean; freeCamera?: boolean; lastManualMs?: number }): FakeGame;
    /** Whether the game's camera turns by itself now, as its next update takes it: false from the frame after a mod's
     *  `camera.setAutoTurn(false)`, every mod's together. */
    readonly autoTurn: boolean;
    /** The camera of a lock-on now, as its next update takes it: "free" from the frame after a mod's
     *  `camera.setLockOnMode("free")`, every mod's together. */
    readonly lockOnMode: "game" | "free";
  }

  /** The game's memory (longshot/memory: the unsafe tier): parts a test maps, shared by the game's mods. */
  export interface FakeMemory {
    /** A part of the memory: zeroed (a size) or holding the bytes; kind "data" when left out ("system" is Longshot's own). */
    map(address: number, sizeOrBytes: number | ArrayLike<number>,
      options?: { kind?: "code" | "readOnly" | "data" | "heap" | "region" | "system" }): FakeMemory;
    /** The part at address goes (the game unmapped it): a write queued into it is dropped. */
    unmap(address: number): FakeMemory;
    /** Bytes the game writes, and what is there now (after the frame's writes). */
    poke(address: number, bytes: ArrayLike<number>): FakeMemory;
    peek(address: number, length: number): Uint8Array;
    /** Every write a mod made: after update, in the order of the calls. */
    readonly writes: ReadonlyArray<{ readonly frame: number; readonly mod: string; readonly address: number;
      readonly length: number }>;
  }

  /** The game's files as it is served them (longshot/romfs), and the names the content stage checks its declarations
   *  against (FakeGameOptions.romfs sets them before the start). */
  export interface FakeRomfs {
    /** A file the game is served: text (as UTF-8) or bytes; a `.zs` file's are what it decodes to (`romfs.load` with
     *  `zstd` gives them as they are). */
    add(path: string, data: string | ArrayLike<number>): FakeRomfs;
    remove(path: string): FakeRomfs;
    /** The text archives a content mod's texts go into ("Mals/USen.Product.100.sarc.zs"). */
    mals: string[];
    /** The actor tables by name (ActorInfo, GameActorInfo, PouchActorInfo): their files. */
    tables: { [table: string]: string };
    /** The flag list's file; null: the game has none. */
    flags: string | null;
    /** The actors with a pack, which a new actor may copy; null: every one. */
    actors: string[] | null;
    /** The map files placements may go into ("Banc/<map>/<map>_Child_Dynamic.bcett.byml.zs"); null: every one. */
    maps: string[] | null;
  }

  /** What the content stage made of the mod's content module (null before start(), and for a mod without one). */
  export interface FakeContent {
    /** Each new item's and actor's game name, by the mod's id for it. */
    readonly names: { readonly [id: string]: string };
    /** Every declaration, in order: its kind, the mod's id and its game name. */
    readonly results: readonly { readonly kind: string; readonly id: string; readonly name: string }[];
    readonly plan: unknown;
    /** The files the game would make, by path: a pack's spec (text) or a patch (ContentPatch). */
    readonly outputs: { readonly [path: string]: string | ContentPatch };
    /** What would not apply against the fake RomFS (an actor copied with no pack, a map the game does not have). */
    readonly problems: readonly string[];
    /** Why the content module failed (nothing added), or null. */
    readonly error: string | null;
  }

  /** A file the content stage makes: a pack's component (ops), a table's new rows, a text archive's texts, a map's
   *  placements and rails, the new flags, or one of the mod's own files (from). Fields by the file's kind (its path
   *  says it). */
  export interface ContentPatch {
    readonly description?: string;
    readonly target?: string;
    /** A component's changes; a patrolling actor's schedule (its new keys added, each with the game's type). */
    readonly ops?: readonly { readonly op: "set" | "add"; readonly path: string; readonly value: Value;
      readonly type?: string }[];
    readonly rows?: readonly { readonly op: "add"; readonly key: string; readonly from: string;
      readonly set?: { readonly [path: string]: Value } }[];
    /** A text archive's message file ("ActorMsg/PouchContent.msbt") and its labels' texts (with control tags, as
     *  content.text takes them); `create`: a message file of the mod's own (content.messages), made in the archive. */
    readonly file?: string;
    readonly create?: boolean;
    readonly texts?: readonly { readonly op: "set" | "remove"; readonly label: string; readonly text?: string }[];
    /** A new placement (content.place, or a place a schedule goes to: an add, with its value); a walker's
     *  (content.patrol, content.schedule: a set with `rail`, the rail the placement follows, or `link`, the place it
     *  is linked to, and no value). */
    readonly placements?: readonly { readonly op: "add" | "set"; readonly hash: string; readonly rail?: string;
      readonly link?: string; readonly value: {
      readonly Gyaml: string; readonly SRTHash: number; readonly Translate: readonly number[]; readonly Rotate?: readonly number[];
      readonly Scale?: readonly number[]; readonly ExtraCreateRadius?: number; readonly Dynamic?: { readonly [key: string]: Value };
      readonly Bakeable?: true } }[];
    /** A map's new rails (content.path): each the game's Guide rail through the path's points, a point's handles
     *  (Control0, Control1) left out at a corner and its lengths at an open path's ends. */
    readonly rails?: readonly { readonly op: "add"; readonly hash: string; readonly value: {
      readonly Gyaml: string; readonly Name: string; readonly IsClosed: boolean; readonly Points: readonly {
        readonly Gyaml: string; readonly Hash: string; readonly Translate: readonly number[];
        readonly Control0?: readonly number[]; readonly Control1?: readonly number[];
        readonly PrevDistance?: number; readonly NextDistance?: number;
        /** A stop: the way the walker stands (radians about x, y and z) and its wait in frames, with its animation. */
        readonly Rotate?: readonly number[];
        readonly Dynamic?: { readonly WaitFrame: number; readonly WaitASKeyName?: string;
          readonly IsAdjustPosAndDirToPoint?: boolean } }[] } }[];
    readonly flags?: readonly { readonly op: "add"; readonly name: string; readonly kind: string; readonly saved?: true }[];
    readonly from?: string;
    /** An animation file of the game's clips (content.animationFile): each clip, and its name in the file. */
    readonly clips?: readonly { readonly game: string; readonly clip: string; readonly name: string;
      readonly rootScale: readonly number[] }[];
  }

  /** An actor as a test places it in the fake game (setActor): what the game's tree would hold. */
  export interface FakeActorSpec {
    /** Its life parameters' name ("Pot", "NpcCommon"); left empty, its file's, as the game's without a life component. */
    type?: string;
    /** Its actor file's name ("Obj_Pot_A_01"): what `ActorInfo.file` gives. */
    file?: string;
    life?: number | null;
    maxLife?: number | null;
    position?: Vec3 | null;
    movable?: boolean;
    /** It has a body the game moves (setVelocity takes). */
    body?: boolean;
    rotation?: Rotation | null;
    scale?: Vec3 | null;
    velocity?: Vec3 | null;
    onGround?: boolean | null;
    /** null: no model (setVisible answers false). */
    visible?: boolean | null;
    /** A LiftState, or null when it cannot be lifted; a change fires lifted, thrown or dropped at the next poll. */
    lift?: LiftState | null;
    /** What `thrown` carries. */
    thrownVelocity?: Vec3 | null;
    /** The key of the actor its liftable's link names (who lifted it), as `lifted`, `thrown` and `dropped` carry it as `lifter`; null for none. */
    lifter?: string | null;
    /** The key of the actor it has in its sights (`info().target`); null for none. */
    target?: string | null;
    /** What its behaviour does now (`info().behaviour`): a test's own word (the game names its own); null for none. */
    behaviour?: string | null;
    /** It can be lit (actors.light), as a bomb. */
    shootable?: boolean;
    /** The game's own number for it (each new actor has its own), a whole number from 0 to 4294967295 (any other
     *  value is an error): another number puts another actor in its memory, as when the game makes one where one was
     *  deleted (the same key and the same entry in `actors.list()`); 0, one whose number cannot be read. */
    serial?: number;
  }

  /** A write to an actor the game made (at the actor's next update): its key and the fields written. */
  export interface ActorWriteRecord {
    readonly key: string;
    readonly life?: number;
    readonly damage?: number;
    readonly position?: Vec3;
    readonly rotation?: Rotation;
    readonly velocity?: Vec3;
    readonly visible?: boolean;
    /** One of the actor's sound events played (actors.playSound): its key. */
    readonly sound?: string;
  }

  /** A grant in the game's queue (items.grant): queued, given in play, or kept by a save. */
  export interface GrantRecord {
    readonly item: string;
    readonly count: number;
    readonly key: string | null;
    readonly state: "queued" | "given" | "saved";
    /** The save slot it belongs to (given only while that slot's playthrough is played); null for none yet. */
    readonly slot: number | null;
  }

  /** A live screen effect as the renderer would draw it (longshot/gfx). */
  export interface FakeEffect {
    readonly id: number;
    readonly shader: string;
    readonly at: string;
    /** Each param's numbers by name (a float as a list of one). */
    readonly params: { readonly [name: string]: readonly number[] };
    readonly enabled: boolean;
    readonly state: "waiting" | "running" | "stopped" | "unsupported";
    readonly reason: string | null;
    readonly gpuMs: number | null;
    /** An output effect's (`at: "output"`, gfx.outputEffect): its passes in order (`shader` and `params` above are
     *  its first pass's), whether it takes nits in HDR, its order, and when it is drawn by the frame's world. */
    readonly passes?: readonly FakeOutputPass[];
    readonly hdr?: boolean;
    readonly nitsFormat?: "rgba16f" | "rgba32f";
    readonly order?: number;
    readonly when?: "always" | "world" | "noWorld";
    /** Its before/after line (Effect.setSplit), a share of the width; null: none. */
    readonly split?: number | null;
  }

  /** One pass of an output effect as the renderer would draw it. */
  export interface FakeOutputPass {
    readonly shader: string;
    /** Its image's size as the mod gave it (`{ scale }`, `{ lines, maxScale? }`), null for the output's. */
    readonly size: { readonly scale: number } | { readonly lines: number; readonly maxScale?: number } | null;
    readonly format: "rgba16f" | "rgba8" | "rgba32f";
    /** What it samples at each binding. */
    readonly inputs: readonly { readonly from: "previous" | "picture" | number; readonly filter: "linear" | "nearest"; readonly edge: "clamp" | "black" }[];
    readonly params: { readonly [name: string]: readonly number[] };
    /** The params of its shader the renderer fills itself (`OutputSize`, `hdr`...). */
    readonly fills: readonly string[];
  }

  /** A world shape as the mod set it (gfx.world). */
  export interface FakeWorldShape {
    readonly id: number;
    readonly kind: "line" | "box" | "circle" | "billboard" | "model";
    readonly a: Vec3;
    readonly b: Vec3 | null;
    readonly radius: number | null;
    /** RGBA packed in a number (0xff5040ff). */
    readonly color: number;
    readonly width: number;
    readonly occlude: "hide" | "fade" | "none";
    readonly maxDistance: number;
    readonly fade: number | null;
    readonly image: string | null;
    readonly text: string | null;
    readonly background: number | null;
    readonly size: number;
    readonly pixels: number | null;
    readonly visible: boolean;
    /** The actor it follows, or null. */
    readonly follow: { readonly id: number; readonly generation: number } | null;
  }

  /** A primitive the host would hand the renderer this frame (a box is its 12 edges, a circle its 48). */
  export interface FakeWorldItem {
    readonly kind: "line" | "quad" | "text";
    readonly a: Vec3;
    readonly b?: Vec3;
    readonly color: number;
    readonly size: number;
    readonly occlude: "hide" | "fade" | "none";
    readonly maxDistance: number;
    readonly fade: number;
    readonly text?: string | null;
    readonly image?: string | null;
    readonly background?: number | null;
    readonly pixels?: boolean;
    /** The shape it came from. */
    readonly shape: number;
  }

  /** The mod's screen effects and world shapes. */
  export interface FakeGfx {
    /** The live effects, in the order the renderer runs them. */
    readonly effects: readonly FakeEffect[];
    /** The renderer reports an effect's state (what effect.info() then says). */
    report(effect: FakeEffect, report?: { state?: FakeEffect["state"]; reason?: string | null; gpuMs?: number | null }): this;
    /** The renderer's state gfx.renderer() answers from now (each left out keeps its value; nativeHdr implies hdr). */
    setRenderer(state: { tier?: number | null; hdr?: boolean; nativeHdr?: boolean; menuOpen?: boolean }): this;
    /** The ReShade before/after line the renderer was last given by gfx.setReShadeSplit (null: none). */
    readonly reshadeSplit: number | null;
    /** The program hooks' scaled words (gfx.programs.scaleConstant) as the renderer was last given them, every mod's. */
    readonly constants: { owner: string; program: string; buffer: number; word: number; factor: number; reciprocal: boolean }[];
    /** The coat (gfx.coat) as the renderer was last given it: how much lies now, faded, and its colour, linear. */
    readonly coat: { readonly amount: number; readonly color: readonly [number, number, number] };
    /** How much of each of the game's own screen effects is left (gfx.setPost), 0 (none) to 1 (the game's own): every
     *  mod's handles together, as the game would draw them. The player's Depth of field Off is not in it. */
    readonly post: {
      readonly vignette: number;
      readonly depthBlur: number;
      readonly edgeBlur: number;
      readonly defeatFilter: number;
    };
    /** What the effect's handle's info() answers now. */
    info(id: number): { at: string; enabled: boolean; state: FakeEffect["state"]; reason: string | null; gpuMs: number | null };
    readonly world: {
      readonly shapes: readonly FakeWorldShape[];
      items(): FakeWorldItem[];
    };
  }

  /** The mod's own sites (longshot/hooks): its sites.toml, each site built unless notBuilt() says. */
  export interface FakeSites {
    /** The build did not take it (not found in this build): every site of the mod is then left out, as in the game. */
    notBuilt(name: string, why?: string): FakeSites;
    /** A row naming one of the game's sites (`site = "..."`) takes that site's definition from the Longshot checkout's
     *  host/game/sites.toml; without a checkout, a test gives it here (before the first frame). */
    define(engine: string, def: { thread: "serial" | "worker"; shape: "event" | "filter" | "data"; at?: string;
      canReturn?: boolean; args?: string[] }): FakeSites;
    /** The game reaches the site: the site's rules run now and may change its arguments, which come back when they
     *  did (else null); its listeners, serial or worker, are told at the next frame (the fake game has no in-place
     *  visit, so a filter neither answers nor changes the arguments of this hit; `options.answer` is not used yet).
     *  `answer` is the rules' when one answered, else what the game's code would do (true at an `allow` site, its
     *  branch left to the game's own test). `off` when the site is off (nothing listens and no rule is there) or the
     *  build left it out: the hook is not in the game's code, so `answer` means nothing (the game's own test decides at
     *  an `allow`). */
    reach(name: string, args?: { [arg: string]: number | bigint | boolean }, options?: { answer?: boolean }): {
      answer: boolean; args: { [arg: string]: number | bigint | boolean } | null; off?: true };
    /** What hooks.setValue set for a data rule site (0: off). */
    value(name: string): number;
    /** What the calls of a function of the mod's (`[[function]]`) give back from now on: each of its `returns` by name
     *  (0 or false when left out), and for a pointer argument given as an array, the bytes the function leaves there
     *  (no more than the array holds: a longer answer, or one for a pointer given as an address, is not written, and
     *  the log says so). After the first frame. */
    answer(name: string, results: { [name: string]: number | string | boolean | number[] }): FakeSites;
    /** The arguments of each call of the function made so far, by name (a pointer's address). A call is made at the
     *  serial point of the frame hooks.call was called in. After the first frame. */
    calls(name: string): { [arg: string]: number | string | boolean }[];
    /** Worker visits past the 256 a frame told: dropped. */
    readonly dropped: number;
  }

  /** A value between a script and native code: JSON's plain data without objects. */
  export type NativeValue = null | boolean | number | string | ReadonlyArray<NativeValue>;

  /** Native source mods (longshot/native): the functions of the mod's C (or a dependency's), stood in for by a test. */
  export interface FakeNative {
    /** The native function `name` (the mod's own, or "<owner>/<name>:<fn>" for a dependency's) is fn from now on. */
    register(name: string, fn: (...args: NativeValue[]) => NativeValue | void): FakeNative;
    /** The native mod (this one by default) turned off in the game: its functions are not called. */
    off(mod?: string): FakeNative;
    /** Every call made, in order (result undefined when it failed). */
    readonly calls: ReadonlyArray<{ mod: string; name: string; args: NativeValue[]; result: NativeValue | undefined }>;
  }

  /** The mod's sounds (longshot/audio): nothing is heard, every play is recorded and a voice lasts its sound's length. */
  /** A fake program's end of a longshot/ipc connection. */
  export interface FakeIpcConnection {
    readonly endpoint: string;
    /** Every piece the mod sent, in order. */
    readonly received: readonly Uint8Array[];
    /** True once either side closed it. */
    readonly closed: boolean;
    /** The bytes the mod sent, joined. */
    bytes(): Uint8Array;
    /** fn(bytes) for each piece the mod sends; fn() when the mod closes it. */
    on(event: "data", fn: (bytes: Uint8Array) => void): this;
    on(event: "close", fn: () => void): this;
    /** Bytes to the mod: its data event, at the next together step. false once closed. */
    send(bytes: Uint8Array | ArrayLike<number>): boolean;
    /** The program ends it: the mod's closed fires with error null. */
    close(): void;
  }

  /** longshot/ipc's fake programs: nothing reaches a real socket or pipe. An endpoint is the text the mod connects to,
   *  its variable left as it is ("unix:$XDG_RUNTIME_DIR/app-ipc-0"). */
  export interface FakeIpc {
    /** A program listening at the endpoint: onConnect for each connection. close() stops listening. */
    listen(endpoint: string, onConnect?: (conn: FakeIpcConnection) => void): { close(): void };
    /** A variable not set: its endpoints close "unavailable". */
    unset(variable: "$XDG_RUNTIME_DIR" | "$TMPDIR" | "$HOME"): this;
    /** The game's pid, what longshot/ipc's `pid` gives (4242 in the fake game): set before the mod starts. */
    pid: number;
    /** Which of unix: and pipe: the system has ("linux", the default, or "windows"); the other closes "unavailable". */
    platform: "linux" | "windows";
    /** Every endpoint a mod asked for, in order. */
    readonly attempts: readonly { frame: number; mod: string; endpoint: string }[];
    /** The connections open now at an endpoint. */
    connections(endpoint: string): FakeIpcConnection[];
  }

  export interface FakeAudio {
    /** Every voice the mod started, in order. `at` is a playAt's or moveTo's point, `actor` a playOn's actor (its setActor key). */
    readonly plays: ReadonlyArray<{ readonly frame: number; readonly sound: string; readonly volume: number;
      readonly pan: number; readonly pitch: number; readonly loop: boolean; readonly at: Vec3 | null;
      readonly actor: string | null }>;
    /** The voices playing now (or waiting for their sound to load). A placed voice's gain and side come from the camera. */
    readonly voices: ReadonlyArray<{ readonly sound: string | null; readonly volume: number; readonly pan: number;
      readonly pitch: number; readonly loop: boolean; readonly gain: number; readonly side: number; readonly waiting: boolean }>;
    /** The mod's sounds that are not released. A file is decoded at the end of the frame it was loaded in. */
    readonly sounds: ReadonlyArray<{ readonly path: string; readonly state: "loading" | "ready" | "failed";
      readonly duration: number | null; readonly failure: string }>;
    /** The mod's Sound volume, its row in the Mods tab: 0 to 100 in steps of 5 (100 until set). */
    setSoundVolume(percent: number): FakeGame;
    /** That volume as the gain its voices get (squared: 50% is 0.25). */
    readonly soundGain: number;
    /** The controller speaker's route (audio.routeToPad, every mod's) that has the game's sound `asset` of the archive
     *  `archive`, as the host asks when it reads the player's sound archives; null for none. */
    padRouteOf(archive: string, asset: string): { readonly mod: string; readonly mode: "tv" | "pad" | "both";
      readonly rumble: number } | null;
  }

  /** What the disk holds for the mod: its global and profile data, and each slot's committed data. */
  export interface StorageSnapshot {
    readonly global: object;
    readonly profile: object;
    readonly slots: { readonly [slot: string]: object };
    /** The declared settings' values, in a store of their own (its own global, profile and slots). */
    readonly settings?: { readonly global: object; readonly profile: object; readonly slots: { readonly [slot: string]: object } };
  }

  /** A node of UI's trees as the fake game's UI thread holds it (game.ui.tree(), nodes(), find()). */
  export interface UiTreeNode {
    readonly id: number;
    /** Its primitive: "Box", "Text", "Pressable", "Tabs", "Slot", ... */
    readonly kind: string;
    /** A Text's. */
    readonly text?: string;
    /** A TextInput's or a Keybind's text; a Slider's, a Choice's or a Compare's number. */
    readonly value?: string | number;
    /** What a test finds a control by, those given: focusKey, label, help, title, options (a Choice's, a Tabs' titles),
     *  selected (a Tabs' or a List's index; a Pressable's true), disabled, name (a Slot's), of (a ModPage's). */
    readonly props?: Readonly<Record<string, unknown>>;
    readonly children?: readonly UiTreeNode[];
    /** nodes() and find(): its mod's serial, its root's id, its root's surface and its parent's id (0 at the root). */
    readonly mod?: number;
    readonly root?: number;
    readonly surface?: string;
    readonly parent?: number;
  }
  /** A query: a Text's exact text, a RegExp of it, or a node's kind, its text (all of it under it) and props. */
  export type UiQuery = string | RegExp | { kind?: string; text?: string | RegExp; focusKey?: string; label?: string;
    title?: string; name?: string; of?: string; props?: Record<string, unknown> };
  /** A target: a node, its id, or a text shown (the control it is in). */
  export type UiTarget = UiTreeNode | number | string;
  /** longshot/ui as the game runs it, headless: UI's own layout, text and drawing (docs/modding/ui.md, "Testing
   *  it"). The UI shows from the end of the first frame; what the player does reaches the mod at its next frame. */
  /** A map screen up, as the game placed it this frame: its visible area (target px), its fade, and whether the
   *  built-in map cursor takes the pointer over it. `round` is always false (no map is round), kept for the tests that
   *  read it. */
  export interface UiMapView {
    clip: { x: number; y: number; width: number; height: number }; round: boolean; alpha: number; cursor: boolean;
  }
  /** Where a MapAnchor or a MapSide is drawn, target px. */
  export interface UiMapBox {
    x: number; y: number; width: number; height: number;
  }
  export interface UiWindow {
    mod: number; root: number; title: string; open: boolean; focused: boolean;
    x: number; y: number; width: number; height: number;
  }
  /** A Canvas's command (op, then its own fields: x y w h, x1 y1 x2 y2, r, points, text, src...). */
  export type UiDraw = { op: "rect" | "line" | "circle" | "path" | "text" | "image" | "clip" | "unclip";
    [field: string]: unknown };
  export interface FakeUi {
    /** Every mod's mounted roots. HUD roots also report hideWithGame and, when selected, underGameHud. */
    tree(): { mod: number; modId: string; root: number; surface: string; closed: boolean; node: UiTreeNode;
      hideWithGame?: boolean; underGameHud?: boolean }[];
    nodes(surface?: string): UiTreeNode[];
    findAll(query: UiQuery, options?: { within?: UiTreeNode }): UiTreeNode[];
    /** Exactly one node that matches, or it throws. */
    find(query: UiQuery, options?: { within?: UiTreeNode }): UiTreeNode;
    query(query: UiQuery, options?: { within?: UiTreeNode }): UiTreeNode | null;
    /** The text under a node, or of every root shown, joined by spaces. */
    text(of?: UiTreeNode): string;
    /** Its box as laid out: virtual px of the 1920 x 1080 screen. */
    layout(target: UiTarget): { x: number; y: number; width: number; height: number };
    /** The pointer pressed and let go over it. */
    press(target: UiTarget): void;
    click(target: UiTarget): void;
    /** The pointer's left button pressed over it and held, the frames presenting it held, until up(): a click the mod
     *  draws between. */
    down(target: UiTarget): void;
    /** The left button held since down() let go where it went down. */
    up(): void;
    /** A control given a value by the player at once: a Slider's or a Choice's number, a Tabs' tab, a List's row, a
     *  TextInput's text, a Keybind's key. */
    change(target: UiTarget, value: number | string): void;
    /** The player confirms a control at once (a Pressable pressed, wherever it is scrolled to). */
    activate(target: UiTarget): void;
    /** A TextInput's text given and submitted (its Enter). */
    submit(target: UiTarget, text: string): void;
    /** Delete on a control: its default asked for. */
    reset(target: UiTarget): void;
    /** The page the Insert menu hosts (its body, the menu's input): a mod's settings or debug page; null: none. A
     *  settings page is in the menu's card; window: the game's window it is in (1920 x 1080 when left out). */
    host(mod: string | null, surface?: "settings" | "debug", window?: { width: number; height: number }): void;
    /** The Insert menu round the hosted settings page: whether it is compact (nav("compact") toggles it), its density,
     *  and where its parts are, the window's pixels: its card, its help card, its banner and the tabs' room in it, and
     *  its controller bar. */
    menu(): { compact: boolean; density: number }
      & Record<"card" | "help" | "banner" | "tabs" | "hints", { x: number; y: number; width: number; height: number }>;
    /** How a node is drawn now: its text's colour, its background, its text's size and weight, its opacity, its move
     *  and scale, each as its animation has it at this frame (the fake game's UI clock is its frames' dt); leaving:
     *  a root gone (or a node of it) that plays its exit. */
    look(target: UiTarget): { color: number[]; background: number[]; fontSize: number; fontWeight: number;
      opacity: number; translate: [number, number]; scale: number; rotate: number; leaving: boolean };
    /** A colour ("#rrggbb", "#rrggbbaa", "$token") as the theme draws it (linear light, premultiplied): what look's are. */
    color(text: string): number[];
    nav(dir: "up" | "down" | "left" | "right" | "confirm" | "back" | "tabPrev" | "tabNext" | "reset" | "compact"): void;
    type(text: string): void;
    /** A key pressed: a Windows virtual-key code; `ctrl`: with Ctrl held. */
    key(vk: number, held?: { ctrl?: boolean }): void;
    /** The player moves the item `target` is in to place `to` (from 0) of its list (a Box with onReorder, the kit's
     *  ReorderList), as a grab and a drop do, drawn or not. */
    reorder(target: UiTarget, to: number): void;
    /** The player presses the left button on `target`'s middle (a list's handle), drags to `onto`'s and lets go. */
    drag(target: UiTarget, onto: UiTarget): void;
    /** The window (or hosted page) with the focus, its focused control, and the focusEnter row entered with Confirm that
     *  it is in, by their ids. */
    focused(): { window: number | null; control: number | null; pointer: boolean; entered: number | null };
    /** The controls the focus reaches by Up, Down, Left and Right from where it is, as the player's keys and pad move it
     *  (Left and Right are not tried on a Slider, a Choice, a Compare or a Tabs: they change it; nothing is pressed, and a
     *  focusEnter row is entered and left as they do): every
     *  enabled Pressable, Choice, Slider, Compare, TextInput, Keybind, List and Tabs of the roots shown (a surface's
     *  alone, when given; focusKeyOnly: those with a focusKey), reached or missed. Synchronous: no frame passes. */
    reachable(options?: { surface?: string; focusKeyOnly?: boolean; maxSteps?: number }):
      { reached: UiTreeNode[]; missed: UiTreeNode[] };
    /** The pointer moved onto a node's middle (null: off every window). */
    hover(target: UiTarget | null): void;
    /** The player turns the mouse wheel over target's middle (the pointer moved there now), or where the pointer is
     *  (null or left out: where the last hover, press, click or drag left it; it throws when that is off the picture).
     *  notches: down (1 when left out; up negative; a number, not 0, at most 100 either way). The UI gets it with the
     *  next frame's present, as the game's does, so step a frame before reading scroll(): it scrolls the Scroll or
     *  List under that place. A whole number is a mouse's notches: each flings it, gliding about 100 virtual px over
     *  the frames after. A fraction is the fake game's alone (the game's renderer gives the UI whole notches): a
     *  touchpad's move, 40 virtual px a unit at once, then a glide reckoned over the frame's dt; its fraction more than
     *  0.001 as the UI gets it, in f32 (the UI takes less as whole notches). Turned again before that frame: at
     *  another place it throws; at the same place the two add up, and their sum is held to the same cutoff (1.5 then
     *  1.5005 throws: 3.0005 is no touchpad move the UI can tell). */
    wheel(target?: UiTarget | null, notches?: number): void;
    /** The hints the page gives the host's controller bar now (its nodes' `hints`, the focused control's nearest). */
    hints(): { action: string; label: string; keyName: string | null }[];
    /** The row the focus lights now (the keys' and the pad's mode: the focused control's labelled row, label and
     *  control together), by its id, or null (the pointer's mode, or a control in no row). */
    litRow(): number | null;
    /** The control under the pointer (its hover state), by its id, or null. */
    hovered(): number | null;
    /** What the help card beside the menu shows: the focused control's label and help, or, while the pointer is the last
     *  input, those of the row under it. */
    help(): { label: string | null; help: string | null };
    /** The Choice open as a dropdown (a click, or Confirm on it): its id, its list's box and row height (target px)
     *  and its cursor's row (Up and Down move it, the pointer over a row puts it there), or null. */
    dropdown(): {
      control: number; x: number; y: number; width: number; height: number; row: number; cursor: number;
    } | null;
    /** The player clicks the open dropdown's option by its index. */
    pick(index: number): void;
    /** A Scroll's or List's offset now and where it eases to, virtual px. */
    scroll(target: UiTarget): { offset: number; target: number };
    /** The player's Menu theme from the next present: 0 Modern dark, 1 Classic, 2 Modern blue, then 3 on the tested
     *  mod's own themes, in its manifest's order. */
    theme(n: number): void;
    /** The picture as the reference renderer draws it: a PNG's bytes. */
    snapshot(): Uint8Array;
    /** The windows open, back to front (target px; title as the mod gave it). */
    windows(): UiWindow[];
    /** Each World root and where the game's host placed it this frame (x, y target px; point its world point). */
    worlds(): { mod: number; root: UiTreeNode; visible: boolean; x: number; y: number; fx: number; fy: number;
      depth: number; alpha: number; point: { x: number; y: number; z: number } | null }[];
    /** The map screens up (clip target px; null while down) and each map root (mount(el, { surface: "map" })): the map
     *  it shows on now (null: hidden), its MapAnchors shown, each at its spot's point with the box it is drawn in (one
     *  not listed is hidden: off the map, another page or floor), and its MapSides drawn with theirs (all target px). */
    maps(): {
      pause: UiMapView | null; minimap: UiMapView | null;
      roots: { mod: number; root: UiTreeNode; on: "pause" | "minimap" | null;
        anchors: { node: number; x: number; y: number; box: UiMapBox | null }[];
        sides: { node: number; box: UiMapBox }[] }[];
    };
    /** A window by its title, open or closed by the player; null none. */
    window(title: string): UiWindow | null;
    /** The player presses its close box. A window with titleBar false has none (an error): focus it and nav("back"),
     *  or press the mod's own Close control. For a debug page, use
     *  `const page = game.ui.debugPage(); if (page?.open) game.ui.close(page);`. */
    close(window: UiWindow | string | { mod: number; root: UiTreeNode }): void;
    /** The player drags its title bar by dx, dy target px. A window with titleBar false has none (an error): the
     *  player cannot move it; its place is its x, y or dock. */
    move(window: UiWindow | string, dx: number, dy: number): void;
    /** The player drags its resize grip by dx, dy target px. Only a resizable window, not fullscreen and not popped
     *  out, has one (an error otherwise). */
    resize(window: UiWindow | string, dx: number, dy: number): void;
    /** The player clicks where no window is: the input back to the game, the windows left open. */
    clickOutside(): void;
    /** A Canvas's draw list as the game draws it (the only Canvas shown when none is given), colours as color(). */
    canvas(target?: UiTarget): UiDraw[];
    /** An image as the game has it (the only Image shown when none is given, or a src). */
    image(target?: UiTarget): { src: string; state: "ready" | "failed" | "loading"; width?: number; height?: number;
      bytes?: number; why?: string };
    /** The debug page mounted: its root, title, and whether it is open (hosted). The one open, whichever mod's; with
     *  none open, the first mounted, by mod. Null with none mounted. */
    debugPage(): { mod: number; root: UiTreeNode; title: string; open: boolean } | null;
    /** How the Mods tab shows the settings page the mod has mounted: "headed" (under its "Its page" heading) or "bare"
     *  (mounted with `title: ""`, its own Sections the headings); null none, or its permission taken back. */
    settingsPage(): "headed" | "bare" | null;
    /** The player opens a mod's debug page (this one's by default), as its key does. closeDebug() closes it. So does
     *  its close box (close() on what debugPage() gives), and nav("back") when the page passes Back on to its host, as
     *  Esc in the game: with a dropdown open Back closes the dropdown, and an enabled control of the page with the
     *  focus key "@back" or "@no" is pressed in its place. */
    openDebug(mod?: string): void;
    closeDebug(): void;
    /** The batches the mod's UI committed so far, and the last one's changes ([op, id], ["text", id, text]). */
    readonly commits: number;
    /** Whether the mod's UI has components left to render (a flush renders a slice of them; under the fake game a fixed
     *  count, the same on every PC): a page is drawn whole once this is false and a frame commits nothing. */
    readonly pending: boolean;
    readonly lastBatch: unknown[][] | null;
  }

  export type StorageScope = "global" | "profile" | "save";

  export class FakeGame {
    constructor(options?: FakeGameOptions);
    /** The mod's folder, and the manifest the game was made with: what a second, lenient game for the same mod takes. */
    readonly modDir: string;
    readonly manifest: Manifest;
    readonly frame: number;
    /** The game's seconds since its start: each frame's dt added in the fake game (1/60 a frame unless frames() gives a
     *  dt), the wall clock in the real game. */
    readonly time: number;
    readonly logs: LogLine[];
    /** The game's own log, the host's: what Longshot says of the mods (a mod's dropped lines, say), as the player's log
     *  file has it. */
    readonly hostLogs: LogLine[];
    readonly faults: Fault[];
    readonly writes: WriteRecord[];
    readonly started: boolean;
    readonly stopped: boolean;
    /** longshot/ui as the game runs it: UI's trees, layout and picture, and the player's side. */
    readonly ui: FakeUi;
    /** The menus' languages and the pause menu's buttons; for the system mods that draw it, the Insert menu as the
     *  renderer hosts it. */
    readonly menu: FakeMenu;
    /** The map screens (longshot/map): the pages a test opens, the mods' markers as the game draws them, the cursor,
     *  Navi's lines. */
    readonly map: FakeMap;
    /** The controller and the camera. */
    readonly input: FakeInput;
    readonly camera: FakeCamera;
    /** The unsafe tier: the game's memory and files, and the mod's own sites. */
    readonly memory: FakeMemory;
    readonly romfs: FakeRomfs;
    /** The numbers the mods gave Longshot (`player.provideStat`), as it uses them: the last given; null while none. */
    readonly stats: { readonly heartContainers: number | null };
    readonly sites: FakeSites;
    readonly native: FakeNative;
    /** The mod's sounds (longshot/audio). */
    readonly audio: FakeAudio;
    /** What longshot/time gameStarted() gives: Unix seconds (options.gameStarted; 1700000000 by default). */
    gameStarted: number;
    /** Claims and their holders: another mod's (claimHeldBy, claimSharedBy, options.claims), and this mod's while it
     *  holds one; a shared claim by its first holder. */
    readonly claims: { readonly [claim: string]: string };
    /** The mod holds the game still (game.pause), or hides its HUD (hideGameHud). */
    readonly paused: boolean;
    readonly hudHidden: boolean;
    /** The marks the game's marker reader takes now (longshot/mods' registry `markers`): the running mods' entries on
     *  the map Link is in or on every map. An entry the reader refuses (a key it does not know, a label past 64 UTF-8
     *  bytes) is not there, though the registry holds it. The world layer then draws the first 256 of them, each only
     *  within 150 m of the camera: one here may still not be on screen. */
    readonly markers: readonly { readonly x: number; readonly y: number; readonly z: number;
      readonly map: string | null; readonly label: string | null }[];
    /** What the game reads every frame for the running mods now: `flags`, how many flags (flagChanged's and
     *  flagsChanged's, all mods together); `items`, whether it compares the save's places (the items' watch, on while a
     *  running mod listens to items.checked, checksReset or granted, or holds items.grant). What a mod costs the game's
     *  frame while it only waits. */
    readonly watched: { readonly flags: number; readonly items: boolean };
    /** The command the action ring shows for a mod (longshot/ui showActionPrompt): its Switch button and its command,
     *  null while none is held (the newest prompt held, of all mods, is the one shown). */
    readonly actionPrompt: { readonly button: "A" | "B" | "X" | "Y"; readonly command: string } | null;
    /** The game's lock-on cursor (its four arrows and its 2D screen) hidden for a mod: longshot/ui's
     *  setHudVisibility("lockOn", false), the newest request of all mods' a hide. */
    readonly lockOnHidden: boolean;
    /** game.pause and hideGameHud there (the default) or not (false: a game build without them). */
    allowPause(on?: boolean): this;
    allowHideHud(on?: boolean): this;
    /** The action ring takes a mod's prompt (showActionPrompt) there (the default) or not (false: a game build without
     *  the ring's sites, where showActionPrompt throws NotAvailableError). */
    allowActionPrompt(on?: boolean): this;
    /** The lock-on cursor can be hidden (setHudVisibility("lockOn", ...)) there (the default) or not (false: a game
     *  build without its two sites, where has("ui.hud.lockOn") is false and the call throws NotAvailableError). */
    allowHideLockOn(on?: boolean): this;
    /** Change the native pause state without building or destroying a menu. game.paused observes it on the next
     *  frame. After menu.openPause(), use false then true with a frame between to simulate a cached screen
     *  closing and reopening. state().mode is the test's to set (setState). */
    setGamePaused(on?: boolean): this;
    /** The game shows or hides its own HUD (a cutscene's): HUD roots mounted with hideWithGame (the default) are hidden
     *  while it is hidden (ui.hud() leaves them out). */
    setGameHudShown(on?: boolean): this;
    /** The content stage's result (the mod's content module), after start(); null without one. */
    readonly content: FakeContent | null;
    /** The mod's screen effects and world shapes. */
    readonly gfx: FakeGfx;
    /** The save slot the playthrough is in (what storage.save.slot() answers a script), or null on the title screen. */
    readonly saveSlot: number | null;
    /** What a shop's offer of `item` asks now (`price` the offer's own, 0 by default), by the prices of the last frame's
     *  table: the best match (a shopkeeper's over an item's over a map's), else `price`. */
    priceFor(item: string, where?: { map?: string | null; giver?: string | null }, price?: number): number;
    /** The amount the scale rules make of `value` now: a pickup's heal ("heals"), a fall's damage ("falls") or a rupee
     *  gain ("rupees", of `reason`). */
    scaleFor(kind: "heals" | "falls" | "rupees", value: number, where?: { reason?: string | null }): number;
    /** What an empty bottle the game would fill with `content` is filled with now (rules.bottles), else `content`. */
    bottleFor(content: string): string;
    /** The effect the game plays where its effect links play `name` now, by the particle rules of the last frame
     *  (gfx.particles): the rule's effect, `""` (an empty name: nothing played) where one hides it, else `name`. In the real game,
     *  play where the effect shows (a sword hitting an enemy, for `"RctHit_*"`). */
    particleName(name: string): string;
    /** How many an event's give of `item` gives now (`count` the event's own, 1 by default): the best gift's
     *  `give.count` when it has one, else `count`. */
    giftCountFor(item: string, where?: { map?: string | null; giver?: string | null }, count?: number): number;
    /** The mod's grants (items.grant) as the game's queue keeps them. */
    readonly grants: readonly GrantRecord[];
    /** The game's pickup windows shown (a grant's `show`), oldest first; `frame` is the fake game's frame. */
    readonly pickUpWindows: readonly { item: string; frame: number }[];
    /** Confirm a Quick Select Items choice. Null selects native equipment. */
    selectUsable(item: string | null, options?: { cancel?: boolean }): this;
    /** Count and selection supplied by the item, or null if it is unregistered. */
    usableDisplay(item: string): {count: number; selected: boolean} | null;
    /** An actor in the game's tree (a key of the test's): spawned at the next frame's poll, changed fields after. */
    setActor(key: string, actor?: FakeActorSpec): this;
    /** The actor is gone from the game: the next frame's poll reports it removed. */
    removeActor(key: string): this;
    /** What Link is locked on to with Z-targeting (`player.target()`): an actor's key, or null for nothing. In the real
     *  game, hold the target button on it instead (`game.hold("zl", frames)`). */
    setTarget(key: string | null): this;
    /** One frame of the game's lock-on pick with the target button held (`player.target()` after), its candidates these
     *  actors' keys in its own order: it takes the first, or the mods' preferred target (`player.preferTarget`) when
     *  that is one of them; nothing while a block stands (`player.blockLockOn`). Null, the lock-on left as it is, while
     *  Link is absent or the game is paused (the game's attention system does not run then). The key locked on to, or
     *  null. Call it again for each frame the button stays held: the game picks again every frame, so a held lock-on
     *  moves to a target preferred since when it is among the keys. In the real game, the game chooses the candidates
     *  (those near Link and in front of him; once he is locked on, fewer: what is in front of him) and the button locks
     *  on. */
    lockOn(keys: readonly string[]): string | null;
    /** What Navi attends to (`player.attention()`): an actor's key and the game's kind for it (1 unless given: 1 a
     *  Kokiri, 2 a sign, 3 an enemy in the real game), or null for nothing. In the real game, walk Link near it instead. */
    setAttention(key: string | null, kind?: number): this;
    /** A hit, as the game deals it where it writes a life, with the rules it was last given: "Player" (Link, the default)
     *  or an actor's key; `source` the actor's key that hit and `owner` the one that threw it (the life's attacker, as
     *  the game records it), `damageType` what it was dealt with (a DamageType: "smallWeapon", "slingshotBullet").
     *  The life written and the hit it was. */
    damage(hit: { target?: string; hit: number; sourceKind?: "player" | "other" | null; source?: string | null;
      owner?: string | null; damageType?: string | null }): { life: number; hit: number };
    /** A blocked hit, as the game hands it to the actor that blocked: "Player" (Link, the default) or an actor's key;
     *  `reaction` what it does to that actor (a GuardReaction: "held", the default, "staggered", "knockedBack"),
     *  `nayrusLove` whether Link's Nayru's Love took it, `source` the key of what dealt it ("Player" Link, while he is
     *  in the map; none: the game names no attacker) and `owner` the key of who threw or wielded the source (it
     *  belongs to the source, so it needs one; none: the source itself). Told to `actors.guarded` at the next frame. */
    guard(block: {
      target?: string;
      reaction?: string;
      nayrusLove?: boolean;
      source?: string;
      owner?: string;
    }): this;
    /** The maximum life an actor of the type gets when the game sets it up, with the actor-life rules: in `map` (the
     *  host's, as state().map names it) and of the placement whose id is `placement` (16 hex digits), each optional. */
    spawnMaxLife(type: string, maxLife: number, where?: { map?: string | null; placement?: string | null }): number;
    /** The writes to actors made so far. */
    readonly actorWrites: ActorWriteRecord[];
    /** The mod's spawns (actors.spawn) as the game has them: those asked for or in the map, and those that ended.
     *  `testKey` is the actor's key for setActor and removeActor (the game killing it); `key` is the list's, what the
     *  spawn's Promise settled with (null until it is listed). */
    readonly spawned: {
      live: { testKey: string; key: string | null; type: string; position: Vec3; rotation: Rotation;
        state: "asked" | "made" | "removing" }[];
      ended: { testKey: string; key: string | null; type: string; why: "removed" | "refused" | "gone" | "closed" | "stopped" }[];
    };
    /** The game makes no actor of this type (no such actor file): a spawn of it settles with null. */
    refuseSpawn(type: string): this;
    /** The mod's attachments (actors.attach) as the game has them, by the test's actor keys: those asked for or made
     *  (made at the frame after the call), and those that ended, with why: `detached` (detach, or attached again),
     *  `gone` (the child left the list), `died` (the child died), `parent` (the parent died or went), `busy` (the game
     *  held the child when it came to make it: holdActor), `stopped` (the mod stopped). */
    readonly attached: {
      live: { child: string; parent: string; bone: string; mode: string; offset: Vec3; rotation: Rotation;
        state: "asked" | "made" }[];
      ended: { child: string; parent: string; bone: string; why: "detached" | "gone" | "died" | "parent" | "busy" | "stopped" }[];
    };
    /** An actor's bones as the game has them now, by name: every actor of the fake game has three, `Root`, `Spine_2` (its
     *  child) and `Head` (the spine's), with no rotation or translation and a scale of 1 until a mod poses them
     *  (actors.poseBone, from the frame after the call); and `held`, whether its last update was skipped
     *  (actors.freeze). */
    bones(key: string): {
      bones: Record<string, { rotation: Rotation; translation: Vec3; scale: Vec3 }>;
      held: boolean;
    };
    /** An actor's animation controller as the game has it now: nine slots (the face the fifth, index 4), each with the
     *  state playing (null: none), its speed, its cross-fade in game frames (-1 none) and its time (the sum of its
     *  speeds over the updates that played it), and the variables the game was asked to set, by name. */
    animation(key: string): {
      slots: { slot: number; name: string | null; rate: number; blend: number; time: number }[];
      variables: Record<string, number | boolean>;
    };
    /** The actor's sound user has these sound events, by key, in this order: what `actors.sounds` reads and
     *  `actors.playSound` takes. Each play the game makes is an `actorWrites` record with its `sound`. */
    setSounds(key: string, keys: readonly string[]): this;
    /** The actor's animation graph has these states too besides its own (`Idle`, `Walk`, `Roll`): the ones whose names
     *  begin `Face` are its face animations. */
    setFaces(key: string, names: readonly string[]): this;
    /** The game asks the actor's controller to play a state in a slot, as its own animation nodes do: the mods' rules
     *  and the `animated` event apply, then the slot has the state (a name the graph lacks empties it). Whether it
     *  played. */
    playAnimation(key: string, slot: number, name: string, options?: { blend?: number }): boolean;
    /** The game holds this actor bound itself (carried, equipped): attach() and despawn() of it return false, an asked
     *  attachment ends busy. */
    holdActor(key: string): this;
    /** What a behaviour query answers from the next frame for the actors a mod answered for (actors.answer), by the
     *  test's actor keys; an actor left out keeps the game's own answer. */
    answers(query: "isDead" | "isThrown" | "isPutAway"): Record<string, boolean>;
    /** The lights taken (actors.light), in order. */
    readonly lights: { key: string; frame: number }[];
    /** The rules the game applies now (the last frame's table), in the order they apply. */
    readonly rules: { side: string; rule: { [field: string]: unknown } }[];
    /** How many times the game was given a table of rules. */
    readonly rulesPublished: number;
    /** Link's speed rate as his next update takes it with his gait now (1: his own): the Cheats mod's Movement speed
     *  times the mods' rates on every path and their rates for his gait (player.setSpeedRate), 0.25 to 4. */
    readonly speedRate: number;
    /** Link moves at this gait from now, as the game's speed sites would class it (null: not moving, not steered):
     *  player.state().gait reads it (while a mod requires player.state.gait or holds a rate for a gait, as in the
     *  game) and speedRate is the rate for it, until another setGait (on a game build whose speeds Longshot does not
     *  know, setVersion's, the gait is null whatever this says). */
    setGait(gait: Gait | null): this;
    /** Link's roll under way, null when he does not roll: `direction` the way a mod's `player.roll` started it, degrees
     *  (the one it gave, else ahead), null for the player's own (setRolling). */
    readonly roll: { direction: number | null } | null;
    /** The player's own roll begins (true), or the roll under way ends (false), a mod's too: a roll of the fake game
     *  lasts until then. player.state().rolling reads it, and while it lasts player.setRollRate's rate is on the first
     *  four slots of animation("Player"). */
    setRolling(rolling: boolean): this;
    /** Whether the game would let Link roll from now (true, the start): with false a mod's `player.roll` is given up
     *  after 0.1 s of play, as in the air or with something in his hands. */
    allowRoll(can: boolean): this;
    /** What Link wears in a slot from now, as the game's PlayerStatus flags show it: `item` an actor's name, null for
     *  nothing; for the accessory and the boots, `worn` (true when left out) whether it is on. items.equipmentChanged
     *  tells the change at the next frame. */
    setEquipment(slot: EquipmentSlot, item: string | null, options?: { worn?: boolean }): this;
    /** Give the fake game the stock Equipment page's accepted-card hooks before starting the mod. */
    allowEquipmentCards(): this;
    /** Confirm a known, owned, eligible card on the open Equipment page. False when refused. */
    confirmEquipment(item: string): boolean;
    /** Whether Link's lock-on is held invalid now (a mod's `player.blockLockOn`), as the game reads it: from the frame
     *  after the block, a lock-on that stood (setTarget) ends, none starts, and Navi attends to nothing
     *  (setAttention). */
    readonly lockOnBlocked: boolean;
    /** The map's navmesh for `nav.closest` and `nav.path`: flat walkable areas (x and z from `min` to `max`, at height
     *  `y`), each query answered at once: the closest point of them within its radius; a path straight within one
     *  area, else through the middle of where the areas meet (edges touching or overlapping, heights within 0.5 m),
     *  null when none joins its ends. `[]` a map with none; `null` (the start) none at all, as a game build without
     *  the queries (`has("nav.closest")` false). */
    navmesh(areas: readonly { min: { x: number; z: number }; max: { x: number; z: number }; y: number }[] | null): this;
    /** What a placement drops when the game sets it up: the reward for its location (map/id, or the id), else `item`. */
    dropFor(location: string, item: string): string;
    /** The rewards the game applies now, by placement id. */
    readonly rewards: { [id: string]: string };
    /** world.ray as a later game would answer it (before the first frames): the first hit, null for none, undefined for
     *  no world to ask. Cast at the next frame's start (a frame late, as the game's physics step casts it), where ray()'s
     *  Promise settles. */
    allowRay(cast: (from: Vec3, to: Vec3) => { position: Vec3; normal: Vec3; distance?: number } | null | undefined): this;
    /** The game's data longshot/content's read answers from (content.read): tables by name, each its rows (with
     *  `__RowId`; an `ActorInfo` row's `ActorName` is the actor read.actorName reads a name under when the actor has
     *  none of its own); texts by an archive's code (`USen`), then message file, then label, each written as
     *  content.text takes a text (its tags `{tag:<group>.<type>:<hex>}`, `{{` and `}}` braces: read.text gives it
     *  plain, or so with `{ tags: true }`); the game's language (`en-US`). */
    contentData(data: {
      tables?: { readonly [table: string]: readonly { readonly __RowId: string; readonly [field: string]: unknown }[] };
      texts?: { readonly [code: string]: { readonly [file: string]: { readonly [label: string]: string } } };
      language?: string;
      components?: { readonly [actor: string]: { readonly [reference: string]: unknown } };
      /** what read.placements(map) answers: the maps' placements (a map not given answers null), whole however many:
       *  handed over in parts as the game's are; one placement past 256 KiB as JSON is LimitError, as in the game */
      placements?: { readonly [map: string]: readonly { readonly id: string; readonly actor: string; readonly layer?: "dynamic" | "static";
        readonly position?: readonly [number, number, number]; readonly links?: readonly string[]; readonly params?: { readonly [key: string]: unknown } }[] };
      /** the Banc/ folder each map's files are in, for read.mapName (a map not given: its placements' folder) */
      maps?: { readonly [map: string]: string };
      /** what read.mapFrame(map) answers (a map not given answers null); each frame's picture is one `<Image map>`
       *  shows, made up: one grey, 72 pixels high, as wide as its edges make it */
      mapFrames?: { readonly [map: string]: { readonly location: string; readonly picture: string | null; readonly left: number;
        readonly right: number; readonly top: number; readonly bottom: number;
        /** a dungeon's floors, top to bottom (left out: none, as an area's); their pictures are shown as `picture` is;
         *  a floor's height, places and rooms left out: null, none, none */
        readonly floors?: readonly { readonly name: string; readonly back: string | null; readonly main: string | null;
          readonly y?: number | null; readonly places?: readonly string[]; readonly rooms?: readonly number[] }[];
        /** the part of its picture the map is drawn on, in fractions of it (left out: all of it) */
        readonly drawn?: { readonly left: number; readonly top: number; readonly right: number; readonly bottom: number } } };
      /** what read.mapParam(page) answers, by page, by the maps file's own keys (`MapMode`, `Facility`, `TBox`, `Floor`,
       *  `Room`...: a page not given answers null); `page` and `file` are filled in as the game's are (a Master Quest
       *  page, `<map>_MQ`, from Master Quest's maps file), and `menu`, `capture` and `dungeon` are null unless given.
       *  read.mapPages lists them, the normal quest's then Master Quest's, each by name, with its `menu` and
       *  `capture` */
      mapParams?: { readonly [page: string]: { readonly [key: string]: unknown } };
      /** the map icons `<Icon mapIcon>` shows (made up: one grey, 16 x 16); another name fails */
      mapIcons?: readonly string[];
      /** what read.item(actor) says of the items with a pack (an actor not given has none: null): the actor its name
       *  is under (`alias`), the actors it bundles, and the actor whose icon the game has (`icon`; null: none). Its
       *  name is read from `texts`, under its alias, else its own */
      items?: { readonly [actor: string]: { readonly alias?: string; readonly bundle?: readonly string[];
        readonly icon?: string | null } };
    }): this;
    /** What the game cannot do yet, done as a later game would: game.textShown's filters (showText). */
    allowTextShown(): this;
    /** Enable rules.grappleBounces in this fake game before starting a mod. */
    allowGrappleBounces(): this;
    /** Enable rules.grappleReach in this fake game before starting a mod. */
    allowGrappleReach(): this;
    /** The tool's effective range percentage after the last rules step, 100 by default. */
    grappleReach(tool: "hookshot" | "longshot"): number;
    /** Whether the simulated shot latches. The default is a real bounce by Link. */
    grappleContact(tool: "hookshot" | "longshot", contact?: {
      result?: "bounce" | "latch" | "miss" | "outOfRange" | "cancel" | "blocked" | "interaction";
      link?: boolean;
    }): boolean;
    /** The game shows a text in a message box: at the next frame game.textShown's filters get it, in load order. */
    showText(text: string, from?: { file?: string; label?: string }): this;
    /** Every text showText gave the game, and what the filters made of it ("" when one cancelled). */
    readonly texts: readonly { readonly frame: number; readonly file: string; readonly label: string; readonly text: string;
      readonly shown: string }[];
    /** The tested mod's script time in each frame since it started (ms, oldest first), as its runtime counts it for the
     *  budgets (its callbacks', its UI flushes' (a first flush's too) and its collector's), on the OS's thread CPU clock:
     *  the fake game's own clocks are the test's. On this PC: a ceiling on it, times cpuScale, is a cost check. */
    readonly scriptTime: { readonly frames: readonly number[]; readonly maxMs: number };
    /** The fastest of several runs of a fixed script (thread CPU time, measured at each read) divided by a calibrated
     *  reference time, at least 1: a cost test's ceiling times it holds on a busy PC (a CI runner, a build beside). A
     *  mod well over its ceiling fails on a quiet PC; a heavily loaded one may miss it now and then. */
    readonly cpuScale: number;
    /** Whether the fake game, its script engine with it, is an optimised build. A debug build's engine runs a script
     *  several times slower than the release's, which cpuScale does not measure: a cost test's ceiling holds only here
     *  (its numbers still logged in a debug build). */
    readonly optimized: boolean;
    /** The title screen's list, as game.titleMenu's entry sees it (Continue taken over has no fake yet). */
    readonly titleMenu: {
      /** The list up (`false`: gone, as in play) and the mod's entry focused (it moves there, or leaves). The next
       *  frame tells the mod (`entryFocusChanged`); a button pressed after it (`input.setPad`) is a press on the entry
       *  (`entryPressed`), one already held then only once it is let go and pressed again, as in the game. */
      list(up?: boolean, focused?: boolean): FakeGame["titleMenu"];
      /** A mod's entry in the list there (the default) or not (false: a game build with no entry for the list's text
       *  boxes, where has("game.titleMenu.setEntry") is false and the entry's calls throw NotAvailableError). */
      allowEntry(on?: boolean): FakeGame["titleMenu"];
      /** The text the mod's entry asks the list to show; null when it has none. */
      readonly label: string | null;
    };
    /** The renderer's frame statistics as longshot/stats' frame() reads them from now on (null: none, as with no
     *  renderer). Left out: 0, "" or none; `render` given: the render lines asked for are these. */
    frameStats(stats: FakeStats | null): this;
    /** What the mod's last stats.frame asked for (detail null: it has not asked since the last read of this). */
    readonly frameStatsAsked: { readonly detail: StatsDetail | null; readonly render: boolean };
    /** Another mod holds a claim alone, as a mod that declares it does (null: no one but this mod, every other holder
     *  of the claim gone). */
    claimHeldBy(claim: string, modId: string | null): this;
    /** Another mod holds a shared claim (`items.rewards`, `items.prices`) beside the others, as a mod that adds a
     *  reward or a price without declaring it does: the mod under test's rules are let in beside it. Its rules are not
     *  made: a clash with a place of another mod's is not played here. */
    claimSharedBy(claim: string, modId: string): this;
    /** (a system mod's longshot/mods inspect(), docs/modding/system-mods.md) The numbers inspect() gives for a mod, over
     *  what the fake game knows itself (its state, faults, log): it times nothing, so they are 0 until set. */
    modStats(id: string, stats: {
      frameMs?: number; averageMs?: number; maxMs?: number; history?: number[]; warnings?: number; faults?: number;
      heapBytes?: number; gcMs?: number; gcRuns?: number; subscriptions?: number; ui?: { nodes?: number; ops?: number };
      claims?: string[]; lastFault?: string; lastBreakdown?: string;
      /** Its last slow frame (inspect()'s lastSlow): what is left out is worked out as the host does (the API's time the calls'
       *  sum, its own JavaScript the rest of the wall clock) */
      lastSlow?: { frame?: number; faulted?: boolean; cpuMs?: number; wallMs?: number; apiMs?: number; apiCpuMs?: number; kernelMs?: number;
        apiCalls?: number; calls?: { name: string; ms: number; cpuMs?: number; count?: number }[]; gcMs?: number; gcRuns?: number; ownMs?: number;
        pageFaults?: number | null };
      /** A stand-in's (fakeMod's) log, what logs(id) gives: a mod the test runs has its own */
      logs?: { frame: number; level: "error" | "warn" | "info" | "debug"; text: string }[];
      /** A native mod's time (inspect()'s `native`; unset: null, no native code) */
      native?: { frameMs?: number; averageMs?: number; maxMs?: number; sitesMs?: number; siteCalls?: number; totalMs?: number;
        on?: boolean };
    }): this;
    /** What a system mod's mods.control calls asked, in order (the fake game switches nothing itself: turnOff() does). */
    readonly controls: readonly { op: "restart" | "setEnabled" | "reload"; id: string; on?: boolean }[];
    /** One of Longshot's system mods (its folder is game/mods/<name>): it may hold mods.inspect and mods.control. */
    readonly system: boolean;
    /** The permissions the mod holds now (its manifest's, as the player granted them; a system mod's all of them). */
    readonly granted: ReadonlySet<string>;
    grant(...permissions: (Permission | `net:${string}`)[]): this;
    revoke(...permissions: (Permission | `net:${string}`)[]): this;
    removeFeature(...features: Feature[]): this;
    /** What game.state() says from now: the map, age, time of day and mode given; `loading` the game's load flag alone
     *  (a save's load from the title's file list, the mode still "title"), after the mode, which sets it too. */
    setState(partial: Partial<Omit<GameState, "frame">>): this;
    /** Link's fields (he is there from then on); null takes him away, as on the title screen. `velocity` and `airPeakY`
     *  (the top of a jump he is in) are the fake game's only: in the real game they throw FakeOnlyError. */
    setPlayer(partial: null | (Partial<{ [K in Exclude<keyof PlayerState, "frame" | "position" | "velocity">]: number }>
      & { position?: Partial<Vec3>; velocity?: Partial<Vec3> })): this;
    /** Link in a map, in play: after setState({ mode: "loading" }) the load's end (game.mapLoaded at the next frame), else a
     *  map change no load was seen for (mapLoading and mapLoaded together). */
    enterMap(map: string, options?: { age?: Age; timeOfDay?: number }): this;
    toTitle(): this;
    /** A flag of the game's set (made when new, of `kind` or of the value's type): `flagChanged` tells it at the next
     *  frame to a listener that named it, and `flagsChanged` to a listener whose list names it, the flags set in one
     *  frame in one call. An array flag (`kind` one of the four arrays, never told by those events) takes its values
     *  as a list, at most 64: switches, numbers, an enum array's values by name. */
    setFlag(name: string | number, value: number, options?: { kind?: Exclude<FlagKind, ArrayFlagKind> }): this;
    setFlag(name: string | number, value: readonly (number | boolean | string)[],
      options: { kind: ArrayFlagKind }): this;
    /** A flag's value now (after the mod's writes), or undefined when the fake game has no such flag or it is an array
     *  flag (read those with flags.getArray or flags.enumArray). */
    flag(name: string | number): number | undefined;
    /** The player turns Debug > Skip cinematics on (`false`: off), as `game.skipsCutscenes` reads it: off when a game
     *  starts. */
    skipCutscenes(on?: boolean): this;
    /** The ocarina recognises a song, played on the note buttons (the default) or heard on the microphone: the running
     *  mods' content flags bound to "ocarina.sung" are set at once (true heard, false on the buttons), and songPlayed is
     *  told at the next frame, as in the game. */
    playSong(song: Song, options?: { source?: SongSource }): this;
    /** Supply an accepted-action observer for the Songbook in this fake game. Call before the first frame. */
    allowSongbookPreview(): this;
    /** Report an accepted preview. Use increasing safe integers, repeating a number to model a duplicate. */
    songbookPreview(song: Song, activation: number): this;
    /** The player's GameDataList, as flags.evaluate, enumValue, enumValues and enumArray read it: Enum flags and
     *  EnumArray flags (`enumArrays`) by name with their values' names in order, and BoolExp flags by name as the
     *  game's rules (postfix steps `[opcode, operand]`, a name for a flag or an enum value, a number for a number: 0 a
     *  Bool flag, 1 / 11 / 12 an Enum flag ==, before, at or after the value in the next step `[2, value]`, 15 / 18 /
     *  19 an Int flag ==, <, != the number in the next step `[16, n]`, 10 another BoolExp, 3 and, 4 or, 5 not). Set an
     *  Enum flag's value by name: `setFlag(name, "Step01", { kind: "enum" })`. A mod's `flags.set` on an Enum flag is
     *  refused until this lists the flag's values. */
    setGameDataList(list: { enums?: Record<string, string[]>; enumArrays?: Record<string, string[]>;
      boolExps?: Record<string, (string | number)[][]> }): this;
    /** One of the mod's declared settings (mod.toml "settings") changed as by the player in the Mods tab (null: its
     *  default): settings.changed (by "player") and useSetting see it at the next frame. Not one of its values, or its
     *  row locked (lockedBy while that setting is on, setLocked): throws, as the Mods tab takes no such change. Given
     *  before the game starts (or after fresh()), it is the player's stored value: kept whatever locks its row then. A
     *  button has no value: throws (pressSetting presses it). */
    setSetting(id: string, value: Value): this;
    /** One of the mod's buttons (a setting of `type = "button"`) pressed as by the player, its `confirm` answered yes:
     *  settings.pressed tells the mod at the next frame. Throws when the mod declares no such button, its row is locked
     *  (setLocked) or the mod does not run (before the first frame: a press is never kept for later). */
    pressSetting(id: string): this;
    /** A declared setting's value now: what settings.get gives the mod. */
    setting(id: string): Value;
    /** The Insert menu's row of one of the mod's settings with a "place", as the last settings point made it (null: none):
     *  where it goes, its value's text, whether it is shown now (its shownIf), a choice's hints now (setHints'), and
     *  why it is locked ("" not: setLocked's). */
    menuRow(id: string): { tab: string; section: string; order: number; after: string | null; before: string | null;
      label: string; text: string; shown: boolean; presetExempt: boolean; hints: string[]; locked: string } | null;
    /** A line of the game's longshot_options.ini (what a setting with "store": "options" keeps), null when it has none. */
    optionsLine(key: string): string | null;
    /** A line of longshot_options.ini set, as a player's file holds it: before the start, its setting's first value. */
    setOptionsLine(key: string, text: string): this;
    /** The permission requests (permissions.request) waiting for the player, the first first. */
    readonly prompts: readonly { readonly permission: string }[];
    /** The player answers the first request waiting: applied at the next frame, where the mod's request() settles. */
    answer(allow: boolean): this;
    /** Dev mode: what dev.enabled() says (the `dev` option). */
    devMode: boolean;
    /** A hot reload, as the game makes one: dev.reloading, dev.keep's values kept, everything the instance made ended,
     *  its entry run again in a new realm. The game's state, storage and settings stay. */
    hotReload(options?: { reason?: "files" | "request" }): Promise<this>;
    /** The hot reloads made so far. */
    readonly reloads: number;
    /** The player turns the mod off in the Mods tab while the game runs: stopping ({ reason, mod }), then it stops
     *  as at any stop (what it made ends, its listener's writes are not made). Storage and settings stay. reason
     *  "dependency" names the mod it needs that was turned off. */
    turnOff(options?: { reason?: "disabled" | "dependency"; mod?: string }): Promise<this>;
    /** The player turns it on again: its entry module runs afresh in a new realm. */
    turnOn(): Promise<this>;
    /** It was stopped by turnOff() (not by its faults or stop()), or its switch was off at the start. */
    readonly turnedOff: boolean;
    /** mods.json's switches (id -> on) of the game the test made: what start() takes, and what turnOff() and turnOn()
     *  write. */
    switches: { [id: string]: boolean };
    /** Items (docs/dev/reference/items.md): each is reported to the mod at the next frame, as the game's own are. A save
     *  (saveGame) keeps the grants given so far; a load (loadSlot, reload) gives back those given since. */
    checkPlace(id: string, options?: { map?: string; resets?: boolean }): this;
    takeItem(item: string, count?: number, reason?: ItemReason): this;
    setHeld(item: string, count: number): this;
    /** The pouch's add of the item, a grant's, is never reached (`none` false: reached again): the action finishes
     *  having added none, as the game's for a name its add does not take. (The pouch also takes none of a name the
     *  PouchActorInfo `contentData` gives has no row of, as the game's has no content of it; without that table it
     *  takes every name.) For ammunition with no room, as the game's bags hold it, use `setMost`. */
    setNoRoom(item: string, none?: boolean): this;
    /** The most Link holds of the item (`null`, or left out: no most), as the game's bag holds its ammunition: the
     *  pouch's add past it is taken and adds what fits (none when he holds that many). */
    setMost(item: string, most?: number | null): this;
    /** Before start(): what `version` says for the session. fresh() puts it back: give it again after one. */
    setVersion(partial: Partial<Omit<Version, "api">>): this;
    hasFeature(name: string): boolean;
    /** The game saves into a slot (default: the playthrough's own, else 0): storage.save's data is committed to it, and
     *  game.saveWriting fires at the next frame. */
    saveGame(slot?: number): this;
    /** The game loads a slot: storage.save holds that slot's committed data. */
    loadSlot(slot: number): this;
    /** The game goes back to the last save: storage.save's changes since are dropped. */
    reload(): this;
    copySlot(from: number, to: number): this;
    deleteSlot(slot: number): this;
    /** The stored data as plain values; for "save" with a slot, that slot's committed data (null when none). */
    storedData(scope: StorageScope, slot?: number): { [key: string]: Value } | null;
    /** The save flags (storage.save.flags) as stored: the playthrough's, or a slot's committed ones; {} when none was set.
     *  `mod`: another mod's (an added one, whose shared flags the tested mod sets through `save.flags.of`). */
    storedFlags(slot?: number, mod?: string): { [id: string]: number };
    seedStorage(scope: StorageScope, data: { [key: string]: Value },
      options?: { dataVersion?: number; modVersion?: string; slot?: number }): this;
    storageSnapshot(): StorageSnapshot;
    /** (`Longshot.exe mod test`) The game started again for this mod, as a player's next session: a new world on the
     *  title screen, every permission granted again, the mod started again at the next frames(); the disk and the
     *  mods' stores kept. `strict: false`: a fault fails no frames(), the game's own rules act on it. The same game. */
    fresh(options?: { strict?: boolean }): this;
    /**
     * Runs another mod in this game, from its folder (relative to this mod's), before the first frame: mods run in load
     * order, each after the mods it depends on, sharing the game (map, Link, flags). Returns that mod's own game: its
     * id, modDir, manifest, logs, faults, granted, started, stopped and stop() (the rest of FakeGame is the test's game's
     * alone); options: grant and off. Only the game the test made steps frames.
     */
    addMod(dir: string, options?: Pick<FakeGameOptions, "grant" | "off">): AddedFakeMod;
    /**
     * One of Longshot's system mods in this game, from this checkout (game/mods/<name>), as the game runs the one its
     * build ships: "discord" or "system/discord". A mod naming one in its dependencies, or one of its settings in
     * "reads", gets it at start() anyway; this reaches its game (its log, its settings: `setSetting` there is what the
     * mod's `settings.get("<mod>:<id>")` reads, and its settings.changed tells; `setting` reads one). `{ off: true }`: the player switched it off. Before the first frame.
     */
    systemMod(name: string, options?: Omit<FakeGameOptions, "modDir">): FakeGame;
    /** (`Longshot.exe mod test`) A fake Discord app on the PC at `endpoint` (Discord's first on Linux by default), as the
     *  Discord app speaks its IPC: the handshake answered by READY (unless `ready: false`), each command answered, a
     *  ping ponged. last(): the activity it shows now (null none); stop(): Discord quits. */
    discord(options?: { endpoint?: string; ready?: boolean }): {
      readonly handshakes: readonly { time: number; json: unknown }[];
      readonly activities: readonly { time: number; json: any }[];
      readonly pongs: readonly string[];
      last(): any;
      stop(): void;
    };
    /** A mod stood in by plain functions (its exports, permissions, claims), before the first frame. */
    fakeMod(id: string, spec?: FakeModSpec): FakeModStandIn;
    /** A mod of this game by id (this one, an added one, a stand-in), or null. */
    mod(id: string): FakeGame | AddedFakeMod | FakeModStandIn | null;
    /** The fake network (longshot/net): its servers. */
    readonly net: FakeNet;
    /** The fake programs at local endpoints (longshot/ipc). */
    readonly ipc: FakeIpc;
    start(): Promise<this>;
    /** Steps every mod of the game: the events in load order, then the together step (calls, events, registries, the
     *  network, workers), the UI's flush and the writes. */
    frames(count?: number, options?: { dt?: number }): Promise<this>;
    /** Stops the mod; on the game the test made, every mod. */
    stop(): this;
  }

  /**
   * The assertions a test gets: the test runner's own, node:assert/strict's calls and messages (no Node is involved).
   * Plain `void` results, not assertion signatures, which TypeScript only allows through a name with a written type.
   */
  export interface Assert {
    (value: unknown, message?: string | Error): void;
    ok(value: unknown, message?: string | Error): void;
    equal(actual: unknown, expected: unknown, message?: string | Error): void;
    notEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    deepEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    notDeepEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    strictEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    deepStrictEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    match(value: string, regexp: RegExp, message?: string | Error): void;
    doesNotMatch(value: string, regexp: RegExp, message?: string | Error): void;
    throws(fn: () => unknown, error?: RegExp | Function | object | Error, message?: string | Error): void;
    doesNotThrow(fn: () => unknown, message?: string | Error): void;
    rejects(promiseOrFn: Promise<unknown> | (() => Promise<unknown>), error?: RegExp | Function | object | Error,
      message?: string | Error): Promise<void>;
    doesNotReject(promiseOrFn: Promise<unknown> | (() => Promise<unknown>), message?: string | Error): Promise<void>;
    fail(message?: string | Error): never;
  }

  export type Test = (game: FakeGame, assert: Assert) => void | Promise<void>;

  /**
   * A test file's default export: each test's name to its function, or to `{ run, fake?, game?, timeout?, skip? }`
   *. Write `export default { ... } satisfies Tests;` so each test's `game` and `assert` are typed.
   */
  export type Tests = Record<string, Test | TestSpec>;

  /** One step of a replay: buttons held from `at` (frames after the replay starts) for `frames`, sticks from -1 to 1. */
  export interface ReplayStep {
    readonly at: number;
    readonly frames?: number;
    readonly buttons?: readonly PadButton[];
    readonly left?: { readonly x?: number; readonly y?: number } | null;
    readonly right?: { readonly x?: number; readonly y?: number } | null;
  }

  /**
   * A replay: HOS_INPUT_SCRIPT's names timed in game frames, "<at>:<input>[+<input>...][/<frames>],..." (frames 6 when
   * left out): buttons A B X Y L R ZL ZR PLUS MINUS LS RS LEFT UP RIGHT DOWN, stick edges LUP LDOWN LLEFT LRIGHT RUP RDOWN
   * RLEFT RRIGHT, axes LX= LY= RX= RY= (-1 to 1). Or its steps.
   */
  export type Replay = string | readonly ReplayStep[];

  /** The setup API: how a test reaches the state it needs, the same way in the fake game and in the real game. */
  export interface GameSetup {
    /** false against the fake game, true in the real game (where the fake game's own helpers throw FakeOnlyError). */
    readonly isReal: boolean;
    /** The run started from this repository save (assets/saves/<name>): in the fake game, Link where it puts him; in the
     *  game, the test goes on once in play when the run started from it (HOS_MOD_TESTS_SAVE), and is skipped otherwise. */
    loadSave(name: string): Promise<this>;
    /** Link taken to a map (the debug teleport's destination with that map, for his age; the game's own map names) and,
     *  with a position, placed there (player.setPosition). Resolves once he is in play there. */
    teleport(map: string, position?: Vec3): Promise<this>;
    /** Link placed (player.setPosition), two frames later in the game. */
    setPosition(position: Vec3): Promise<this>;
    /** Link's age switched (the Debug tab's Switch age: the map reloads). */
    switchAge(age: Age): Promise<this>;
    /** A button pressed for `frames` (6), the frames waited. */
    press(button: PadButton, frames?: number): Promise<this>;
    /** A button held from the next frame for `frames` (6), not waited for. */
    hold(button: PadButton, frames?: number): this;
    /** Every button the setup API holds let go. */
    release(): this;
    /** A replay played from the next frame, its length waited. */
    replay(replay: Replay): Promise<this>;
    /** The controller for `frames`, as a replay's steps: in the game what the player holds (before any filter: a route
     *  played by hand, to replay later), in the fake game what the game read. */
    record(frames: number): Promise<ReplayStep[]>;
    /** An event's next payload ("actors.damaged", "game.mapLoaded"; "game.textShown": the text shown), optionally
     *  filtered as the event's own filter (fields equal), or the first truthy value of a predicate polled each frame.
     *  Throws WaitTimeout after `timeoutFrames` (600). */
    waitFor<T = any>(event: string | (() => T), timeoutFrames?: number, filter?: object): Promise<T>;
    /** What the game is doing now (game.state()). */
    state(): GameState;
    /** Link now (player.state()), or null. */
    player(): PlayerState | null;
    /** The actors around (actors.list()). */
    actors(query?: ActorQuery): readonly ActorInfo[];
    /** An item given to Link, as items.grant gives it: its Promise, settled when the item has arrived. */
    give(item: string, count?: number): Promise<GrantResult>;
    /** Ends the test as skipped, saying why (a feature this build lacks: `if (!game.hasFeature("world.ray"))`). */
    skip(reason: string): never;
  }

  /** A text of a menu declaration: a literal, or a text by its key (the key is what the fake menu shows). */
  export type FakeMenuText = string | { key: string; vars?: Record<string, unknown> };

  /** The inputs `game.menu.declare` makes a setting of. */
  export type FakeMenuDeclKind = "toggle" | "choice" | "slider" | "button" | "text" | "keybind" | "binding";

  /** A setting `game.menu.declare` takes: its key (its line in the profile's settings), one of the inputs it makes, a
   *  label, and its tab (`page`) unless it is `hidden` (a setting the menu never shows: no row), with what else its
   *  row says; or an entry of the menu's layout, which it skips. */
  export type FakeMenuDeclaration =
    | (FakeMenuRowFields & { key: string; kind: FakeMenuDeclKind; label: FakeMenuText; page: string; hidden?: false })
    | (FakeMenuRowFields & { key: string; kind: FakeMenuDeclKind; label: FakeMenuText; page?: string; hidden: true })
    | FakeMenuLayoutEntry;

  /** An entry of the menu mod's own layout (a tab, a page, a heading, a link, a line, a question), which
   *  `game.menu.declare` skips: they are never settings, so a list of the layout's entries and rows may be given whole. */
  export interface FakeMenuLayoutEntry {
    kind: "tab" | "page" | "heading" | "link" | "line" | "question";
    [field: string]: unknown;
  }

  /** A row of the Insert menu the system mods beside the tested one declare, as `game.menu.systemSettings` gives it:
   *  their manifest's setting, with its mod, its place and its conditions. A number or a color is no input `declare`
   *  makes. */
  export interface FakeMenuDecl extends FakeMenuRowFields {
    mod: string;
    key: string;
    kind: FakeMenuDeclKind | "number" | "color";
    label: string;
    page: string;
    section: string;
    after: string | null;
    before: string | null;
    order: number;
    /** Its conditions, as the manifest gives them. */
    needs?: unknown;
    shownIf?: unknown;
    choiceNeeds?: unknown;
  }

  /** What a row of the Insert menu says beyond its key, its input, its label and its tab
   *  (docs/dev/reference/settings-declarations.md). */
  export interface FakeMenuRowFields {
    /** Its place in its tab: its section's heading, the row it comes after or before, its order there. */
    section?: string;
    after?: string | null;
    before?: string | null;
    order?: number;
    help?: FakeMenuText;
    /** A choice's options (else 0 to hi, as numbers), and a hint for each. */
    choices?: readonly FakeMenuText[];
    choiceHints?: readonly FakeMenuText[];
    /** A slider's range and step (a choice with no choices: its last value); its default (a keybind's: a key's name). */
    lo?: number;
    hi?: number;
    step?: number;
    default?: number | string;
    unit?: string;
    defaultText?: string;
    verb?: FakeMenuText;
    confirm?: FakeMenuText;
    picks?: FakeMenuText;
    headings?: unknown;
    /** A list this PC's capabilities continue its choices with, and how its options-file line is written. */
    choicesFrom?: string;
    codec?: string;
    /** The row's data, as the area mods declare it (settings-declarations.md). A declaration that gives none takes the
     *  data of the system mods' row of its key. */
    hintWhen?: unknown;
    textWhen?: unknown;
    noteWhen?: unknown;
    lockedWhen?: unknown;
    hideWhen?: unknown;
    valueFrom?: unknown;
    restartWhen?: unknown;
    restartLabel?: unknown;
    shownOrder?: unknown;
    presets?: unknown;
  }

  /** What the renderer does now, as `settingsHost.status` gives it to the menu (`game.menu.status`). */
  export interface FakeMenuStatus {
    /** The renderer's question: a restart to apply settings, or a change to keep ("": none). */
    question?: "restart" | "keep" | "";
    previewSeconds?: number;
    /** The settings a restart applies, by key ("mods": the mods changed). */
    restart?: readonly string[];
    micState?: number;
    /** The microphone test's levels: [in, out]. */
    micLevels?: readonly [number, number];
    /** The latest save-now request: its number, its state ("" none yet, "saving", "saved", "failed") and, failed, why
     *  ("title", "loading", "cutscene", "paused", "busy"). */
    save?: { run?: number; state?: "" | "saving" | "saved" | "failed"; why?: string };
  }

  /** The host's input recordings, as the Play recording page reads them (`game.menu.setRecordings`). */
  export interface FakeMenuRecordings {
    /** The recordings' paths, newest first. */
    files?: readonly string[];
    /** 0 none, 1 recording, 2 playing. */
    mode?: 0 | 1 | 2;
    started?: boolean;
    held?: boolean;
    diverged?: boolean;
    frame?: number;
    end?: number;
    syncs?: number;
    largest?: number;
    path?: string;
    why?: string;
    /** How the last playback ended, kept until the next play. */
    last?: { clean?: boolean; diverged?: boolean; frame?: number; end?: number; syncs?: number };
    /** What a playback's start answers (1 when left out). */
    playAnswer?: number;
  }

  /** A marker as the game draws it (`game.map.markers`). */
  export interface FakeMapMarker {
    readonly layer: string;
    readonly order: number;
    readonly id: string;
    readonly page: string;
    readonly xz: readonly [number, number];
    readonly floor: number | null;
    /** `{ game }`, one of the game's common UI textures by its name; `{ texture }`, a mod's PNG by its UI image's
     *  key. */
    readonly icon: { readonly game: string } | { readonly texture: number };
    readonly done: { readonly game: string } | { readonly texture: number } | null;
    readonly state: "todo" | "done" | "hidden";
    readonly pause: boolean;
    readonly minimap: boolean;
    readonly scale: number;
    /** Its heart badges, as the game draws them. */
    readonly badges: readonly { readonly done: boolean }[];
    /** Drawn with its picture's shadow. */
    readonly shadow: boolean;
  }

  /** The fake game's map screens. A page's map space is the world's x and z (a world point is at `[x, z]` on any
   *  page); the pause map draws it from (640, 360) HUD pixels at 1 pixel a metre, the minimap from (1180, 140) at a
   *  quarter, unless `origin` and `scale` say otherwise. Each change of a screen is `map.changed` at the next frame. */
  export interface FakeMap {
    /** The pause map opens on a page (its first floor unless `floor` says; `view` "area" unless "world"); `null`: it
     *  closes. */
    open(page: string | null, options?: { floor?: number; view?: "area" | "world";
      origin?: readonly [number, number]; scale?: number }): this;
    close(): this;
    /** The minimap shows a page; `null`: it is hidden. */
    minimap(page: string | null, options?: { floor?: number; origin?: readonly [number, number]; scale?: number }): this;
    /** A page's floors and the game's icons on it (`map.gameIcons`), each shown and not done unless said (a facility
     *  not found yet, `shown: false`); a skull or heart not done is not shown (the game draws none not taken). Each
     *  is drawn at `drawn` (`GameIcon.drawnAt`, the cursor's target) while an open screen shows it; left out, `xz`. */
    page(page: string, options?: { floors?: readonly number[]; icons?: readonly { readonly kind: string;
      readonly xz: readonly [number, number]; readonly placement?: string; readonly floor?: number;
      readonly shown?: boolean; readonly done?: boolean; readonly drawn?: readonly [number, number] }[] }): this;
    /** What `map.pageAt` answers, by the map asked (`"*"`: any map); null for one not given. */
    places(places: { readonly [map: string]: { readonly page: string; readonly floor?: number } }): this;
    /** Every marker the mods' layers handed the game (at the end of each frame), by layer. */
    readonly markers: readonly FakeMapMarker[];
    /** The overrides of the game's icons, and the counters' totals. */
    readonly overrides: { readonly icons: readonly { readonly kind?: string; readonly placement?: string;
      readonly show: "game" | "always" | "never"; readonly done: boolean | null }[]; readonly totals: boolean };
    /** The cursor: on while a mod enables it; `at` while the pause map is open on an area page and it was moved. */
    readonly cursor: { readonly on: boolean; readonly snap: boolean; readonly at: { readonly x: number; readonly y: number } | null };
    /** The player moves the cursor there (it must be on, the pause map open): `map.focused` at the next frame when
     *  what it is on (within 24 pixels) changed. */
    moveCursor(point: { x: number; y: number }): this;
    /** The player chooses what the cursor is on: `map.chosen` at the next frame. False when it is on nothing. */
    choose(): boolean;
    /** Navi's lines from now on (`hey`, `listen`, `look`, `watchOut` until set). */
    naviLines(lines: readonly string[]): this;
    /** What Navi was asked to say, in order. */
    readonly naviSaid: readonly { readonly line: string; readonly ifIdle: boolean }[];
  }

  /** A stock tab by name or a mod page with its current caption. */
  export type FakePausePage = PauseMenuStockTab | { readonly owner: string; readonly id: string; readonly label: string };
  /** Omitting owner selects a page belonging to the mod under test. */
  export type FakePauseTarget = PauseMenuStockTab | { readonly owner?: string; readonly id: string };

  /** The fake game's menus (`game.menu`). Any mod can set the language and test the pause menu.
   *  The Insert menu controls are for system mods that draw or read it through `longshot/settings-host`
   *  (`settings.host`, docs/modding/system-mods.md). Chain actions with `game.menu.declare(decls).open()`. */
  export interface FakeMenu {
    /** The menu's language as a code ("pt-BR"): what longshot/i18n's t looks texts up in ("en" until set). */
    setLang(code: string): this;
    /** The language the game runs in, one of its codes ("fr"): longshot/i18n's tGame and gameLang, and content.read's
     *  own ("en-US" until set). A mod reads it at its start, so set it before the first frame. */
    setGameLang(code: string): this;
    /** The mod buttons added to the stock System page with pauseMenu.addButton(), in display order. */
    readonly pauseButtons: readonly string[];
    /** Visible pause tabs in navigation order. Pages placed after the Minus menu's Map are not among them. */
    readonly pausePages: readonly FakePausePage[];
    /** The selected tab, or null when the pause menu is closed. In the Minus menu: "map", or a page placed after it. */
    readonly activePage: FakePausePage | null;
    /** Open a fresh pause menu on a tab (default Items). "map", or a page placed `{ after: "map" }`, opens the Minus
     *  menu on it instead. Use await game.frames(1) to deliver events. */
    openPause(page?: FakePauseTarget): this;
    /** Select a visible tab on the open menu (the Minus menu's own, there). The fake game completes the turn
     *  immediately. */
    selectPage(page: FakePauseTarget): this;
    /** Close the current pause menu and discard pending presses. Advance a frame to deliver onExit. */
    closePause(): this;
    /** Visible mod actions on the selected page, starting next to Back. Includes disabled actions.
     *  Omits Back itself. Empty when closed or on a stock tab. */
    readonly pauseFooter: readonly {
      readonly label: string;
      readonly button: PauseMenuFooterShortcut | null;
      readonly enabled: boolean;
    }[];
    /** Click a visible action by zero-based index in pauseFooter. A click cancels a held row, closes
     *  the dropdown and finishes editing. An unavailable action has no effect. Advance a frame to deliver pressed. */
    pressFooter(index: number): this;
    /** Press and release a footer shortcut on the selected page. */
    pressFooterButton(button: PauseMenuFooterShortcut): this;
    /** System mods: the test's own settings from now on (a native mod's, `system/menu-test`), each at its default:
     *  the rows the menu reads from settingsHost. A button with a player's `mod` ("someone/mod") is that mod's row, and
     *  its press is `"press someone/mod <key>"` in `asked`. */
    declare(decls: readonly FakeMenuDeclaration[]): this;
    /** System mods: every Insert menu row the system mods beside the tested one declare (their manifests, read as the
     *  game reads them), each with its mod, place and conditions: the rows the menu lays out in the game. A hidden
     *  setting is not in it. */
    systemSettings(): FakeMenuDecl[];
    /** System mods: the system mods' settings with no place (a row of their mod's own page alone). */
    unplacedSettings(): { mod: string; key: string; kind: string }[];
    /** System mods: the lines of the settings page's table (docs/user/graphics-and-controls.md), each its cells
     *  [tab, option, choices, default], the tab only on a tab's first line. Read from the checkout around the mod. */
    settingsTable(): string[][];
    /** System mods: a declared setting's value (a toggle's 0 or 1, a choice's index) and why its mod locks it ("": not
     *  locked). */
    setRow(key: string, state: { value?: number; locked?: FakeMenuText }): this;
    /** System mods: a control's inputs as the host holds them (key: bind_a, bind_sprint...): two pad buttons (-1
     *  none) and two keys (Windows virtual-key codes, 0 none); isDefault true when left out. */
    setBinding(key: string, binding: { pad?: readonly [number, number]; keys?: readonly [number, number];
      isDefault?: boolean }): this;
    /** System mods: the host's input recordings. */
    setRecordings(recordings: FakeMenuRecordings): this;
    /** System mods: what the renderer does now, and the settings a restart applies, from now on; null: no status (a
     *  renderer that gives none). */
    status(status: FakeMenuStatus | null): this;
    /** System mods: the Insert menu open (true when left out) or closed, as the renderer says it. */
    open(on?: boolean): this;
    /** System mods: what the renderer answers the Output resolution's preview: its request taken (true when left
     *  out), the seconds left (-1 waiting, the default; positive shown; -2 ended; 0 refused), a keep taken (true when
     *  left out). The game then starts at 1280x720, docked, the size a preview starts from. */
    preview(answer: { take?: boolean; seconds?: number; keep?: boolean }): this;
    /** System mods: what this PC can run: each output size [width, height, pictureWidth, pictureHeight, "native" (the
     *  monitor's own) or "custom"], after the game's own ([0, 0, 0, 0, "custom"]: Custom with no size yet). */
    caps(caps: { sizes?: readonly (readonly [number, number, number?, number?, ("native" | "custom")?])[] }): this;
    /** System mods: the vendor's upscaler the renderer runs (null: none). */
    upscaler(id: "dlss" | "fsr" | "xess" | null): this;
    /** System mods: what the mod asked, grouped by kind, not as one timeline. First its changes of the test's settings
     *  ("set <key> <value>"), the renderer's buttons it pressed ("press <key>", "close") and the Output resolution's
     *  preview kept or put back ("preview keep", "preview revert"), gathered at each look (this one, pagesTold) in
     *  that order; then every answer to the renderer's question ("answer <0|1>"); then what it asked of the recordings
     *  ("record 1", "play <path> <sync>", "stop"). Each kind is in order; compare across kinds by what is there, not
     *  by place. */
    readonly asked: readonly string[];
    /** System mods: the pages the renderer was told the menu shows, in order. */
    readonly pagesTold: readonly string[];
    /** System mods: how often the mod read the settings: declarations, rows and texts. */
    readonly reads: { decls: number; rows: number; texts: number };
  }

  /** A test with options: where it runs (`fake: true` the fake game only, `game: true` the real game only), its timeout in
   *  game frames (3600), or why it is skipped. */
  export interface TestSpec {
    run(game: FakeGame, assert: Assert): void | Promise<void>;
    readonly fake?: boolean;
    readonly game?: boolean;
    readonly timeout?: number;
    readonly skip?: string;
  }


  /** The fake game's own members and the setup API, which a test's `game` has in both places. */
  export interface FakeGame extends GameSetup {}
}
