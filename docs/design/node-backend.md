# Bun/Node backend for effect-rune

Status: proposal, December 2026. Covers desktop (macOS, Windows, Linux). iOS stays on QuickJS.

## TL;DR

- **Run the app's JS in a Node or Bun child process of the Rust runner**, speaking the existing
  protocol v3 types as length-prefixed JSON over a Unix socket (a named pipe on Windows). Do
  **not** load Rune into Node as a Node-API addon: Node and Bun own their main thread, and
  macOS requires that same thread for the window.
- **The numbers allow it.** With the measured counter app, a button press round trip
  (event → Effect → commit back in Rust) takes **35–50 µs p50 and 0.1–0.4 ms p99** on Node or Bun
  over a Unix socket. In-process QuickJS takes **171 µs p50**, because V8 and JSC's JITs save more
  than the IPC hop costs. The 32 ms `HOLD_FRAME` budget has about 100× headroom for normal commits.
- **What it costs.** Startup to the first commit goes from **~25 ms (QuickJS) to ~50–60 ms**
  (Bun/Node, quiet machine). Memory goes from **1.2 MB of JS heap to 38 MB (Bun) or 54 MB (Node)
  RSS**. Packaged apps grow by **+22 MB (Bun) or +39 MB (Node)** compressed.
- **The TS adapter does not change.** A small JS host module installs the same
  `globalThis.__rune` bridge the QuickJS prelude installs. All `effect-rune/*` services still go
  to Rust, so they behave the same on every backend. The app can also use `node:*`, Bun APIs,
  `fetch` and npm packages.
- **Selection:** `"effectRune": { "runtime": "bun" }` in `package.json`, overridden by
  `effect-rune run --runtime bun|node|quickjs`. QuickJS stays the default.

## 1. Where the seam is today

```
UI thread (Rune, main)                         effect-js thread (rquickjs)
EffectView::receive(Outbound) ◀── sink ────── prelude __rune.hello/commit (rquickjs-serde)
EffectView::text_changed → EventSender ─────▶ inbox → __rune.dispatch(Event)
Lives (shared map) ◀───────────────────────── __rune.setLive
HostFunctions (thread per call) ◀──────────── __rune.call / cancelCall → settleCall
Reloader::hot(app part) ─────────────────────▶ __rune.hot.begin/finish
```

`EffectRuntime` (crates/effect-rune-js) is the only part that knows the JS engine exists. Its
public surface is small: `start(script, options, sink: FnMut(Outbound))`, `events() ->
EventSender`, `lives() -> Lives`, `reloader()`, `shutdown()`. `EffectView` and the runner see
`Outbound` values and an `EventSender` and nothing else. Controlled inputs (`rev`), frame holds
and error cards all live on the UI side. The TS side is the same story: `RuneApp.run` only reads
`globalThis.__rune` (the `NativeBridge` interface in `packages/effect-rune/src/index.ts`), and
`RuneApp.runWith` already takes any transport.

A Node/Bun backend is therefore **a second implementation of that surface**, `ChildRuntime`,
plus **a second implementation of the prelude's `__rune`**, `node-host.mjs`. Nothing between
them changes.

## 2. Architecture: child process (recommended) vs Node-API addon

### (a) Runner spawns `node`/`bun` as a child process (recommended)

```
effect-rune-runner (main thread: Rune/winit)        node | bun  (child process)
  ChildRuntime ── unix socket / named pipe ──▶  node-host.mjs: __rune over the socket
    reader thread: frame → Outbound → AppHandle    import(app bundle) → RuneApp.run
    EventSender: Event → frame                     Effect, npm, node:fs, Bun.*, inspector
    host calls: HostFunctions (thread per call)
```

- **macOS main thread:** nothing changes. The runner keeps the main thread and winit's
  `run_app`, and the JS runtime keeps its own main thread and event loop.
- **Window lifecycle:** the runner owns the window, as it does now. On close it sends
  `shutdown`; the host calls `__rune.close()` (Effect finalizers run) and exits. The runner waits
  up to `Options::shutdown_timeout` and then kills the child.
- **Crashes are isolated, in both directions.**
  - If the child exits or the socket closes before `shutdown`, the runner turns that into
    `Outbound::Failed` with the tail of the child's stderr. The user sees the existing error
    card, and under `--watch` the existing "restart" path respawns the child.
  - If the runner dies, the socket reaches EOF, so the host runs `close()` and exits. It also
    exits when its stdin closes, as a second guard against orphaned children.
  - An infinite loop in JS no longer freezes anything. The frame hold expires and the UI keeps
    drawing. On window close the runner kills the child.
