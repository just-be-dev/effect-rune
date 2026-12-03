# Bun/Node backend for effect-rune

Status: proposal, revision 2, December 2026. Covers desktop (macOS, Windows, Linux). iOS stays on
QuickJS.

Revision 2 answers "why drive Node/Bun from Rust instead of Rust from Node/Bun?". In v1 the Rust
runner spawned the JS runtime. Now the Node/Bun process is in charge: the app is an ordinary
Node/Bun program, and it spawns the Rust runner as its window. The only place the Rust runner
launches the JS is a packaged app, where the OS requires it (section 2.2). The protocol,
transport and numbers do not change, because only the bootstrap is reversed.

## TL;DR

- **Two processes, with JS in charge.**
  - `bun main.ts` or `node --inspect main.ts` runs the app. `RuneApp.run` spawns the Rust runner
    (from the platform npm package) as a child, and the two speak the existing protocol types as
    length-prefixed JSON over a Unix socket (a named pipe on Windows).
  - Packaged apps reverse only the launch: the runner is the `.app`/`.exe` and starts the
    bundled JS, which connects back through the same host code.
  - **Not** Rune inside Node as a Node-API addon. Node and Bun run their event loop on the main
    thread, and macOS requires that thread for the window.
- **The numbers allow it.** With the measured counter app, a button press round trip
  (event → Effect → commit back in Rust) takes **35–50 µs p50 and 0.1–0.4 ms p99** on Node or Bun
  over a Unix socket. In-process QuickJS takes **171 µs p50**, because V8 and JSC's JITs save more
  than the IPC hop costs. The 32 ms `HOLD_FRAME` budget has about 100× headroom for normal commits.
- **What it costs.** Startup to the first commit goes from **~25 ms (QuickJS) to ~50–60 ms**
  (Bun/Node, quiet machine). Memory goes from **1.2 MB of JS heap to 38 MB (Bun) or 54 MB (Node)
  RSS**. Packaged apps grow by **+22 MB (Bun) or +39 MB (Node)** compressed.
- **The TS adapter does not change.** A small host module installs the same `globalThis.__rune`
  bridge the QuickJS prelude installs. All `effect-rune/*` services still go to Rust, so they
  behave the same on every backend. The app can also use `node:*`, Bun APIs, `fetch` and npm
  packages.
- **Selection:** running `main.ts` with `bun` or `node` selects that runtime. `effect-rune run`
  keeps QuickJS as its default and accepts `--runtime bun|node`, or `"effectRune": { "runtime":
  "bun" }` in `package.json`, for watch mode and packaging.

## 1. Where the seam is today

```text
UI thread (Rune, main)                         effect-js thread (rquickjs)
EffectView::receive(Outbound) ◀── sink ────── prelude __rune.hello/commit (rquickjs-serde)
EffectView::text_changed → EventSender ─────▶ inbox → __rune.dispatch(Event)
Lives (shared map) ◀───────────────────────── __rune.setLive
HostFunctions (thread per call) ◀──────────── __rune.call / cancelCall → settleCall
Reloader::hot(app part) ─────────────────────▶ __rune.hot.begin/finish
```

`EffectRuntime` (crates/effect-rune-js) is the only part that knows the JS engine exists. Its
public surface is small: `start(script, options, sink: FnMut(Outbound))`, `events() ->
EventSender`, `lives() -> Lives`, `reloader()`, `shutdown()`.

- **Rust side:** `EffectView` and the runner see `Outbound` values and an `EventSender` and
  nothing else. Controlled inputs (`rev`), frame holds and error cards all live on the UI side.
- **TS side:** `RuneApp.run` only reads `globalThis.__rune` (the `NativeBridge` interface in
  `packages/effect-rune/src/index.ts`), and `RuneApp.runWith` already takes any transport.

A Node/Bun backend is therefore **a second implementation of that surface**, `RemoteRuntime`
(Rust: the far end of a socket), plus **a second implementation of the prelude's `__rune`**,
`node-host` (JS). Nothing between them changes.

