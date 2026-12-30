// The fake game's members of a test's `game` (`Longshot.exe mod test`): what runner.js's fake mode adds to the game it
// gives each test, over the fake game's calls (`native.fake(op, args)`, game/crates/modtool/src/testing_game/hooks.rs).
// The mod runs in the game's own engine over the API's own services; the game under them is faked in Rust. What a test
// sets up (a map, Link, flags, settings, permissions) and inspects (the mod's UI as it wrote it) goes through here; what
// it reads of the game (state(), player(), actors(), logs) is the runner's, through the API, as in the real game.
//
// It is one function expression, called once with the runner's `native`, returning { extend(game, runner),
// stepped(kind, info) }: extend gives a test's game these members, stepped is told of the fake game's steps.
(function longshotFakeGame(native) {
  "use strict";

  // game.cpuScale's fixed piece of work (cpu_ref.rs), what a mod's drawing is made of: small objects, closures, texts,
  // arrays and a map, in the engine that runs the mods. cpu_ref.rs's REFERENCE_NS is calibrated for it: change both
  // together.
  const scriptWork = () => {
    const make = (depth, n) => ({
      kind: depth & 1 ? "Box" : "Text",
      props: { key: `k${depth}-${n}`, width: n * 1.5, style: { left: n, top: depth, color: "#" + (n * 4099).toString(16) },
        press: () => n },
      kids: depth ? Array.from({ length: 4 }, (_, i) => make(depth - 1, n * 4 + i)) : [],
    });
    const seen = new Map();
    let sum = 0;
    const walk = (node) => {
      for (const [k, v] of Object.entries(node.props)) {
        if (typeof v === "number") sum += v;
        else seen.set(k + node.props.key, sum);
      }
      node.kids.filter((kid) => kid.kind !== node.kind).map((kid) => ({ ...kid, at: sum })).forEach(walk);
    };
    walk(make(4, 1));
    return sum + seen.size;
  };

  // A call of the fake game's: its arguments and result as JSON; a failure's text comes back after a "!"
  const call = (op, args) => {
    const r = native.fake(op, args === undefined ? "null" : JSON.stringify(args));
    if (r.charCodeAt(0) === 33)
      throw new Error(r.slice(1));
    return JSON.parse(r);
  };

  // (the realm's Error.prototype is frozen, its name too: an instance's own name is defined, never assigned)
  const named = (e, name) => Object.defineProperty(e, "name", { value: name, writable: true, configurable: true });

  // The error of a start that failed: the engine's text, "PermissionError: ..." as the class and its message
  function startError(why) {
    const m = /^([A-Za-z]*Error): ([^]*)$/.exec(String(why));
    return m ? named(new Error(m[2]), m[1]) : new Error(String(why));
  }

  // ---- the network's servers a test scripts (game.net.server): told after each frame what the mods opened, sent and
  // closed (net.rs takes it from the engine); what they answer is the engine's at the next frame's poll ----

  const servers = new Map();   // (origin -> server)
  const sockets = new Map();   // (connection -> its server's socket)

  function makeServer(origin, local) {
    const connectFns = [];
    const server = {
      origin, local, sockets: [], requests: [],
      on(event, fn) {
        if (event === "connect")
          connectFns.push(fn);
        return server;
      },
      route() { return server; },
    };
    Object.defineProperty(server, "_connect", { value: connectFns });
    return server;
  }

  function makeSocket(ev) {
    const fns = { message: [], close: [] };
    const s = {
      url: ev.url, protocols: ev.protocols, protocol: "", open: false, messages: [],
      on(event, fn) {
        (fns[event] ?? []).push(fn);
        return s;
      },
      send(data) {
        if (s.open)
          call("netPush", typeof data === "string" ? { conn: ev.conn, type: "message", text: data }
            : { conn: ev.conn, type: "message", bytes: Array.from(data) });
        return s;
      },
      close(code = 1000, reason = "") {
        if (s.open) {
          s.open = false;
          call("netPush", { conn: ev.conn, type: "close", code, reason });
        }
        return s;
      },
    };
    Object.defineProperty(s, "_fns", { value: fns });
    return s;
  }

  // ---- longshot/ipc's fake programs (game.ipc): an endpoint is the text the mod connects to, its variable left in.
  // net.rs hands over each IPC open no fake Discord took; here it is reached, or closes as the engine closes it ----

  const listeners = new Map();   // (endpoint -> its onConnect functions)
  const ipcConns = new Map();    // (connection -> the program's end)
  const ipcAttempts = [];
  const unsetVars = new Set();
  let ipcPlatform = "linux";
  let gameStarted = 1700000000;   // (world.rs's, as longshot/time gives it)

  // Why the engine could not reach `endpoint` on this system ("unavailable": the variable not set, unix: on Windows,
  // pipe: elsewhere), or null
  function ipcUnavailable(endpoint) {
    if (endpoint.startsWith("pipe:"))
      return ipcPlatform === "windows" ? null : "pipe: is Windows' only";
    if (ipcPlatform === "windows")
      return "unix: is not on Windows";
    const v = /^unix:(\$[A-Z_]+)/.exec(endpoint);
    return v && unsetVars.has(v[1]) ? `${v[1]} is not set` : null;
  }

  function makeIpcConn(conn, endpoint) {
    const fns = { data: [], close: [] };
    const received = [];
    let closed = false;
    const c = {
      endpoint, received,
      get closed() { return closed; },
      bytes() {
        const out = new Uint8Array(received.reduce((n, b) => n + b.length, 0));
        let at = 0;
        for (const b of received) {
          out.set(b, at);
          at += b.length;
        }
        return out;
      },
      on(event, fn) {
        if (!fns[event])
          throw new TypeError(`ipc connection on("${event}"): "data" or "close"`);
        fns[event].push(fn);
        return c;
      },
      send(bytes) {
        if (closed)
          return false;
        call("netPush", { conn, type: "message", bytes: Array.from(bytes, (b) => b & 255) });
        return true;
      },
      close() {
        if (closed)
          return;
        closed = true;
        ipcConns.delete(conn);
        call("netPush", { conn, type: "close", code: 1000, reason: "" });
      },
    };
    Object.defineProperty(c, "_fns", { value: fns });
    Object.defineProperty(c, "_ended", { value: () => { closed = true; ipcConns.delete(conn); } });
    return c;
  }

  function ipcOpen(ev) {
    ipcAttempts.push(Object.freeze({ frame: call("frame"), mod: ev.mod, endpoint: ev.endpoint }));
    if (ev.taken)
      return;   // (a fake Discord of game.discord() took it, in Rust)
    const why = ipcUnavailable(ev.endpoint);
    const fnsAt = listeners.get(ev.endpoint);
    if (why !== null || !fnsAt) {
      call("netPush", { conn: ev.conn, type: "refuse", result: why !== null ? "unavailable" : "failed",
        reason: why ?? `${ev.endpoint}: nothing listens there` });
      return;
    }
    const c = makeIpcConn(ev.conn, ev.endpoint);
    ipcConns.set(ev.conn, c);
    call("netPush", { conn: ev.conn, type: "opened", protocol: null });
    for (const f of fnsAt)
      f(c);
  }

  let ipcPid = 4242;
  const ipc = {
    listen(endpoint, onConnect) {
      const key = String(endpoint);
      if (!listeners.has(key))
        listeners.set(key, []);
      const fns = listeners.get(key);
      const fn = typeof onConnect === "function" ? onConnect : () => {};
      fns.push(fn);
      return {
        close() {
          const i = fns.indexOf(fn);
          if (i >= 0)
            fns.splice(i, 1);
          if (!fns.length)
            listeners.delete(key);
        },
      };
    },
    unset(variable) {
      if (!["$XDG_RUNTIME_DIR", "$TMPDIR", "$HOME"].includes(variable))
        throw new TypeError(`ipc.unset("${variable}"): "$XDG_RUNTIME_DIR", "$TMPDIR" or "$HOME"`);
      unsetVars.add(variable);
      return ipc;
    },
    /** The game's pid, as longshot/ipc's pid gives it (4242 in the fake game): set it before the mod starts */
    get pid() { return ipcPid; },
    set pid(p) {
      if (!Number.isSafeInteger(p) || p < 1 || p > 0xffffffff)
        throw new TypeError(`ipc.pid = ${p}: a whole number, 1 to 4294967295`);
      call("ipcPid", p);
      ipcPid = p;
    },
    get platform() { return ipcPlatform; },
    set platform(p) {
      if (p !== "linux" && p !== "windows")
        throw new TypeError(`ipc.platform = "${p}": "linux" or "windows"`);
      ipcPlatform = p;
    },
    get attempts() { return ipcAttempts.slice(); },
    connections(endpoint) { return [...ipcConns.values()].filter((c) => c.endpoint === endpoint); },
  };
  Object.freeze(ipc);

  function netStep() {
    for (const ev of call("netTake")) {
      if (ev.type === "ipc") {
        ipcOpen(ev);
        continue;
      }
      const program = ipcConns.get(ev.conn);
      if (program && ev.type === "message") {
        const bytes = ev.bytes === null ? Uint8Array.from(utf8(ev.text ?? "")) : new Uint8Array(ev.bytes);
        program.received.push(bytes);
        for (const f of program._fns.data)
          f(bytes);
        continue;
      }
      if (program && ev.type === "close") {
        program._ended();
        for (const f of program._fns.close)
          f();
        continue;
      }
      if (ev.type === "open") {
        const server = servers.get(ev.origin);
        if (!server || ev.fetch) {
          call("netPush", { conn: ev.conn, type: "close", code: 1006, reason: "" });
          continue;
        }
        const s = makeSocket(ev);
        server.sockets.push(s);
        let ok = true;
        for (const f of server._connect)
          if (f(s) === false)
            ok = false;
        if (!ok) {
          call("netPush", { conn: ev.conn, type: "close", code: 1006, reason: "the server refused the handshake" });
          continue;
        }
        s.open = true;
        sockets.set(ev.conn, s);
        call("netPush", { conn: ev.conn, type: "opened", protocol: s.protocol });
      } else if (ev.type === "message") {
        const s = sockets.get(ev.conn);
        if (!s)
          continue;
        const m = { text: ev.text ?? null, bytes: ev.bytes === null ? null : new Uint8Array(ev.bytes) };
        s.messages.push(m);
        for (const f of s._fns.message)
          f(m);
      } else if (ev.type === "close") {
        const s = sockets.get(ev.conn);
        if (!s)
          continue;
        sockets.delete(ev.conn);
        s.open = false;
        for (const f of s._fns.close)
          f(ev.code, ev.reason);
      }
    }
  }

  const sites = {
    notBuilt(name, why) { call("sitesNotBuilt", { name, why: why ?? null }); return sites; },
    reach(name, args, options) {
      const plain = {};
      for (const [k, v] of Object.entries(args ?? {}))
        plain[k] = typeof v === "bigint" ? v.toString() : v;
      return call("sitesReach", { name, args: plain, answer: options?.answer ?? null });
    },
    value(name) { return call("sitesValue", { name }); },
    answer(name, results) { call("sitesAnswer", { name, results }); return sites; },
    calls(name) { return call("sitesCalls", { name }); },
    get dropped() { return 0; },
  };
  const utf8 = (text) => {
    const out = [];
    for (const ch of text) {
      const c = ch.codePointAt(0);
      if (c < 0x80) out.push(c);
      else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
      else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
      else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
    }
    return out;
  };
  const romfs = {
    get actors() { return call("romfsActors"); },
    set actors(list) { call("romfsActors", { set: list ?? null }); },
    // (a file the game is served: text as UTF-8, or bytes; a .zs file's are its decoded bytes, as the fake reads them)
    add(path, data) {
      const bytes = typeof data === "string" ? utf8(data) : Array.from(data);
      call("romfsAdd", { path: String(path), bytes });
      return romfs;
    },
    remove(path) { call("romfsRemove", { path: String(path) }); return romfs; },
  };
  const net = Object.freeze({
    server(origin, { local = false } = {}) {
      const key = String(origin).replace(/\/+$/, "");
      if (!servers.has(key)) {
        servers.set(key, makeServer(key, !!local));
        call("netServer", { origin: key, local: !!local });
      }
      return servers.get(key);
    },
  });

  // A test's numbers checked before they become JSON (which has no NaN or Infinity): each finite
  function finite(v, path) {
    if (typeof v === "number" && !Number.isFinite(v))
      throw new Error(`${path} must be a finite number`);
    if (v !== null && typeof v === "object")
      for (const [k, x] of Object.entries(v))
        finite(x, `${path}.${k}`);
  }

  let startWaiters = [];
  // ---- the stand-ins (game.fakeMod): their exports called and their events heard in the test's runtime ----

  let standInsNow = null;   // (the game's stand-ins, by id: { s, exports, listeners })
  let frameThrew = null;    // (what a stand-in's listener threw, or a file that never came: the next frames() throws it)
  const described = (x) => (x instanceof Error ? `${x.name}: ${x.message}` : String(x));
  function standInExport(info) {
    const e = standInsNow?.get(info.callee);
    const answer = (ok, v) => call("standInAnswer", { key: info.key, callee: info.callee, name: info.name, ok,
      value: ok && v !== undefined ? v : null, error: ok ? null : described(v) });
    if (!e)
      return answer(false, new Error(`${info.callee} is no stand-in`));
    e.s.calls.push({ caller: info.caller, name: info.name, args: info.args });
    // (the arguments copied, as each call of another mod's export copies them)
    const args = JSON.parse(JSON.stringify(info.args));
    try {
      const r = e.exports[info.name].apply({ caller: info.caller }, args);
      if (r && typeof r.then === "function")
        r.then((v) => answer(true, v), (x) => answer(false, x));
      else
        answer(true, r);
    } catch (x) {
      answer(false, x);
    }
  }
  function standInDeliver(info) {
    const e = standInsNow?.get(info.id);
    if (!e || info.kind !== "event")
      return;
    const [name, data, from] = info.args;
    e.s.heard.push({ name, data, from });
    for (const [full, fn] of e.listeners)
      if (full === name)
        try {
          fn(JSON.parse(JSON.stringify(data)), from);
        } catch (x) {
          frameThrew ??= new Error(`the stand-in ${info.id}'s listener of ${name} threw: ${described(x)}`);
        }
  }

  function stepped(kind, info) {
    if (kind === "export")
      return standInExport(info);
    if (kind === "deliver")
      return standInDeliver(info);
    if (kind === "frame" || kind === "stop")
      netStep();
    if (kind === "frame" && info.late)
      frameThrew ??= new Error(info.late);
    if (kind === "start") {
      const w = startWaiters;
      startWaiters = [];
      for (const f of w)
        f(info);
    }
  }

  // ---- a test's game ----

  // A fault as the runner reads it from the mod's log ("fault in longshot/game update listener: TypeError: ..."), as
  // the fake game's tests name it: where ("game.update"), the error's class and its message
  function faultOf(f) {
    const w = /^longshot\/([a-z]+) ([A-Za-z.]+) (listener|filter)$/.exec(f.where);
    const where = w ? `${w[1]}.${w[2]}` : f.where;
    const m = /^([A-Za-z]*Error|Timeout|InternalError|Fault): ([^]*)$/.exec(f.message);
    return { ...f, where, name: m ? m[1] : "Error", message: m ? m[2] : f.message };
  }

  function extend(g, runner) {
    const self = runner.self;
    const info = call("info");
    // (UI's helpers: a target is a node (as tree() and find() give it), a node id or a text shown; each acts as the
    //  player at a present of its own)
    // (the UI tree, parsed once per change: ui.tree's text is compared with the last one's, and only a different text
    //  is parsed again, once a helper needs it (tree() parses its own copy alone), so a read after any frame, input,
    //  reload or start sees the tree as it is now. The parsed tree and the nodes walked from it are frozen and shared
    //  between queries; tree() and nodes() hand out copies, as before)
    let treeText = null, treeRoots = null, treeWalks = new Map();
    const freeze = (x) => {
      if (x && typeof x === "object" && !Object.isFrozen(x)) {
        for (const v of Object.values(x))
          freeze(v);
        Object.freeze(x);
      }
      return x;
    };
    const uiTreeText = () => {
      const t = native.fake("ui.tree", "null");
      if (t.charCodeAt(0) === 33)
        throw new Error(t.slice(1));
      if (t !== treeText) {
        treeRoots = null;
        treeText = t;
        treeWalks = new Map();
      }
      return t;
    };
    const uiRoots = () => {
      const t = uiTreeText();
      if (treeRoots === null)
        treeRoots = freeze(JSON.parse(t));
      return treeRoots;
    };
    const uiNodes = (surface) => {
      const roots = uiRoots();
      let walked = treeWalks.get(surface);
      if (!walked) {
        walked = freeze(uiWalk(roots, surface));
        treeWalks.set(surface, walked);
      }
      return walked.map((n) => ({ ...n }));
    };
    const uiWalk = (roots, surface) => {
      const out = [];
      const walk = (n, r, parent) => {
        if (!n || n.hidden)   // (a tab's panel not shown, a Box of display "none": what is in it)
          return;
        const node = { ...n, mod: r.mod, root: r.root, surface: r.surface, parent };
        out.push(node);
        for (const c of n.children ?? [])
          walk(c, r, n.id);
      };
      for (const r of roots)
        if (!r.closed && (surface === undefined || r.surface === surface))
          walk(r.node, r, 0);
      return out;
    };
    const uiText = (n) => {
      const parts = [];
      const walk = (x) => {
        if (x.hidden)
          return;
        if (x.kind === "Text" && x.text)
          parts.push(x.text);
        for (const c of x.children ?? [])
          walk(c);
      };
      walk(n);
      return parts.join(" ");
    };
    const uiMatch = (q) => {
      if (typeof q === "string")
        return (n) => n.kind === "Text" && n.text === q;
      if (q instanceof RegExp)
        return (n) => n.kind === "Text" && q.test(n.text ?? "");
      if (q && typeof q === "object")
        return (n) => {
          if (q.kind !== undefined && n.kind !== q.kind)
            return false;
          if (q.text !== undefined) {
            const t = n.kind === "Text" ? n.text ?? "" : uiText(n);
            if (q.text instanceof RegExp ? !q.text.test(t) : t !== q.text)
              return false;
          }
          const props = n.props ?? {};
          for (const k of ["focusKey", "label", "title", "name", "of"])
            if (q[k] !== undefined && props[k] !== q[k])
              return false;
          for (const [k, v] of Object.entries(q.props ?? {}))
            if (JSON.stringify(props[k]) !== JSON.stringify(v))
              return false;
          return true;
        };
      throw new Error("a UI query is a text, a RegExp or { kind, text, focusKey, label, title, name, of, props }");
    };
    let all0 = new Map();   // (the nodes by "mod:id", for within's walk up)
    const uiFindAll = (q, within) => {
      const all = within ? uiNodes().filter((n) => {
        for (let at = n; at; at = all0.get(`${at.mod}:${at.parent}`))
          if (at.mod === within.mod && at.id === within.id)
            return true;
        return false;
      }) : uiNodes();
      return all.filter(uiMatch(q));
    };
    const uiIndex = () => {
      all0 = new Map(uiNodes().map((n) => [`${n.mod}:${n.id}`, n]));
    };
    const uiTarget = (t) => (t && typeof t === "object" && "id" in t ? { mod: t.mod, id: t.id } : t);
    // (a window as windows() gives it, a root node, or the debug page as debugPage() gives it: its root a node)
    const uiWin = (w) => (w && typeof w === "object"
      ? { mod: w.mod, root: (w.root && typeof w.root === "object" ? w.root.id : w.root) ?? w.id } : w);
    const uiOnly = (kind, t) => {   // (a node of that kind: the one given, or the only one shown)
      if (t !== undefined)
        return uiTarget(t);
      uiIndex();
      const all = uiFindAll({ kind });
      if (all.length !== 1)
        throw new Error(`${all.length ? all.length + " " + kind + "s are" : "no " + kind + " is"} shown: name one`);
      return { mod: all[0].mod, id: all[0].id };
    };
    const uiImage = (t) => {
      let src = typeof t === "string" ? t : call("ui.imageOf", uiOnly("Image", t)).src;
      const st = call("ui.imageState", src);
      if (!st)
        throw new Error(`the mod's UI shows no image "${src}"`);
      const out = { src, state: st.state };
      if (st.state === "ready")
        Object.assign(out, { width: st.width, height: st.height, bytes: st.bytes });
      if (st.state === "failed") {
        const tail = `its image ${src} is not shown: `;
        const line = call("hostLogs").map((l) => l.text).reverse().find((x) => x.includes(tail));
        out.why = line ? line.slice(line.indexOf(tail) + tail.length) : "";
      }
      return out;
    };
    // The controls the focus can reach by Up, Down, Left and Right from where it is (ui.reachable): a walk of the focus
    // graph, each control's ways tried once (Left and Right not on a control they change: a Slider, a Choice, a Compare,
    // a Tabs), a control met before gone back to along the ways known. What the player's keys and pad reach, with no press, no
    // confirm and no value changed. A focusEnter row is entered (its Confirm presses nothing) and left (Back) as two ways
    // more, its controls places of their own while it is entered.
    const VALUE_KINDS = new Set(["Slider", "Choice", "Compare", "Tabs"]);
    const FOCUS_KINDS = new Set(["Pressable", "Choice", "Slider", "Compare", "TextInput", "Keybind", "List", "Tabs"]);
    const uiReachable = (options) => {
      const all = uiNodes(options?.surface);
      const kindOf = new Map(all.map((n) => [n.id, n.kind]));
      const byId = new Map(all.map((n) => [n.id, n]));
      const inEnterRow = (id) => {
        for (let x = byId.get(byId.get(id)?.parent); x; x = byId.get(x.parent))
          if (x.props?.focusEnter)
            return true;
        return false;
      };
      // (not a banner's menu: a stop of the tab bar's ring, reached by the tab keys)
      const wanted = all.filter((n) => FOCUS_KINDS.has(n.kind) && !n.props?.disabled && !n.props?.banner
        && (options?.focusKeyOnly !== true || typeof n.props?.focusKey === "string"));
      // (a place: a control's id, its negative while the row it is in is entered; 0 no control)
      const at = () => {
        const f = call("ui.focused");
        return (f.entered === null ? 1 : -1) * (f.control ?? 0);
      };
      if (at() === 0)
        call("ui.nav", "down");
      const edges = new Map();   // (place -> { way: place })
      const seen = new Set(at() === 0 ? [] : [Math.abs(at())]);
      const go = (dir) => {
        const from = at();
        call("ui.nav", dir);
        const to = at();
        if (!edges.has(from))
          edges.set(from, {});
        edges.get(from)[dir] = to;
        if (to !== 0)
          seen.add(Math.abs(to));
      };
      const waysOf = (place) => {
        const id = Math.abs(place);
        const entered = place < 0;
        const kind = kindOf.get(id);
        // (Left and Right step no Choice of an entered row: they go between its controls)
        const across = !VALUE_KINDS.has(kind) || entered && kind === "Choice";
        const row = entered ? ["back"] : inEnterRow(id) ? ["confirm"] : [];
        // (nor Up and Down the items of an entered row's List)
        const along = !(entered && kind === "List");
        return [...(along ? ["down", "up"] : []), ...(across ? ["right", "left"] : []), ...row];
      };
      const open = (place) => waysOf(place).filter((d) => !(d in (edges.get(place) ?? {})));
      // (the ways known from `from` to the nearest control with a way not tried yet: [its id, the ways], or null)
      const nearestOpen = (from) => {
        const back = new Map([[from, null]]);
        const queue = [from];
        while (queue.length) {
          const u = queue.shift();
          if (open(u).length) {
            const ways = [];
            for (let x = u; back.get(x) !== null; x = back.get(x)[0])
              ways.unshift(back.get(x)[1]);
            return [u, ways];
          }
          for (const [dir, v] of Object.entries(edges.get(u) ?? {}))
            if (v !== 0 && !back.has(v)) {
              back.set(v, [u, dir]);
              queue.push(v);
            }
        }
        return null;
      };
      const cap = options?.maxSteps ?? 20000;
      for (let steps = 0; steps < cap && at() !== 0; steps++) {
        const found = nearestOpen(at());
        if (found === null)
          break;
        const [target, ways] = found;
        for (const dir of ways)
          go(dir);
        if (at() === target)   // (else a way went elsewhere this time: the walk goes on from there)
          go(open(target)[0]);
      }
      if (at() < 0)
        call("ui.nav", "back");
      return { reached: wanted.filter((n) => seen.has(n.id)), missed: wanted.filter((n) => !seen.has(n.id)) };
    };
    let debugKey = null;   // (the Open debug page key the test set, game.ui.setDebugKey)
    const uiDebug = (mod) => {
      const pages = uiRoots().filter((x) => x.surface === "debug" && (mod === undefined ? true : x.modId === mod));
      const h = call("ui.hosted");
      const open = (x) => h !== null && h.mod === x.mod && h.root === x.root;
      // (the one open, whichever mod's: the page the player sees; with none open, the first mounted)
      const r = pages.find(open) ?? pages[0];
      if (!r)
        return null;
      return { mod: r.mod, root: r.node, title: r.node?.props?.title ?? "", open: open(r) };
    };
    const ui = Object.freeze({
      tree: () => JSON.parse(uiTreeText()),
      /** Every node of the roots shown (a surface's alone, when given), depth first, each with its mod, root, surface and
       *  parent's id. */
      nodes: (surface) => uiNodes(surface),
      findAll: (query, options) => {
        uiIndex();
        return uiFindAll(query, options?.within);
      },
      find: (query, options) => {
        uiIndex();
        const all = uiFindAll(query, options?.within);
        if (all.length !== 1)
          throw new Error(`${all.length ? all.length + " nodes match" : "no node matches"} `
            + `${query instanceof RegExp ? String(query) : JSON.stringify(query)} in UI's trees`);
        return all[0];
      },
      query: (query, options) => {
        uiIndex();
        return uiFindAll(query, options?.within)[0] ?? null;
      },
      /** The text under a node, or of every root shown, joined by spaces. */
      text: (of) => (of ? uiText(of) : uiNodes().filter((n) => n.parent === 0).map(uiText).join(" ")),
      layout: (target) => call("ui.layout", uiTarget(target)),
      press: (target) => { call("ui.press", uiTarget(target)); },
      click: (target) => { call("ui.click", uiTarget(target)); },
      /** The pointer's left button pressed over it and held, the frames presenting it held, until up(). */
      down: (target) => { call("ui.down", uiTarget(target)); },
      /** The left button held since down() let go where it went down. */
      up: () => { call("ui.up"); },
      /** The player gives a control a value at once: a Slider's or a Choice's number, a Tabs' tab, a List's row, a
       *  TextInput's text, a Keybind's key. */
      change: (target, value) => { call("ui.change", { target: uiTarget(target), value }); },
      /** The player confirms a control at once (a Pressable pressed, wherever it is scrolled). */
      activate: (target) => { call("ui.activate", { target: uiTarget(target) }); },
      /** A TextInput's text given and submitted (its Enter). */
      submit: (target, text) => { call("ui.submit", { target: uiTarget(target), text: text ?? "" }); },
      /** Delete on a control: its default asked for. */
      reset: (target) => { call("ui.reset", { target: uiTarget(target) }); },
      /** The page the Insert menu hosts: a mod's settings page (or its debug page), its input the menu's; null: none. */
      host: (mod, surface, window) => {
        call("ui.host", mod === null ? null
          : { mod, surface: surface ?? "settings", width: window?.width, height: window?.height });
      },
      /** The Insert menu round the hosted page: compact or not, its parts (pixels). */
      menu: () => call("ui.menu"),
      /** How a node is drawn: { color, background, fontSize, fontWeight, opacity }, its colours as color() gives one. */
      look: (target) => call("ui.look", uiTarget(target)),
      /** A colour ("#rrggbb", "#rrggbbaa", "$token") as the theme draws it: linear light, premultiplied. */
      color: (text) => call("ui.color", text),
      nav: (dir) => { call("ui.nav", dir); },
      type: (text) => { call("ui.type", text); },
      key: (vk, held) => { call("ui.key", held?.ctrl ? { vk, ctrl: true } : vk); },
      /** The player moves the item target is in to place `to` (from 0) of its list, as a grab and a drop do. */
      reorder: (target, to) => { call("ui.reorder", { target: uiTarget(target), to }); },
      /** The player presses the left button on target's middle, drags to onto's and lets go. */
      drag: (target, onto) => { call("ui.drag", { target: uiTarget(target), onto: uiTarget(onto) }); },
      focused: () => call("ui.focused"),
      /** The controls the focus reaches by Up, Down, Left and Right from where it is (Left and Right not on a Slider, a
       *  Choice or a Tabs, which they change): { reached, missed }, each the enabled controls of the roots shown (a
       *  surface's alone, when given; focusKeyOnly: those with a focusKey). */
      reachable: (options) => uiReachable(options),
      /** The pointer moved onto a node's middle (null: off every window); hovered() is the control it hovers, or null. */
      hover: (target) => { call("ui.hover", target === null ? null : uiTarget(target)); },
      hovered: () => call("ui.hovered"),
      /** The player turns the mouse wheel over target's middle (the pointer moved there now), or where the pointer is
       *  (null or none: where the last hover, press, click or drag left it, on the picture), by notches (1 when left
       *  out; down positive, up negative). The UI gets it with the next frame's present, as the game's does, and scrolls
       *  the Scroll or List under it: a whole number is a mouse's notches, each a fling that glides 100 virtual px; a
       *  fraction (the fake game's alone: the game's renderer gives whole notches) a touchpad's move, 40 virtual px a
       *  unit at once, then a glide over the frame's dt; its fraction more than 0.001 in f32, as the UI gets it. Turned
       *  again before that frame: at another place it throws; at the same place they add up, their sum held to the
       *  same cutoff. */
      wheel: (target, notches) => {
        // (a count left out is one notch; null, a string or a boxed number is no count, which the fake game refuses)
        const n = notches === undefined ? 1 : typeof notches === "number" ? notches : null;
        call("ui.wheel", { target: target == null ? null : uiTarget(target), notches: n });
      },
      /** What the help card beside the menu shows now: the focused control's label and help, or the hovered row's. */
      help: () => call("ui.help"),
      /** The row the focus lights now (the keys' and the pad's mode: a labelled row's whole box), by its id, or null. */
      litRow: () => call("ui.litRow"),
      /** The hints the page gives the controller bar now (its `hints`, the focus's nearest): [{ action, label, keyName }]. */
      hints: () => call("ui.hints"),
      /** The Choice open as a dropdown: { control, x, y, width, height, row } (target px) and its cursor's row, or
       *  null. */
      dropdown: () => call("ui.dropdown"),
      /** The player clicks the open dropdown's option by its index. */
      pick: (index) => { call("ui.pick", index); },
      /** A Scroll's or List's offset now and where it eases to: { offset, target } (virtual px). */
      scroll: (target) => call("ui.scroll", uiTarget(target)),
      /** The player's Menu theme from the next present: 0 Modern dark, 1 Classic, 2 Modern blue. */
      theme: (n) => { call("ui.theme", n); },
      /** The picture as the reference renderer draws it: a PNG's bytes. */
      snapshot: () => new Uint8Array(call("ui.snapshot")),
      /** The windows open, back to front: { mod, root, title, open, focused, x, y, width, height } (target px). */
      windows: () => call("ui.windows").filter((w) => w.open),
      /** Each World root and where the game's host placed it this frame: { root, visible, x, y, fx, fy, depth, alpha,
       *  point } (x and y target px; point its world point, offset included; not visible: behind the camera, too far,
       *  off the picture). */
      worlds: () => call("ui.worlds"),
      /** The map screens up ({ clip, round, alpha, cursor }: clip target px, round always false; null while down) and
       *  each map root: the map it shows on ("pause", "minimap", null: hidden), its anchors shown ({ node, x, y, box }:
       *  x and y the spot's point, box { x, y, width, height } where the anchor is drawn, target px) and its sides
       *  drawn ({ node, box }). */
      maps: () => call("ui.maps"),
      /** A window by its title (open or closed by the player), or null. */
      window: (title) => call("ui.windows").find((w) => w.title === title) ?? null,
      /** The player presses a window's close box (a window as windows() gives it, or its title), or the open debug
       *  page's (as debugPage() gives it, which is null with no debug page mounted). */
      close: (w) => { call("ui.close", { target: uiWin(w) }); },
      /** The player drags a window's title bar by dx, dy target px. */
      move: (w, dx, dy) => { call("ui.move", { target: uiWin(w), dx, dy }); },
      /** The player drags a resizable window's grip by dx, dy target px. */
      resize: (w, dx, dy) => { call("ui.resize", { target: uiWin(w), dx, dy }); },
      /** The player clicks where no window is: the input back to the game, the windows left open. */
      clickOutside: () => { call("ui.clickOutside"); },
      /** A Canvas's draw list as the game draws it (the only Canvas shown, or the one given): its commands as objects,
       *  their colours as color() gives one. */
      canvas: (target) => call("ui.canvas", uiOnly("Canvas", target)),
      /** An image as the game has it: { src, state: "ready" | "failed" | "loading", width, height, bytes, why }; target
       *  an Image node, its src, or none: the only Image shown. */
      image: (target) => uiImage(target),
      /** The debug page mounted: { mod, root, title, open }, its root a node; null none. The one open, whichever
       *  mod's; with none open, the first mounted, by mod. */
      debugPage: () => uiDebug(),
      /** How the Mods tab shows the settings page the mod has mounted: "headed" (under "Its page"), "bare" (mounted with
       *  an empty title); null none, or its permission taken back. */
      settingsPage: () => call("uiSettingsPage", info.id),
      /** The player opens a mod's debug page (this one's by default), as its key does; closeDebug() closes it. So
       *  does its close box (close() on what debugPage() gives), and nav("back") when the page passes Back on to its
       *  host, as Esc in the game: with a dropdown open Back closes the dropdown, and an enabled control of the page
       *  with the focus key "@back" or "@no" is pressed in its place. */
      openDebug: (mod) => { call("ui.host", { mod: mod ?? info.id, surface: "debug" }); },
      closeDebug: () => { call("ui.host", null); },
      /** The player sets the mod's Open debug page key in the Mods tab (a key's name, such as "F9"; null unsets it);
       *  pressDebugKey() is a press of it: as in the game, it opens the mod's debug page, or closes it when open. */
      setDebugKey: (key) => {
        if (key !== null && (typeof key !== "string" || !key))
          throw new TypeError("game.ui.setDebugKey(key): a key's name, such as \"F9\", or null");
        debugKey = key;
      },
      pressDebugKey: () => {
        if (debugKey === null)
          throw new Error("no key opens the debug page: its Open debug page key is unset until the player sets one "
            + "(game.ui.setDebugKey)");
        if (uiDebug(info.id)?.open)
          call("ui.host", null);
        else
          call("ui.host", { mod: info.id, surface: "debug" });
      },
      /** Whether the mod's UI has components left to render (a render slice cut short: the next frame's flush). */
      get pending() { return call("uiPending", info.id); },
      /** The batches the mod's UI committed so far. */
      get commits() { return call("ui.batches", info.id).count; },
      /** The last one's changes: [op, id] each (["text", id, text] a Text's). */
      get lastBatch() { return call("ui.batches", info.id).last; },
    });
    let stoppedByTest = false;
    const status = () => call("status");
    // (the mod's log from its start, as the runner reads it in the game; its faults apart)
    const log = () => call("logs");
    const faultsIn = (lines) => lines.filter((l) => /^fault in /.test(l.text)).map((l) => {
      const t = l.text.replace(/^fault in /, "");
      const at = t.indexOf(": ");
      return faultOf({ frame: l.frame, time: 0, where: at < 0 ? t : t.slice(0, at), name: "Fault",
        message: at < 0 ? t : t.slice(at + 2), stack: "" });
    });
    const faults = () => faultsIn(log());
    const shown = (lines) => lines.filter((l) => !/^fault in |^stopped after /.test(l.text));
    // (the mods beside this one: the stand-ins by id, { s, exports, listeners }, and the added mods' games)
    const standIns = new Map();
    standInsNow = standIns;
    frameThrew = null;
    const added = new Map();
    function fakeMod(id, spec = {}) {
      const exports = spec.exports ?? {};
      for (const [k, f] of Object.entries(exports))
        if (typeof f !== "function")
          throw new TypeError(`fakeMod("${id}"): its export ${k} is a function`);
      const manifest = Object.freeze(call("fakeMod", { id, spec: { name: spec.name, version: spec.version,
        permissions: spec.permissions, claims: spec.claims, net: spec.net, exports: Object.keys(exports) } }));
      const ask = (a) => call("standIn", { id, ...a });
      const listeners = [];
      const s = {
        get manifest() { return manifest; },
        get running() { return ask({ ask: "running" }); },
        calls: [],
        heard: [],
        emit(name, data) { ask({ ask: "emit", name, data: data ?? null }); return s; },
        on(fullName, fn) {
          if (typeof fn !== "function")
            throw new TypeError(`on("${fullName}", fn): fn is a function`);
          listeners.push([fullName, fn]);
          ask({ ask: "listen", full: fullName });
          return s;
        },
        addEntry(registry, entry) {
          const handle = ask({ ask: "add", registry, entry: entry ?? null });
          let removed = false;
          return () => {
            if (!removed) {
              removed = true;
              ask({ ask: "remove", handle });
            }
          };
        },
        stop() { ask({ ask: "stop" }); return s; },
      };
      standIns.set(id, { s, exports, listeners });
      return s;
    }
    function addMod(dir, options = {}) {
      for (const k of Object.keys(options))
        if (k !== "grant" && k !== "off")
          throw new Error(`addMod("${dir}", { ${k} }): not in the fake game yet (grant and off are)`);
      const r = call("addMod", { dir, options: { grant: options.grant, off: options.off } });
      const ask = (a) => call("added", { id: r.id, ask: a });
      const lines = () => call("logs", { mod: r.id });
      const m = {
        get id() { return r.id; },
        get modDir() { return r.modDir; },
        get manifest() { return r.manifest; },
        get logs() { return shown(lines()); },
        get faults() { return faultsIn(lines()); },
        get granted() { return new Set(ask("granted")); },
        get started() { return !["starting", "off"].includes(ask("state")); },
        get stopped() { return ["stopped", "failed"].includes(ask("state")); },
        /** Why the game did not load it ("dependency-disabled: <id>"), or null */
        get notLoaded() { return ask("notLoaded"); },
        stop() { ask("stop"); return m; },
      };
      added.set(r.id, m);
      return m;
    }
    // (mods.json's switches and longshot_options.ini's lines the test gives before the start; whether the mod is off)
    let switches = {};
    let optionsFile = {};
    let turnedOff = false;
    /** The start's switch, as the loader takes it: profile.json's entry (a required mod's none); the options file's
     *  lines written first, for its settings kept there */
    function switchAtStart() {
      for (const [key, text] of Object.entries(optionsFile))
        call("setOptionsLine", { key, text: String(text) });
      if (info.manifest?.system?.required === true)
        delete switches[info.id];
      if (switches[info.id] === false) {
        turnedOff = true;
        call("switch", false);
      }
    }
    let faultsTold = 0;   // (the faults a frames() call threw already: a strict game throws each new one once)
    let strict = true;    // (a lenient game, game.fresh({ strict: false }), throws none: the game's own rules act)
    const input = Object.freeze({
      setPad(pad) { call("setPad", pad ?? {}); return self(); },
      holdKey(name) { call("holdKey", name); return self(); },
      releaseKey(name) { call("releaseKey", name); return self(); },
      // (pressed and let go before the game's next frame reads it: the control bridge's key presses)
      tapKey(name) { call("tapKey", name); return self(); },
      movePointer(dx, dy) { call("movePointer", { dx, dy }); return self(); },
      // (whether a mod's window has the input: the game then reads nothing of the pad)
      get gameReads() { return call("gameReads"); },
      get presses() { return call("presses"); },
      get rumbles() { return call("rumbles"); },
    });
    // (each returns itself, for chaining: game.menu.declare(...).open())
    // The map screens (game/crates/modtool/src/testing_game/map.rs): a page's map space is the world's x and z; the
    // pause map draws it from (640, 360) at 1 pixel a metre, the minimap from (1180, 140) at a quarter.
    const map = Object.freeze({
      /** The pause map opens on a page ({ floor, view: "area" | "world", origin: [x, y], scale }); null: it closes */
      open(page, options) { call("mapOpen", { page: page ?? null, options: options ?? {} }); return map; },
      close() { call("mapOpen", { page: null }); return map; },
      /** The minimap shows a page ({ floor, origin, scale }); null: it is hidden */
      minimap(page, options) { call("mapMinimap", { page: page ?? null, options: options ?? {} }); return map; },
      /** A page's floors and the game's icons on it: { floors: [n], icons: [{ kind, xz, placement?, floor?, shown?,
       *  done? }] } */
      page(page, options) { call("mapPage", { page, options: options ?? {} }); return map; },
      /** What pageAt answers, by map: { [map | "*"]: { page, floor? } } */
      places(p) { call("mapPlaces", p ?? {}); return map; },
      /** Every marker the mods' layers hand the game: { layer, order, id, page, xz, floor, icon, done, state, pause,
       *  minimap, scale }, an icon { game } or { texture } */
      get markers() { return call("mapMarkers"); },
      /** The overrides of the game's icons: { icons: [{ kind | placement, show, done }], totals } */
      get overrides() { return call("mapOverrides"); },
      /** The cursor: { on, snap, at: { x, y } | null } */
      get cursor() { return call("mapCursor"); },
      /** The player moves the cursor there: focused is told at the next frame when what it is on changed */
      moveCursor(point) { call("mapMoveCursor", point); return map; },
      /** The player chooses what the cursor is on: chosen at the next frame (false: on nothing, nothing told) */
      choose() { return call("mapChoose"); },
      /** Navi's lines from now on */
      naviLines(lines) { call("naviLines", lines ?? []); return map; },
      /** What Navi was asked to say: [{ line, ifIdle }] */
      get naviSaid() { return call("naviSaid"); },
    });

    const menu = Object.freeze({
      declare(decls) { call("menuDeclare", decls ?? []); return menu; },
      /** Every Insert menu row the system mods declare, in declare's shape: { mod, key, kind, label, page, section,
       *  after, before, order, help?, choices?, needs?, shownIf?, choiceNeeds?, ... } */
      systemSettings() { return call("menuSystemSettings"); },
      /** The system mods' settings with no place (no row of the Insert menu): { mod, key, kind } */
      unplacedSettings() { return call("menuUnplacedSettings"); },
      /** The settings page's table (docs/user/graphics-and-controls.md): its lines, each [tab, option, choices,
       *  default], the tab only on a tab's first line */
      settingsTable() { return call("menuSettingsTable"); },
      setRow(key, state) { call("menuSetRow", { key, state: state ?? {} }); return menu; },
      /** A control's inputs as the host holds them (bind_a, bind_sprint): { pad: [code, code] (-1 none), keys:
       *  [vk, vk] (0 none), isDefault } */
      setBinding(key, b) { call("menuSetBinding", { key, binding: b ?? {} }); return menu; },
      /** The host's input recordings: { files: [path, ...] (newest first), mode: 0 | 1 (recording) | 2 (playing),
       *  started, held, diverged, frame, end, syncs, largest, path, why, playAnswer: what a playback's start answers } */
      setRecordings(r) { call("menuSetRecordings", r ?? {}); return menu; },
      /** What the renderer does now (settingsHost.status): { question: "restart" | "keep" | "", previewSeconds,
       *  restart: [keys] (the settings a restart applies; "mods" the mods), micState, micLevels: [in, out] }; null: none */
      status(st) { call("menuStatus", st ?? null); return menu; },
      /** The menu's language as a code ("pt-BR"): what longshot/i18n looks texts up in (en until set) */
      setLang(code) { call("menuSetLang", String(code)); return menu; },
      /** The language the game runs in, one of its codes ("fr"): longshot/i18n's tGame and gameLang (en-US until set).
       *  The game reads it at its start, so a mod's text made then is not made again */
      setGameLang(code) { call("menuSetGameLang", String(code)); return menu; },
      /** The texts of the buttons the mods put on the pause menu, in the page's order */
      get pauseButtons() { return call("menuPauseButtons"); },
      get pausePages() { return call("menuPausePages"); },
      get activePage() { return call("menuActivePage"); },
      openPause(page = "items") { call("menuOpenPause", page); return menu; },
      selectPage(page) { call("menuSelectPage", page); return menu; },
      closePause() { call("menuClosePause"); return menu; },
      get pauseFooter() { return call("menuPauseFooter"); },
      pressFooter(index) { call("menuPressFooter", index); return menu; },
      pressFooterButton(button) { call("menuPressFooterButton", button); return menu; },
      open(on = true) { call("menuOpen", !!on); return menu; },
      /** What the renderer answers the Output resolution's preview: { take, seconds (-1 waiting, positive shown, -2
       *  ended, 0 refused), keep }; the game then starts at 1280x720, docked, so a change to 1024x576 previews */
      preview(p) { call("menuPreview", p ?? {}); return menu; },
      /** What this PC can run: { sizes: [[w, h], ...] } (the output sizes after the game's own) */
      caps(c) { call("menuCaps", c ?? {}); return menu; },
      /** The vendor's upscaler the renderer runs: "dlss", "fsr", "xess" or null (none) */
      upscaler(id) { call("menuUpscaler", id ?? null); return menu; },
      get asked() { return call("menuAsked"); },
      /** The pages the renderer was told the menu shows, in order (settingsHost's rows tells it by the first key) */
      get pagesTold() { return call("menuPagesTold"); },
      /** How often the mod read the settings: { decls, rows, texts } */
      get reads() { return call("menuReads"); },
    });
    const modsTab = Object.freeze({
      put(tab) { call("modsTabPut", tab ?? {}); return modsTab; },
      edits() { return call("modsTabEdits"); },
    });
    const titleMenu = Object.freeze({
      /** The title screen's list up (or gone), and the mod's entry focused (or not): what game.titleMenu's entry reads */
      list(up = true, focused = false) { call("titleMenuList", { up: !!up, focused: !!focused }); return titleMenu; },
      /** A mod's entry there (the default) or not (false: a game build with no entry for the list's text boxes) */
      allowEntry(on = true) { call("titleMenuAllowEntry", !!on); return titleMenu; },
      /** The text the mod's entry asks the list to show; null when it has none */
      get label() { return call("titleMenuLabel"); },
    });
    const camera = Object.freeze({
      set(view) { call("cameraSet", view ?? null); return self(); },
      get view() { return call("cameraView"); },
      get nudges() { return call("cameraNudges"); },
      setLookDelta(delta) { call("cameraSetLookDelta", delta); return self(); },
      get autoTurn() { return call("cameraAutoTurn"); },
      get lockOnMode() { return call("cameraLockOnMode"); },
    });
    const members = {
      /** The renderer's frame statistics as longshot/stats reads them (null: none): longshot-testing.d.ts FakeStats */
      frameStats(st) { call("frameStats", st ?? null); return self(); },
      /** What the mod's last stats.frame asked for ({ detail, render }); reading it forgets it */
      get frameStatsAsked() { return call("frameStatsAsked"); },
      get input() { return input; },
      get camera() { return camera; },
      get faults() { return faults(); },
      get logs() { return shown(log()); },
      /** One of Longshot's system mods (game/mods/<name>): it holds what it lists, mods.inspect and mods.control too */
      get system() { return call("system"); },
      /** What a system mod's mods.control calls asked, in order (the fake game switches nothing itself) */
      get controls() { return call("controls"); },
      /** The numbers inspect() gives for a mod from now on, each over the last given (the fake game times nothing) */
      modStats(id, stats) {
        call("modStats", { id, stats: stats ?? {} });
        return self();
      },
      /** A mod stood in by plain functions (its exports, permissions, claims), before the first frame */
      fakeMod(id, spec) { return fakeMod(id, spec); },
      /** Another mod run in this game from its folder (relative to this mod's), before the first frame: its game */
      addMod(dir, options) { return addMod(dir, options); },
      /** A mod of this game by id (this one, an added one, a stand-in), or null */
      mod(id) {
        if (id === info.id)
          return self();
        return standIns.get(id)?.s ?? added.get(id) ?? null;
      },
      get modDir() { return info.modDir; },
      get manifest() { return info.manifest; },
      get frame() { return call("frame"); },
      /** The game's seconds since its start, each frame's dt added (not the wall clock: a frame of dt 1 is 1 s) */
      get time() { return call("time"); },
      get started() { return status().started; },
      get stopped() { return stoppedByTest || status().stopped !== null; },
      /** UI (longshot/ui), laid out and drawn headless as the game does (game/crates/modtool/src/testing_game/ui.rs). */
      get ui() { return ui; },
      /** The Insert menu as the renderer declares it (longshot/settings-host): declarations, rows, texts, whether it is
       *  open, and what the mod asked ("set <key> <value>", "press <key>", "text <key> <text>") */
      get menu() { return menu; },
      /** The map screens (longshot/map): pages opened, the mods' markers as drawn, the cursor, Navi's lines */
      get map() { return map; },
      /** The Mods tab (longshot/mods-host): put(tab) gives it, edits() what the mod asked since the last look */
      get modsTab() { return modsTab; },
      get titleMenu() { return titleMenu; },
      /** The game started again for this mod (a new session: a new world, every permission granted, the mod
       *  started again at the next frames(); the disk and its stores kept). { strict: false }: a fault fails no
       *  frames(), the game's own rules act on it. The same game, for chaining. */
      fresh({ strict: s = true } = {}) {
        call("fresh");
        strict = !!s;
        faultsTold = 0;
        stoppedByTest = false;
        return self();
      },
      /** A hot reload of the mod (its files changed, or asked for): it starts again from its files, its dev.keep
       *  values kept; resolves once it has */
      async hotReload({ reason = "files" } = {}) {
        call("hotReload", { reason });
        const s = await new Promise((resolve) => startWaiters.push(resolve));
        if (!s.ok)
          throw startError(s.error);
        return self();
      },
      get reloads() { return call("reloads"); },
      async start() {
        let s = status();
        if (!s.started) {
          switchAtStart();
          call("start");
          s = await new Promise((resolve) => startWaiters.push(resolve));
          if (!s.ok)
            throw startError(s.error);
        } else if (s.error !== null) {
          throw startError(s.error);
        }
        return self();
      },
      // (as the fake game's strict game: the first fault of the mod's in a frame fails the frames() that met it)
      async frames(count = 1, { dt } = {}) {
        await members.start();
        if (dt !== undefined)
          call("dt", dt);
        for (let i = 0; i < count; i++) {
          await runner.framesLater(1);
          call("ui.tick");   // (UI's present: its layout, paint, and the events the mod hears at its next frame)
          if (frameThrew) {
            const e = frameThrew;
            frameThrew = null;
            throw e;
          }
          const all = faults();
          if (strict && all.length > faultsTold) {
            const f = all[faultsTold];
            faultsTold = all.length;
            const err = new Error(`the mod threw in ${f.where} at frame ${f.frame}: ${f.name}: ${f.message}`);
            throw err;
          }
        }
        if (dt !== undefined)
          call("dt", null);
        return self();
      },
      stop() {
        stoppedByTest = true;
        call("stop");
        return self();
      },
      /** The player switches the mod off in the Mods tab: at the next step `stopping` fires to it
       * ({ reason: "disabled" }) and to each running mod beside it that needs it ({ reason: "dependency" }), then they
       * stop (mods.json's entry written) */
      async turnOff() {
        stoppedByTest = true;
        turnedOff = true;
        switches[info.id] = false;
        call("switch", false);
        await runner.framesLater(1);
        return self();
      },
      /** The player turns it on again: its entry runs afresh, as at the game's start (mods.json's entry written) */
      async turnOn() {
        switches[info.id] = true;
        if (!turnedOff)
          return self();
        turnedOff = false;
        stoppedByTest = false;
        faultsTold = faults().length;
        call("switch", true);
        const s = await new Promise((resolve) => startWaiters.push(resolve));
        if (!s.ok)
          throw startError(s.error);
        return self();
      },
      /** It was stopped by turnOff(), or its switch was off at the start */
      get turnedOff() { return turnedOff; },
      /** mods.json's switches (id -> on): what the start takes, what turnOff() and turnOn() write */
      get switches() { return switches; },
      set switches(v) {
        if (!v || typeof v !== "object")
          throw new TypeError("game.switches: { [id]: on }");
        switches = v;
      },
      /** longshot_options.ini's lines (key -> text), there from the start: the settings kept there read them */
      get optionsFile() { return optionsFile; },
      set optionsFile(v) {
        if (!v || typeof v !== "object")
          throw new TypeError("game.optionsFile: { [key]: text }");
        optionsFile = v;
      },
      enterMap(map, { age = "child", timeOfDay = 12 } = {}) {
        call("enterMap", { map, age, timeOfDay });
        return self();
      },
      toTitle() {
        call("toTitle");
        return self();
      },
      setState(partial) {
        finite(partial, "setState");
        call("setState", partial ?? {});
        return self();
      },
      setPlayer(partial) {
        finite(partial, "setPlayer");
        call("setPlayer", partial);
        return self();
      },
      setFlag(name, value, { kind } = {}) {
        call("setFlag", { name, value, kind: kind ?? null });
        return self();
      },
      flag(name) {
        const v = call("flag", name);
        return v === null ? undefined : v;
      },
      skipCutscenes(on = true) {
        call("skipCutscenes", on === true);
        return self();
      },
      playSong(song, { source } = {}) {
        call("playSong", { song, source: source ?? "buttons" });
        return self();
      },
      setGameDataList(list) {
        call("setGameDataList", { enums: list?.enums ?? {}, enumArrays: list?.enumArrays ?? {},
          boolExps: list?.boolExps ?? {} });
        return self();
      },
      revoke(...permissions) {
        call("revoke", permissions);
        return self();
      },
      grant(...permissions) {
        call("grant", permissions);
        return self();
      },
      get granted() { return new Set(call("granted")); },
      setSetting(id, value) {
        call("setSetting", { id, value });
        return self();
      },
      pressSetting(id) {
        call("pressSetting", id);
        return self();
      },
      setting(id) {
        return call("setting", id);
      },
      menuRow(id) {
        return call("menuRow", id);
      },
      optionsLine(key) {
        return call("optionsLine", key);
      },
      setOptionsLine(key, text) {
        call("setOptionsLine", { key, text });
        return self();
      },
      set devMode(on) { call("dev", !!on); },
      storedData(scope, slot) {
        return call("storedData", { scope, slot: slot ?? null });
      },
      storedFlags(slot, mod) {
        return call("storedFlags", { slot: slot ?? null, mod: mod ?? null });
      },
      get claims() { return call("claims"); },
      claimHeldBy(claim, mod) {
        call("claimHeldBy", { claim, mod: mod ?? null });
        return self();
      },
      claimSharedBy(claim, mod) {
        call("claimSharedBy", { claim, mod });
        return self();
      },
      removeFeature(...features) {
        call("removeFeature", features);
        return self();
      },
      setActor(key, actor = {}) {
        call("setActor", { key, spec: actor });
        return self();
      },
      setTarget(key) {
        call("setTarget", key ?? null);
        return self();
      },
      lockOn(keys) {
        return call("lockOn", keys);
      },
      setAttention(key, kind) {
        finite(kind, "setAttention: the kind");
        call("setAttention", { key: key ?? null, kind: kind ?? null });
        return self();
      },
      get actorWrites() { return call("actorWrites"); },
      get writes() { return call("writes"); },
      get hostLogs() { return call("hostLogs"); },
      get rules() { return call("rules"); },
      answers(query) { return call("answers", query); },
      get spawned() { return call("spawned"); },
      dropFor(location, item) { return call("dropFor", { location, item }); },
      particleName(name) { return call("particleName", name); },
      get rewards() { return call("rewards"); },
      hasFeature(name) { return call("hasFeature", name); },
      showText(text) { call("showText", text); return self(); },
      get texts() { return call("texts"); },
      /** The tested mod's script CPU each frame since it started, as its runtime counts it for the budgets:
       *  { frames: [ms, ...] (oldest first), maxMs } */
      get scriptTime() { return call("scriptTime"); },
      get cpuScale() {
        // (refused, or a debug build's: said before anything is timed)
        const known = call("cpuScale", null);
        if (known !== null) return known;
        scriptWork();   // (a warm-up)
        let least = Infinity;
        for (let i = 0; i < 9; i++) {
          const from = call("threadCpuNs");
          scriptWork();
          least = Math.min(least, call("threadCpuNs") - from);
        }
        return call("cpuScale", least);
      },
      get optimized() { return call("optimized"); },
      allowTextShown() { call("allowTextShown"); return self(); },
      allowSongbookPreview() { call("allowSongbookPreview"); return self(); },
      songbookPreview(song, activation) {
        call("songbookPreview", { song, activation });
        return self();
      },
      allowGrappleBounces() { call("allowGrappleBounces"); return self(); },
      allowGrappleReach() { call("allowGrappleReach"); return self(); },
      grappleReach(tool) { return call("grappleReach", { tool }); },
      grappleContact(tool, { result = "bounce", link = true } = {}) {
        return call("grappleContact", { tool, result, link });
      },
      setGamePaused(on) { call("setGamePaused", !!on); return self(); },
      setGameHudShown(on) { call("setGameHudShown", !!on); return self(); },
      get paused() { return call("paused"); },
      get watched() { return call("watched"); },
      get hudHidden() { return call("hudHidden"); },
      get markers() { return call("markers"); },
      get actionPrompt() { return call("actionPrompt"); },
      get lockOnHidden() { return call("lockOnHidden"); },
      allowPause(on = true) { call("allowPause", !!on); return self(); },
      allowHideHud(on = true) { call("allowHideHud", !!on); return self(); },
      allowActionPrompt(on = true) { call("allowActionPrompt", !!on); return self(); },
      allowHideLockOn(on = true) { call("allowHideLockOn", !!on); return self(); },
      get audio() {
        return {
          get plays() { return call("audio").plays; },
          get voices() { return call("audio").voices.map(({ id, at, actor, ...v }) => v); },
          get sounds() { return call("audio").sounds; },
          // (the mod's Sound volume, its Mods tab row: the host's setting $soundVolume, as the player sets it)
          setSoundVolume(percent) { call("setSetting", { id: "$soundVolume", value: percent }); return self(); },
          get soundGain() { return call("soundGain"); },
          padRouteOf(archive, asset) { return call("padRouteOf", { archive, asset }); },
        };
      },
      get memory() {
        const m = {
          map(address, sizeOrBytes, { kind = "data" } = {}) {
            call("memMap", { at: address, bytes: typeof sizeOrBytes === "number" ? sizeOrBytes : Array.from(sizeOrBytes), kind });
            return m;
          },
          unmap(address) { call("memUnmap", address); return m; },
          poke(address, bytes) { call("memPoke", { at: address, bytes: Array.from(bytes) }); return m; },
          peek(address, length) {
            const b = call("memPeek", { at: address, length });
            return b === null ? null : new Uint8Array(b);
          },
        };
        return m;
      },
      refuseSpawn(name) {
        call("refuseSpawn", name);
        return self();
      },
      get rulesPublished() { return call("rulesPublished"); },
      get speedRate() { return call("speedRate"); },
      setGait(gait) {
        call("setGait", gait ?? null);
        return self();
      },
      get roll() { return call("roll"); },
      setRolling(rolling) {
        call("setRolling", rolling);
        return self();
      },
      allowRoll(can) {
        call("allowRoll", can);
        return self();
      },
      setEquipment(slot, item, { worn = true } = {}) {
        call("setEquipment", { slot, item: item ?? null, worn });
        return self();
      },
      allowEquipmentCards() { call("allowEquipmentCards"); return self(); },
      confirmEquipment(item) { return call("confirmEquipment", item); },
      get lockOnBlocked() { return call("lockOnBlocked"); },
      navmesh(areas) {
        call("navmesh", areas === undefined ? null : areas);
        return self();
      },
      selectUsable(item, { cancel = false } = {}) {
        if (!cancel) call("selectUsable", item);
        return self();
      },
      usableDisplay(item) { return call("usableDisplay", item); },
      get grants() { return call("grants"); },
      /** The game's pickup windows shown (a grant's `show`), oldest first: `{ item, frame }`, frame the fake game's */
      get pickUpWindows() { return call("pickUpWindows"); },
      get content() { return call("content"); },
      /** The game's data content.read answers from (tables, texts by archive code, components, maps, language) */
      contentData(data) {
        call("contentData", data ?? {});
        return self();
      },
      /** The fake RomFS's names the content stage is checked against: `actors` (null: every actor has a pack) */
      get romfs() { return romfs; },
      /** The numbers the mods gave Longshot (player.provideStat), as Longshot uses them: the last given, null for none */
      get stats() { return call("stats"); },
      get sites() { return sites; },
      /** The mod's attachments as the game has them: { live, ended }, by the test's actor keys */
      get attached() { return call("attached"); },
      /** Internal to Longshot's own tests (not in longshot-testing.d.ts): the attach slots the game's side holds now (a cleared bind's slot is given back by the frame's sweep) */
      get attachSlotsBusy() { return call("attachSlotsBusy"); },
      /** The actor's bones (Root, Spine, Head) as the game has them now, and whether its last update was skipped */
      bones(key) { return call("bones", key); },
      /** The actor's animation controller: its nine slots (state name, speed, cross-fade, time played) and the variables set */
      animation(key) { return call("animation", key); },
      /** The actor's sound user has these sound events, by key, in this order (actors.sounds, actors.playSound) */
      setSounds(key, keys) {
        call("setSounds", { key, keys });
        return this;
      },
      /** The actor's animation graph also has these states (its face animations begin with `Face`) */
      setFaces(key, names) {
        call("setFaces", { key, names });
        return this;
      },
      /** The game asks the actor's controller to play a state, as its own animation nodes do (mods' rules and the
       *  animated event apply): whether it played */
      playAnimation(key, slot, name, options) { return call("playAnimation", { key, slot, name, blend: options && options.blend }); },
      /** The game holds this actor bound itself: attach() of it returns false */
      holdActor(key) {
        call("holdActor", key);
        return self();
      },
      /** The permission prompt the Mods tab draws now, a row a permission it asks for */
      get prompts() { return call("prompts"); },
      /** The player answers the prompt drawn (true: allow): applied at the next frame */
      answer(allow) {
        call("answer", allow === true);
        return self();
      },
      get net() { return net; },
      /** What longshot/time gameStarted() gives, Unix seconds */
      get gameStarted() { return gameStarted; },
      set gameStarted(at) {
        if (!Number.isSafeInteger(at))
          throw new TypeError(`game.gameStarted = ${at}: Unix seconds, a whole number`);
        call("gameStarted", at);
        gameStarted = at;
      },
      /** What longshot's version says for the session: { longshot, gameBuild }, each left as it is when left out */
      setVersion(partial) {
        for (const k of Object.keys(partial ?? {}))
          if ((k !== "longshot" && k !== "gameBuild") || typeof partial[k] !== "string")
            throw new TypeError(`setVersion({ ${k} }): longshot or gameBuild, a string`);
        call("setVersion", partial ?? {});
        return self();
      },
      /** The OS the test runs on, from the build of the host that runs it: "windows" or "other" (what the `os.windows`
       *  fact is 1 for). An input of a test's own, apart from the fact it checks. */
      get hostOs() { return call("hostOs"); },
      /** longshot/ipc's fake programs (docs/modding/ipc.md): listen, unset, platform, attempts, connections */
      get ipc() { return ipc; },
      /** A fake Discord app on the PC at `endpoint` (Discord's first on Linux by default), as the Discord app speaks its
       *  IPC: { handshakes, activities, pongs, last(), stop() }. last(): the activity it shows now (null none). */
      discord({ endpoint = "unix:$XDG_RUNTIME_DIR/discord-ipc-0", ready = true } = {}) {
        call("discord", { endpoint, ready });
        const state = () => call("discordState", { endpoint }) ?? { handshakes: [], activities: [], pongs: [] };
        return {
          get handshakes() { return state().handshakes; },
          get activities() { return state().activities; },
          get pongs() { return state().pongs; },
          last() {
            const a = state().activities;
            return a.length ? a[a.length - 1].json.args?.activity ?? null : null;
          },
          stop() { call("discordStop", { endpoint }); },
        };
      },
      systemMod(name, { off = false } = {}) {
        const { id } = call("systemMod", { name, off });
        return {
          id,
          setSetting(key, value) {
            call("systemSetSetting", { name, id: key, value });
            return this;
          },
          pressSetting(key) {
            call("systemPressSetting", { name, id: key });
            return this;
          },
          setting(key) {
            return call("systemSetting", { name, id: key });
          },
          get logs() {
            return call("logs", { mod: id }).filter((l) => !/^fault in |^stopped after /.test(l.text));
          },
        };
      },
      saveGame(slot) {
        call("saveGame", { slot: slot ?? null });
        return self();
      },
      loadSlot(slot) {
        call("loadSlot", { slot });
        return self();
      },
      reload() {
        call("reload", {});
        return self();
      },
      deleteSlot(slot) {
        call("deleteSlot", { slot });
        return self();
      },
      copySlot(from, to) {
        call("copySlot", { from, to });
        return self();
      },
      get saveSlot() { return call("saveSlot"); },
      seedStorage(scope, data, options = {}) {
        call("seedStorage", { scope, data, options });
        return self();
      },
      get gfx() {
        const effects = () => call("gfxEffects");
        return {
          get effects() { return effects(); },
          report(effect, report = {}) {
            call("gfxReport", { id: effect.id, report });
            return this;
          },
          setRenderer(state = {}) {
            call("gfxRenderer", state);
            return this;
          },
          get reshadeSplit() { return call("gfxReshadeSplit"); },
          /** the program hooks' constants as the renderer was last given them (gfx.programs.scaleConstant) */
          get constants() { return call("gfxConstants"); },
          /** the coat as the renderer was last given it (gfx.coat): `{ amount, color }`, the colour linear */
          get coat() { return call("gfxCoat"); },
          /** how much of each of the game's own screen effects is left, by every mod together (gfx.setPost) */
          get post() { return call("gfxPost"); },
          info(id) {
            const e = effects().find((x) => x.id === id);
            return e ? { at: e.at, enabled: e.enabled, state: e.state, reason: e.reason, gpuMs: e.gpuMs } : null;
          },
          world: {
            get shapes() { return call("gfxShapes"); },
            items() { return call("gfxItems"); },
          },
        };
      },
      checkPlace(id, { resets = false } = {}) {
        call("checkPlace", { id, resets });
        return self();
      },
      takeItem(item, count = 1, reason = "pickedUp") {
        call("takeItem", { item, count, reason });
        return self();
      },
      setHeld(item, count) {
        call("setHeld", { item, count });
        return self();
      },
      setNoRoom(item, none = true) {
        call("setNoRoom", { item, none });
        return self();
      },
      setMost(item, most = null) {
        call("setMost", { item, most });
        return self();
      },
      removeActor(key) {
        call("removeActor", key);
        return self();
      },
      damage(hit) {
        return call("damage", hit ?? {});
      },
      guard(block) {
        call("guard", block ?? {});
        return self();
      },
    };
    for (const [k, d] of Object.entries(Object.getOwnPropertyDescriptors(members)))
      Object.defineProperty(g, k, { ...d, enumerable: true, configurable: true });
  }

  return { extend, stepped };
})