- **Windows/Linux:** a Unix socket on Linux. On Windows, a named pipe
  (`\\.\pipe\effect-rune-<pid>-<rand>`), which libuv/Node and Bun's `node:net` both open by path;
  Rust uses the `interprocess` crate. Loopback TCP with a token is the fallback (measured slower,
  see below, but still far inside budget).
- **Who spawns whom** is only a bootstrap detail. The same protocol supports a later
  "JS-first" mode, where `bun main.ts` or `node --inspect main.ts` starts the runner with
  `--connect <path>` (section 5.5).

### (b) Node-API addon (napi-rs) loading Rune in process (rejected)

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

| Today (QuickJS) | Child backend |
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
| `live { name, value }`, `log { level, line }` | `reload { path }`, `shutdown` |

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

**Conclusions**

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

**Startup to first commit** is measured from spawn to the decoded mount commit, on a quiet
machine:

| | QuickJS | Node | Node + `NODE_COMPILE_CACHE` | Bun |
| --- | --- | --- | --- | --- |
| First commit | 23–25 ms | 53–62 ms | not measured quiet | 44–52 ms |
| of which bundle eval (JS side) | ~15 ms | 14–16 ms | 11–13 ms | 20–22 ms |
| under heavy load (load avg 180) | 24–48 ms | 87–178 ms | 73–136 ms | 88–162 ms |

Bare process start (`-e 0`) takes 60–80 ms for Node and 20–30 ms for Bun under that load. The
runner should spawn the child **before** creating the window and GPU device, so the two overlap.

**Memory:** after mounting the counter, Node uses 54 MB RSS (43 MB idle, 5 MB heap) and Bun
38 MB (21 MB idle, 2.4 MB heap). QuickJS uses 1.2 MB of heap inside the runner's process.

**Targets** for the implementation (M-series, release, counter-class app):

- Press → commit: p50 ≤ 100 µs and p99 ≤ 1 ms over the socket, for commits under 100 records.
- Commits under 2k records never exceed 5 ms.
- Startup: first commit ≤ 80 ms from spawn on a quiet machine. The first frame must not
  regress, because it shows the loading/empty surface while JS starts.
- Child crash → error card in ≤ 100 ms. Window close → child gone in ≤ `shutdown_timeout`.

## 4. TS side

### Same adapter, a new host module

`packages/effect-rune/node-host.mjs` (plain JS, Node ≥ 22 and Bun ≥ 1.2, shipped in the npm
package) is the Node/Bun counterpart of `crates/effect-rune-js/src/prelude.js`. Its first 60
lines exist in the spike as `peer.mjs`:

1. Connect to `EFFECT_RUNE_SOCKET`. Install `globalThis.__rune`, the same `NativeBridge`:
   `hello`, `commit`, `call`/`cancelCall`, `setLive`, and `hot`; `dispatch` and `close` are set
   by the adapter.
2. Install the hot-reload registry. Move the `hot` object out of `prelude.js` into a shared
   `hot.js` that both runtimes load, so they cannot drift.
3. Report failures as `failed` frames: `uncaughtException`, `unhandledRejection`, and an import
   that throws. Stacks come out source-mapped (`--enable-source-maps` for Node; Bun does it
   natively).
4. `import()` the app bundle. On `shutdown`, `await __rune.close()` then `process.exit(0)`. On
   socket EOF or stdin close, do the same.

`adapter.ts`, `index.ts`, `command.ts` and `host.ts` stay as they are. Only the error message in
`RuneApp.run` changes ("needs the effect-rune runtime"). Timers, `TextEncoder`, `URL` and
`AbortController` are native in Node and Bun, so `web.js` and the timer heap are not loaded.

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
| Logging | **native** `console` | the runner pipes the child's stdout/stderr to the terminal (dev) or `logs/` (packaged) |

Not switching `RuneHttp` to `fetch` on the Node/Bun backends avoids behavior changing with the
backend: redirects, proxies, TLS roots and timeouts would differ between `ureq` and `fetch`.
Apps that want native I/O use the platform's Effect layers explicitly. That is the point of
choosing Node/Bun.

**Types:** `effect-rune init --runtime bun|node` writes `types: ["bun"]` or `["node"]` into
`tsconfig.json`. The QuickJS template keeps `types: []`, so `node:*` imports fail type checking
there, not at run time.

## 5. Developer experience

### 5.1 Choosing the backend

```jsonc
// package.json
"effectRune": { "runtime": "bun" }          // "quickjs" (default) | "bun" | "node"
```

- `effect-rune run main.ts --runtime node` overrides the `package.json` field.
- The runtime binary is `bun`/`node` from `PATH`, or `--runtime-path <bin>`, or
  `"effectRune.runtimePath"`.