## 2. Architecture

Two separate questions are involved:

1. **Same process or two processes?** Two. Rune in process (2.3) is rejected.
2. **Which process starts the other?** The JS process, except in packaged apps (2.2).

### 2.1 Two processes, JS in charge (recommended)

```text
node | bun  main.ts  (parent: the app)                effect-rune-runner  (child: the window)
  RuneApp.run → node-host                              main thread: Rune/winit, EffectView
    listen on socket, spawn runner --connect <path> ─▶ RemoteRuntime: connect
    __rune over the socket ◀── unix socket / pipe ──▶    reader thread: frame → Outbound → AppHandle
    Effect, npm, node:fs, Bun.*, inspector               EventSender: Event → frame
                                                          host calls: HostFunctions (thread per call)
```

**Why JS drives:**

- **It is the programming model people expect from a Node/Bun backend.** The app is an
  ordinary program: `bun main.ts`, `node --inspect main.ts`, `bun test`, `node --watch`, npm
  scripts, and the user's own `node`/`bun` version and flags. The window is a resource the
  program opens, the way Playwright opens a browser.
- **Fewer moving parts in development.** Today `effect-rune run` is already a Node program that
  spawns the runner. With JS in charge, that program also hosts the app (section 5), so there
  are two processes, not CLI → runner → runtime.
- **Debugging and tooling attach to the process the user started.** `--inspect`, `--cpu-prof`,
  environment variables and `process.argv` need no pass-through flags.
- **Room to grow.** A program that owns its windows can later open a second window (a second
  runner, or a multi-window runner), keep running in the background after a window closes, or
  run headless in tests.

**Lifecycle in both directions:**

- **macOS main thread:** nothing changes. The runner keeps its main thread and winit's `run_app`,
  and Node/Bun keep theirs.
- **The user closes the window.** The runner sends `shutdown`, waits up to
  `Options::shutdown_timeout` for the host to finish, and exits. The host calls `__rune.close()`, so Effect finalizers run, and `RuneApp.run`'s promise resolves.
  The process then exits when its event loop is empty, like any Node program (an app that keeps
  a server open keeps running).
- **The JS side crashes.**
  - Uncaught errors are caught by the host, which sends them as `failed` frames. The window shows
    the existing error card. Under watch the host stays alive for the next rebuild.
  - A hard crash (`process.exit`, a fatal error, SIGKILL) closes the socket and the runner's
    stdin, which is a pipe from the host. The runner closes the window and exits, so no orphan
    window is left. The crash itself is printed in the terminal that started the app, where the
    JS process's own stderr goes.
- **The runner crashes.** The host sees EOF, runs `close()`, and `RuneApp.run` fails with a
  `RunnerExited` error carrying the runner's stderr tail.
- **An infinite loop in JS** no longer freezes anything. The frame hold expires and the UI keeps
  drawing. Closing the window then times out on `shutdown`, and the runner exits anyway.
- **Windows/Linux:** a Unix socket on Linux. On Windows, a named pipe
  (`\\.\pipe\effect-rune-<pid>-<rand>`): `node:net` listens on it by path in Node and Bun, and
  Rust connects with the `interprocess` crate. Loopback TCP with a token is the fallback
  (measured slower, see below, but still far inside budget).

### 2.2 The exception: packaged apps launch Rust first

On macOS the process that owns the window should be the bundle's main executable
(`CFBundleExecutable`):

- **Dock icon and activation:** LaunchServices waits for the launched process to check in with
  the window server.
- **Notification identity:** `rune-notify` reads it from the main bundle.
- **Signing and Gatekeeper:** checked against the main executable.

A Node process as the main executable that never opens a window, with a GUI helper sharing its
bundle ID, is outside what LaunchServices expects. It may work, but it is unverified, and
Electron avoids it by being the GUI process itself. So `effect-rune package` makes the runner
the main executable:

- The runner starts the bundled JS with `EFFECT_RUNE_SOCKET=<path>`.
- `node-host` sees that variable and connects to it instead of spawning a runner.
- Everything after the handshake is identical.

In this direction, a JS crash shows the error card (packaged apps do not restart the JS), and
closing the window shuts the JS down with the same `shutdown` frame.

On Windows and Linux, either direction works. Using one packaged layout everywhere keeps the
code and tests in one shape. If the user prefers JS-first in packaged apps too (macOS included),
a spike can check LaunchServices behavior; see open question 1.

### 2.3 Rune in process as a Node-API addon (napi-rs): rejected

The question is not who drives; this option drops the second process.

- **Main thread conflict.** On macOS, winit must create its `EventLoop` on the main thread and
  then block in `run_app` (the Cocoa run loop). The main thread of `node`/`bun` is the JS event
  loop. There are three ways around this, all bad:
  1. Block it. JS then runs only in `worker_threads`, which limits modules and native addons,
     and `process` and stdin are owned by a blocked thread.
  2. Use winit's `pump_app_events` from a JS timer. Rune's `App` owns the event loop and does not
     expose pumping (a Rune fork). macOS live resize and menu tracking run nested modal loops
     that starve JS. Polling costs CPU even when idle.
  3. Electron-style libuv↔CFRunLoop integration: a large native project for each OS.
- **No crash isolation.** A wgpu or driver fault, a Rust panic across FFI, or a Node `abort()`
  takes down the other side too.
- **Builds:** another native artifact (about 34 MB, as large as the runner) per platform. Bun's
  Node-API support is broad but not complete.
- **Gain: about 20–30 µs per event**, the whole transport floor measured below. Every
  interaction already round-trips in 35–50 µs, so there is nothing worth winning.

## 3. Transport and latency

### What replaces the in-process channel

| Today (QuickJS) | Node/Bun backend |
| --- | --- |
| `mpsc` inbox + `rquickjs-serde` conversion | one socket, `u32 LE length + JSON body` frames |
| `sink(Outbound)` on the `effect-js` thread | reader thread: decode → same `sink(Outbound)` |
| `EventSender` → inbox | `EventSender` → serialize → socket write (one writer, under a mutex) |
| `settleCall` from the host-call thread | `reply` frame |

Envelope: `{"t": "<kind>", "v": <payload>}`, where the payloads are the existing ts-rs types
(`Hello`, `Commit`, `Event`) plus four small structs that move into `protocol.rs`.

| JS → Rust | Rust → JS |
| --- | --- |
| `hello`, `commit`, `failed { message, stack }` | `event` |
| `call { id, name, args }`, `cancel { id }` | `reply { id, ok, value }` |
| `live { name, value }`, `log { level, line }` | `shutdown` |

`PROTOCOL_VERSION` goes to 4 because the envelope is new, even though `Hello`, `Commit` and
`Event` are unchanged. The QuickJS path keeps passing structs in memory. The envelope types only
cross the socket.

### Measured (spike: `spikes/node-transport`)

The spike was run on an M-series Mac with release builds, Node 24.22.1 and Bun 1.3.1, against
the production counter bundle (227 KB). Each figure is 1000 presses after 50 warm-up presses, in
two runs. "Press → commit" is measured in Rust: the time from `EventSender::send` until the
decoded `Commit` with matching `replies_to` arrives on the reader thread.

**Real app (Effect runs, one 218-byte commit per press):**

| Backend | Transport | Encoding | p50 | p90 | p99 |
| --- | --- | --- | --- | --- | --- |
| QuickJS, in process (today) | channel | serde in memory | **171–175 µs** | 214–224 µs | 305–320 µs |
| Node | stdio | JSON | 35–38 µs | 59–62 µs | 123–145 µs |
| Node | **Unix socket** | **JSON** | **34–36 µs** | 59–65 µs | 112–169 µs |
| Node | Unix socket | MessagePack | 38–40 µs | 66–71 µs | 134–169 µs |
| Node | TCP loopback | JSON | 61–66 µs | 125–148 µs | 192–406 µs |
| Bun | stdio | JSON | 49–61 µs | 87–126 µs | 749–1107 µs |
| Bun | **Unix socket** | **JSON** | **48 µs** | 84–85 µs | 179–292 µs |
| Bun | Unix socket | MessagePack | 50–54 µs | 81–96 µs | 191–418 µs |
| Bun | TCP loopback | JSON | 69–72 µs | 131–147 µs | 223–308 µs |