- The CLI checks versions at start (Node ≥ 22, Bun ≥ 1.2) and fails with a clear message.
- The runner gets `--runtime <kind> --runtime-path <bin>`. Rune flags after `--` work as before.

### 5.2 Bundling

- **quickjs:** unchanged (IIFE, platform neutral).
- **bun/node, dev:** esbuild with `platform: "node"`, `format: "esm"`, `packages: "external"`.
  Only the app's own modules are bundled, and `effect` and every npm package resolve from
  `node_modules` at run time. That keeps one `effect` instance across hot reloads with no vendor
  split, and native addons keep working.
- **bun/node, `--prod` and packaging:** everything is bundled except packages with native addons
  (`.node`), which are copied next to the bundle.

### 5.3 Hot reload (`--watch`)

The CLI side does not change: esbuild watches and writes `reload` on the runner's stdin. The
runner forwards `reload { path }` to the host. The host runs `hot.begin()`, then
`import(fileURL + "?v=<n>")`, then `hot.finish()`. This query-string cache busting works in
Node and Bun. A swap that fails, or a change to a Model schema, takes the existing restart path:
kill and respawn the child, about 50 ms.

### 5.4 Debugging

- `effect-rune run --inspect[=port]` / `--inspect-brk` passes the flag to the child: `node
  --inspect` (Chrome DevTools, VS Code) or `bun --inspect` (debug.bun.sh / VS Code).
- `--inspect-brk` makes the runner wait for the first commit without a startup timeout.
- The bundle carries its source maps, so breakpoints land in `app.ts`.
- CPU profiles and heap snapshots are the runtime's own (`--cpu-prof`, Bun's `--inspect`
  profiler). None of this exists for QuickJS today.

### 5.5 Later: JS-first entry (optional)

When `RuneApp.run` finds no `__rune` under Node or Bun, it could create the socket itself, spawn
the runner from the platform package with `--connect <path>`, and serve the bridge in process.
Then `bun main.ts`, `bun --hot`-style tooling, `node --inspect main.ts` and test runners work
with no CLI in between. It uses the same protocol with the bootstrap reversed. This is a
separate milestone, and the user decides whether it is wanted (section 7).

### 5.6 Packaging (`effect-rune package`)