Decoding the reply in Rust (`serde_json` into `Commit`) takes 1–2 µs p50.

**Transport floor and large commits (echo peer, no Effect, Unix socket):**

| Reply commit | Encoding | Node p50 | Bun p50 | of which Rust decode |
| --- | --- | --- | --- | --- |
| 1 record, 204 B | JSON | 17 µs | 15 µs | 1 µs |
| 1000 records, 141 KB | JSON | 1.26 ms | 1.09 ms | 0.63 ms |
| 1000 records, 101 KB | MessagePack | 1.31 ms | 1.16 ms | 0.47 ms |
| 10 000 records, 1.43 MB | JSON | 12.1 ms | 14.7 ms | 6.7 ms |
| 10 000 records, 1.01 MB | MessagePack | 12.8 ms | 13.2 ms | 5.1 ms |

The counter's mount commit (18 records) is 2.6 KB as JSON and decodes in Rust in 70–160 µs
(first decode, cold).

#### Conclusions

- **JSON over a Unix socket.** MessagePack saves about 28% of the bytes and 25% of the Rust
  decode, but the JS-side encode cancels that out end to end. JSON costs no extra dependency, can
  be read in a socket dump, and is already the shape of the ts-rs types. Revisit only if a real
  app commits more than about 5k records per frame.
- **Not stdio.** It is as fast on Node, but Bun's tail latency is 3–5× worse, and stdout must
  stay free for the app's `console.log`.
- **Not TCP** unless needed (Windows fallback): about 2× the p50 and a token to manage.
- **Frame sync is not at risk.** `hold_frame(32 ms)` waits for the reply to an input event, and
  typical replies arrive in under 0.5 ms at p99. Even a 1000-record commit (1.1–1.3 ms) fits
  many times over. Only a 10k-record commit (12–15 ms) uses a real share of the budget, and that
  is slow on QuickJS too.
- **Controlled-input revisions work unchanged.** Events and commits each travel one ordered
  stream, `rev` is assigned on the UI thread, and the adapter already reconciles asynchronously.
  The transport adds latency (microseconds) but never reorders.

**Startup to first commit** (spike direction: runner spawns JS) is measured from spawn to the decoded mount commit, on a quiet
machine:

| | QuickJS | Node | Node + `NODE_COMPILE_CACHE` | Bun |
| --- | --- | --- | --- | --- |
| First commit | 23–25 ms | 53–62 ms | not measured quiet | 44–52 ms |
| of which bundle eval (JS side) | ~15 ms | 14–16 ms | 11–13 ms | 20–22 ms |
| under heavy load (load avg 180) | 24–48 ms | 87–178 ms | 73–136 ms | 88–162 ms |

Bare process start (`-e 0`) takes 60–80 ms for Node and 20–30 ms for Bun under that load. The
host spawns the runner **before** importing the app, so window and GPU setup overlap with JS
evaluation.

**Memory:** after mounting the counter, Node uses 54 MB RSS (43 MB idle, 5 MB heap) and Bun
38 MB (21 MB idle, 2.4 MB heap). QuickJS uses 1.2 MB of heap inside the runner's process.

**Targets** for the implementation (M-series, release, counter-class app):

- Press → commit: p50 ≤ 100 µs and p99 ≤ 1 ms over the socket, for commits under 100 records.
- Commits under 2k records never exceed 5 ms.
- Startup: first commit ≤ 80 ms from spawn on a quiet machine. The first frame must not
  regress, because it shows the loading/empty surface while JS starts.
- JS crash → error card in ≤ 100 ms. Window close → both processes gone in ≤ `shutdown_timeout`.

## 4. TS side

### Same adapter, a new host module

`packages/effect-rune/src/node-host.ts` (Node ≥ 22, Bun ≥ 1.2) is the Node/Bun counterpart of
`crates/effect-rune-js/src/prelude.js`. Its core exists in the spike as `peer.mjs`.

1. **Bootstrap.** When `RuneApp.run` runs under Node or Bun and finds no `__rune`, it loads
   `node-host`:
   - If `EFFECT_RUNE_SOCKET` is set (packaged app, or `effect-rune run`), the host connects to it.
   - Otherwise it listens on a fresh socket in a `0700` temp directory and spawns the runner
     (from `@just-be/effect-rune-<os>-<arch>`, or `EFFECT_RUNE_RUNNER`) with
     `--connect <path>` and the window options.
   - Window options come from `RuneApp.run`'s new `window` option, then
     `"effectRune"` in `package.json`.
2. **Bridge.** Install `globalThis.__rune`, the same `NativeBridge`: `hello`, `commit`,
   `call`/`cancelCall`, `setLive` and `hot`. The adapter sets `dispatch` and `close` as it does
   today.
3. **Hot reload.** Install the hot-reload registry. Move the `hot` object out of `prelude.js`
   into a shared `hot.js` that both runtimes load, so they cannot drift.
4. **Failures.** Report `uncaughtException` and `unhandledRejection` as `failed` frames. Stacks
   come out source-mapped (`--enable-source-maps` for Node; Bun does it natively).
5. **Shutdown.** On `shutdown` or socket EOF, `await __rune.close()`, then resolve the promise
   `RuneApp.run` returns.

`adapter.ts`, `command.ts` and `host.ts` stay as they are. `RuneApp.run` in `index.ts` gains the
branch above and returns a `Promise<void>` that settles when the window closes. Timers,
`TextEncoder`, `URL` and `AbortController` are native in Node and Bun, so `web.js` and the timer
heap are not loaded.

**Shipping JS for Node.** The library's `exports` point at `.ts` sources today. Bun runs those,
but Node refuses to strip types under `node_modules`. Checked with Node 24.22:
`ERR_UNSUPPORTED_NODE_MODULES_TYPE_STRIPPING`. So the npm package gains compiled `dist/*.js` +
`.d.ts` under a `"node"`/`"default"` export condition, and keeps `"bun"` → `src/*.ts`.

### Services: what goes native, what stays in Rust

**All `effect-rune/*` host functions keep going to Rust on every backend.** `RuneHttp`,
`RunePrefs`, `RuneFiles`, `RuneShell`, `RuneClipboard` and `RuneNotify` then behave identically
on QuickJS, Node and Bun. The ones that need the UI thread or the app's identity could not move
anyway:

| Service | Node/Bun backend | Why |
| --- | --- | --- |
| Clipboard, file/folder dialogs, notifications, `openUrl`/`openPath` | **Rust** (required) | need Rune's `AppHandle`/UI thread, the bundle identity (`rune-notify`) |
| Prefs (`RunePrefs`, `layerKeyValueStore`) | **Rust** (required) | one prefs file shared with Rust code and other backends |
| HTTP (`RuneHttp`) | Rust by default | the app may also use `fetch`/`HttpClient` from `@effect/platform-node`/`-bun` directly |
| Files (`RuneFiles`), shell (`RuneShell`) | Rust by default | the app may also use `node:fs`, `node:child_process`, `Bun.file`, `Bun.spawn` |
| Timers, `URL`, `TextEncoder`, `AbortController`, `crypto`, `fetch` | **native** | provided by the runtime, so no prelude |
| Logging | **native** `console` | the app's own stdout/stderr (dev); packaged, the runner pipes the JS process's output to `logs/` |

Not switching `RuneHttp` to `fetch` on the Node/Bun backends avoids behavior changing with the
backend: redirects, proxies, TLS roots and timeouts would differ between `ureq` and `fetch`.
Apps that want native I/O use the platform's Effect layers explicitly. That is the point of
choosing Node/Bun.