The runner stays the bundle's main executable, so the Dock identity, `Info.plist`, notification
identity and signing all keep working. The JS runtime goes in `Contents/Resources/js/`
(`resources\js\` on Windows):

| Runtime | What ships | Size (macOS arm64) | Notes |
| --- | --- | --- | --- |
| quickjs | runner only | 34 MB (16 MB compressed) | unchanged |
| **bun** | `bun build --compile --target=bun-<os>-<arch>` of node-host + app bundle: one executable | **+58–61 MB (+22 MB compressed)** | cross-compiles for every desktop target from one host; embeds `.node` addons |
| node | official Node binary for the target (downloaded from nodejs.org, SHASUMS checked, cached) + `app.mjs` + native deps | **+117 MB (+39 MB compressed)** | plain files, not SEA: SEA only became a one-step build (`--build-sea`) in Node 25.5, and it cannot embed native addons |

- **Signing (macOS):** the runtime is signed with the hardened runtime and the JIT entitlements
  (`com.apple.security.cs.allow-jit`, `allow-unsigned-executable-memory`). The runner and the app
  bundle are signed as now, and the result must pass `codesign --verify --deep` and notarization.
- **Windows:** both binaries are Authenticode-signed.
- **iOS:** `package --target ios` refuses `runtime` other than `quickjs`.

## 6. Rust side

The new crate is `crates/effect-rune-node`. It depends on `effect-rune` and on `effect-rune-js`
for `HostFunctions`, `Options` and `LogSink`.

```rust
pub struct ChildRuntime { /* child, writer, reader thread, lives, calls */ }
impl ChildRuntime {
    pub fn start(spawn: Spawn, options: Options, host: HostFunctions,
                 sink: impl FnMut(Outbound) + Send + 'static) -> io::Result<Self>;
    pub fn events(&self) -> EventSender;   // same type EffectView::connect takes
    pub fn lives(&self) -> Lives;
    pub fn reloader(&self) -> Reloader;    // generalize: a trait or enum over both runtimes
    pub fn shutdown(self);
}
pub struct Spawn { kind: Runtime /* Node | Bun */, bin: PathBuf, entry: PathBuf,
                   args: Vec<String> /* --inspect … */, env: Vec<(String, String)> }
```

- `HostFunctions::start` becomes `pub`, so the child runtime can run calls. Each call runs on its
  own thread as today. Cancellation drops the future, and its late reply is discarded.
- `Runner` holds `enum Js { QuickJs(EffectRuntime), Child(ChildRuntime) }` behind the same five
  methods, picked from `Config.runtime`.
- `unsafe_code = "forbid"` still holds: sockets and `std::process` need no unsafe, and the
  `interprocess` crate (used for Windows pipes) is a dependency.

## 7. Risks and open questions

**Risks**

- **Memory and size:** +38–54 MB RSS and +22–39 MB of download per app is the price. The doc and
  `init` should keep QuickJS as the default for small apps.
- **Startup:** about +25–35 ms quiet and about +60–130 ms under load. Overlapping the spawn with
  window creation must hide most of it. The milestone verifies this with Rune's `--snap` timing.
- **Two event loops:** an app that blocks Node's loop (sync I/O, long CPU) delays replies past
  32 ms, and keystrokes then render without waiting (the existing `rev` logic keeps them
  correct). This should be documented, with the same guidance as for QuickJS today.
- **Bun stdio tail latency** (p99 up to 1.1 ms) is one reason to use sockets. Keep an eye on Bun
  regressions in `node:net`, and pin the minimum version.
- **Windows named pipes in Bun** were not measured here (macOS only). They need a check in
  milestone N5 before committing to them; TCP loopback is the fallback.
- **Orphans:** a hard runner kill (SIGKILL) relies on the child seeing socket EOF and stdin
  closing. If tests still show orphans, the host also polls `process.ppid` once a second.
  `PR_SET_PDEATHSIG` would need `unsafe` in `pre_exec`.
- **Native addons in packaged Node apps** must match the shipped Node ABI. Pin the Node version
  per app in `package.json` (`"effectRune": { "node": "24.x" }`).

**Open questions for the user**

1. **JS-first entry** (`bun main.ts` opens the window, section 5.5): is it a goal, or is
   `effect-rune run --runtime bun` enough? Recommendation: build it after N3, because it makes
   Node/Bun feel native.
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
| **N1: Child runtime core** | `effect-rune-node` crate (`ChildRuntime`, socket transport, envelope types in `protocol.rs`, protocol 4); `packages/effect-rune/node-host.mjs`; host calls/cancel/replies; `Lives`; `failed` on crash/EOF; macOS + Linux sockets. Port the spike. | Headless test (like `tests/todo.rs`) drives the counter and todo bundles under `node` and `bun` (skipped when not on `PATH`); crash test (child `process.exit(1)` → `Outbound::Failed`); bench test asserts p50 < 200 µs |
| **N2: Runner + CLI** | `Config.runtime`, `--runtime`, `--runtime-path`, `package.json` field, version check; node/bun bundling (ESM, packages external); spawn before window; shutdown/kill timeouts; stdout/stderr forwarding; `init --runtime`. | `examples/todo-ts` runs and persists under all three runtimes (`--snap --realtime` screenshots); a close test checks that finalizers ran and the child exited; `init --runtime bun` passes `scripts/init-check.mjs` |
| **N3: Dev loop** | shared `hot.js`; `reload` over the socket; restart path; `--inspect`/`--inspect-brk`; source-mapped `failed` stacks. | The `todo.rs` hot-swap tests pass under node and bun (Model kept on a view edit, restart on a schema edit); `--inspect` test reads `http://127.0.0.1:<port>/json/list` |
| **N4: Packaging (macOS)** | `package` with `bun --compile` / Node binary download+checksum; JIT entitlements; logs to `logs/`. | Package the counter for each runtime, launch the `.app`, take a snapshot; `codesign --verify --deep --strict`; report sizes |
| **N5: Windows + Linux** | named pipes (`interprocess`) with TCP fallback; release matrix; Windows packaging. | CI on `windows-latest` and `ubuntu-latest` runs the N1/N2 tests; spike numbers re-measured on both |
| N6 (optional, after decision 1) | JS-first entry: `RuneApp.run` spawns the runner with `--connect`. | `bun examples/todo-ts/main.ts` and `node --inspect …` open the window; same headless tests driven from the JS side |

## Appendix: spike

`spikes/node-transport/` (not in the workspace):

- `src/main.rs`: Rust side. Spawns the runtime, times the round trips, runs QuickJS in process for
  comparison.
- `peer.mjs`: the prototype of `node-host.mjs`.
- `make-fixtures.mjs`: builds the large commits for the echo runs.
- `rss.mjs`: memory measurement.

Commands are in `spikes/README.md`. The heavy-load startup numbers were taken while other builds
were running (load average 180 on 10 cores); the quiet numbers come from the latency runs.