**Types:** `effect-rune init --runtime bun|node` writes `types: ["bun"]` or `["node"]` into
`tsconfig.json`. The QuickJS template keeps `types: []`, so `node:*` imports fail type checking
there, not at run time.

## 5. Developer experience

### 5.1 Running an app, choosing the backend

| Command | Runtime | Who starts whom |
| --- | --- | --- |
| `bun main.ts` / `node main.ts` | the one you ran | JS spawns the runner |
| `node --inspect main.ts`, `bun --inspect main.ts` | same, with the debugger | JS spawns the runner |
| `effect-rune run main.ts` | QuickJS (default, unchanged) | CLI spawns the runner |
| `effect-rune run main.ts --runtime bun\|node`, or `"effectRune": { "runtime": "bun" }` | Bun/Node | CLI re-execs itself under that runtime, so the CLI process is the app's host and spawns the runner |
| packaged app | what `package` was given | runner starts the JS (2.2) |

- `effect-rune run --runtime …` exists so that `--watch`, `--prod`, the window options and
  packaging work the same for all three runtimes, and so `package` knows which runtime to ship.
  Run directly, `bun main.ts` needs none of it.
- **Versions:** Node ≥ 22 and Bun ≥ 1.2 are checked at startup, failing with a clear message.
- **Main entry for Node/Bun apps:** `await RuneApp.run(App, {})`. The returned promise settles
  when the window closes, and the program can do anything before or after, such as reading
  config, starting a local server, or opening another window.

### 5.2 Bundling

- **quickjs:** unchanged (IIFE, platform neutral).
- **`bun main.ts` / `node main.ts`:** no bundling. Bun runs TS directly, and Node 22.18+/24
  strips types from the app's own files (the library comes as compiled JS, see section 4).
- **`effect-rune run --runtime bun|node` (dev):** esbuild with `platform: "node"`,
  `format: "esm"` and `packages: "external"`. Only the app's own modules are bundled, so
  `effect` and npm packages resolve from `node_modules`. That keeps one `effect` instance across
  hot reloads with no vendor split, and native addons keep working.
- **`--prod` and packaging:** everything is bundled except packages with native addons
  (`.node`), which are copied next to the bundle.

### 5.3 Hot reload (`--watch`)

With JS in charge, the watcher and the app live in the same process, so `reload` needs neither a
stdin line nor a relay through the runner:

- **The flow:** esbuild's watch (already a dependency) rebuilds the app part, then the host runs
  `hot.begin()`, `import(fileURL + "?v=<n>")` and `hot.finish()`. This query-string cache busting
  works in Node and Bun.
- **Restart without a new process.** A swap that fails, or a Model schema change, closes the
  mounted app, so its finalizers run, and imports the new bundle fresh. The window and the
  runner stay. Old module instances stay in memory until the process exits, which is acceptable
  in dev, and the host restarts the process after 50 such restarts.
- **Plain `node --watch main.ts` / `bun --watch main.ts`** also work. They restart the whole
  process, so the window reopens and the Model is lost. Watch mode through the CLI is the
  Model-preserving path.

### 5.4 Debugging

- `node --inspect main.ts` (Chrome DevTools, VS Code) or `bun --inspect main.ts` (debug.bun.sh,
  VS Code) attach to the app's own process. `--inspect-brk` works because the runner waits for
  the `hello` frame without a startup timeout when its parent is the JS.
- `effect-rune run --runtime node --inspect` passes the flag through when re-exec'ing.
- Source maps: Bun and Node map TS directly; bundles carry their maps.
- CPU profiles and heap snapshots are the runtime's own (`--cpu-prof`, Bun's `--inspect`
  profiler). None of this exists for QuickJS today.

### 5.5 Packaging (`effect-rune package`)

The runner is the bundle's main executable (section 2.2), so the Dock identity, `Info.plist`,
notification identity and signing keep working. The JS runtime goes in
`Contents/Resources/js/` (`resources\js\` on Windows), and the runner launches it with
`EFFECT_RUNE_SOCKET`:

| Runtime | What ships | Size (macOS arm64) | Notes |
| --- | --- | --- | --- |
| quickjs | runner only | 34 MB (16 MB compressed) | unchanged |
| **bun** | `bun build --compile --target=bun-<os>-<arch>` of the app (with `node-host`): one executable | **+58–61 MB (+22 MB compressed)** | cross-compiles for every desktop target from one host; embeds `.node` addons |
| node | official Node binary for the target (downloaded from nodejs.org, SHASUMS checked, cached) + `app.mjs` + native deps | **+117 MB (+39 MB compressed)** | plain files, not SEA: SEA only became a one-step build (`--build-sea`) in Node 25.5, and it cannot embed native addons |

- **Signing (macOS):** the runtime is signed with the hardened runtime and the JIT entitlements
  (`com.apple.security.cs.allow-jit`, `allow-unsigned-executable-memory`). The runner and the app
  bundle are signed as now, and the result must pass `codesign --verify --deep` and notarization.
- **Windows:** both binaries are Authenticode-signed.
- **iOS:** `package --target ios` refuses `runtime` other than `quickjs`.

## 6. Rust side

The new crate is `crates/effect-rune-remote`. It depends on `effect-rune` and on `effect-rune-js`
for `HostFunctions`, `Options` and `LogSink`.

```rust
pub struct RemoteRuntime { /* socket writer, reader thread, lives, calls, optional child */ }
impl RemoteRuntime {
    /// JS-first: the JS process is the parent and listens; connect to it.
    pub fn connect(path: &Path, options: Options, host: HostFunctions,
                   sink: impl FnMut(Outbound) + Send + 'static) -> io::Result<Self>;
    /// Packaged apps: listen, spawn the bundled JS with EFFECT_RUNE_SOCKET, accept.
    pub fn spawn(spawn: Spawn, options: Options, host: HostFunctions,
                 sink: impl FnMut(Outbound) + Send + 'static) -> io::Result<Self>;
    pub fn events(&self) -> EventSender;   // same type EffectView::connect takes
    pub fn lives(&self) -> Lives;
    pub fn shutdown(self);                 // send `shutdown`, wait, kill a spawned child
}
```

- `HostFunctions::start` becomes `pub`, so the remote runtime can run calls. Each call runs on
  its own thread as today. Cancellation drops the future, and its late reply is discarded.
- `Runner` holds `enum Js { QuickJs(EffectRuntime), Remote(RemoteRuntime) }`, picked from new
  arguments: `--connect <path>`, or `--spawn-js <bin> [args]` for packaged apps. Window options
  arrive as today's flags; the JS side builds them from `RuneApp.run`'s `window` option.
- Hot reload has no Rust part in remote mode (section 5.3), so `Reloader` stays
  QuickJS-only.
- `unsafe_code = "forbid"` still holds: sockets and `std::process` need no unsafe, and the
  `interprocess` crate (used for Windows pipes) is a dependency.

## 7. Risks and open questions

### Risks

- **Memory and size:** +38–54 MB RSS and +22–39 MB of download per app is the price. The doc and
  `init` should keep QuickJS as the default for small apps.
- **Startup:** about +25–35 ms quiet and about +60–130 ms under load. In JS-first, the host
  spawns the runner before importing the app, so window creation and JS evaluation overlap.
  Milestone N2 verifies this with Rune's `--snap` timing.
- **Two event loops:** an app that blocks Node's loop (sync I/O, long CPU) delays replies past
  32 ms, and keystrokes then render without waiting (the existing `rev` logic keeps them
  correct). This should be documented, with the same guidance as for QuickJS today.
- **Bun stdio tail latency** (p99 up to 1.1 ms) is one reason to use sockets. Keep an eye on Bun
  regressions in `node:net`, and pin the minimum version.
- **Windows named pipes in Bun** were not measured here (macOS only). They need a check in
  milestone N5 before committing to them; TCP loopback is the fallback.
- **Orphan windows:** if the JS parent is SIGKILLed, the runner relies on socket EOF and its
  stdin closing. Both are tested in N1.
- **Two launch directions** mean two bootstrap paths to test. They share everything after the
  handshake, and N1 tests both.
- **Native addons in packaged Node apps** must match the shipped Node ABI. Pin the Node version
  per app in `package.json` (`"effectRune": { "node": "24.x" }`).

### Open questions for the user

1. **Packaged apps:** keep the runner as the bundle's main executable (recommended, section
   2.2)? Or spike JS-first packaging on macOS, so that the same direction holds everywhere?
2. **Packaging a Node app:** ship the official Node binary (117 MB, exact dev/prod parity), or
   package every Node/Bun app with `bun --compile` (+22 MB compressed, cross-compiles, but a
   Node-dev app would run on Bun in production)? Recommendation: ship what the app chose.
3. **Should `RuneHttp`/`RuneFiles` switch to native implementations under Node/Bun?**
   Recommendation: no. Keep them in Rust for identical behavior, and point apps to the Effect
   platform layers.

## 8. Milestones

Each milestone is one crew thread and ends with `cargo fmt`, `cargo clippy` and `cargo test`
plus the checks listed.

| # | Scope | Verification |
| --- | --- | --- |
| **N1: Remote runtime core, JS-first** | `effect-rune-remote` crate (`RemoteRuntime::connect`/`spawn`, envelope types in `protocol.rs`, protocol 4); runner `--connect`; `node-host.ts` (listen, spawn runner, bridge, `failed`); host calls/cancel/replies; `Lives`; compiled `dist/` for Node; macOS + Linux sockets. Port the spike. | `bun examples/counter/main.ts` and `node …` open the window and count (`--snap --realtime`); headless Rust test drives counter and todo bundles through both directions under `node` and `bun` (skipped when not on `PATH`); crash tests (JS throws → error card; JS `process.exit(1)` or SIGKILL → runner exits; runner killed → `RunnerExited`; packaged direction: JS exits → error card); bench test asserts p50 < 200 µs |
| **N2: CLI and app ergonomics** | `RuneApp.run` `window` option and promise; `effect-rune run --runtime`, `package.json` field, version checks, re-exec under the chosen runtime; node/bun dev bundling; `init --runtime bun\|node` (tsconfig types). | `examples/todo-ts` runs and persists under all three runtimes; close test checks that finalizers ran and both processes exited; `init --runtime bun` passes `scripts/init-check.mjs` |
| **N3: Dev loop** | shared `hot.js`; in-process watch, reload and restart; `--inspect`/`--inspect-brk` through the CLI. | the `todo.rs` hot-swap tests ported to node and bun (Model kept on a view edit; a schema edit restarts with the window kept); `--inspect` test reads `http://127.0.0.1:<port>/json/list` |
| **N4: Packaging (macOS)** | runner `--spawn-js`; `package` with `bun --compile` / Node binary download+checksum; JIT entitlements; child logs to `logs/`. | package the counter for each runtime, launch the `.app`, take a snapshot; `codesign --verify --deep --strict`; report sizes |
| **N5: Windows + Linux** | named pipes (`interprocess`) with TCP fallback; release matrix; Windows packaging. | CI on `windows-latest` and `ubuntu-latest` runs the N1/N2 tests; spike numbers re-measured on both |

## Appendix: spike

`spikes/node-transport/` (not in the workspace) measured the runner-spawns-JS direction:

- `src/main.rs`: Rust side. Spawns the runtime, times the round trips, runs QuickJS in process
  for comparison.
- `peer.mjs`: the prototype of `node-host`.
- `make-fixtures.mjs`: builds the large commits for the echo runs.
- `rss.mjs`: memory measurement.

Who listens and who connects does not change the steady-state path (the same socket, the same
frames), so the latency numbers hold for JS-first. Startup in JS-first is the JS runtime's own
start, plus the runner's start overlapped with the app import. That is measured in N1.

Commands are in `spikes/README.md`. The heavy-load startup numbers were taken while other builds
were running (load average 180 on 10 cores); the quiet numbers come from the latency runs.
