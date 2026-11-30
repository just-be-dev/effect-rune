# effect-rune: design

Status: draft for review. No code yet beyond the throwaway checks in [`spikes/`](../spikes/README.md).

effect-rune lets you write a UI in TypeScript with [Effect](https://effect.website) v4 and
[`@effect/ui`](https://github.com/Effect-TS/ui) (components, Model, messages, Commands), and show it
in a native [Rune](https://github.com/anomalyco/rune) window. It is the Rune counterpart of
[effect-swiftui](https://github.com/tanvesh01/effect-swiftui):

| | effect-swiftui | effect-rune |
| --- | --- | --- |
| TS adapter (npm) | `effect-swiftui` | `effect-rune` |
| JS engine | JavaScriptCore (system) | QuickJS via `rquickjs` (bundled) |
| Native side | `EffectSwiftUI` Swift package | `effect-rune` Rust crate |
| Embed | `EffectSwiftUISurface(script:registrations:)` | `EffectSurface::new(script, registrations)` + `surface.view(cx)` |
| App-supplied views | `NativeViewRegistration` (Decodable props, Encodable events, SwiftUI view) | `Registration` (serde `Deserialize` props, `Serialize` events, Rune `El`) |

Versions this design was checked against: effect-swiftui `main` (pins `effect` 4.1.7 and
`@effect/ui` from `pkg.pr.new` at `82a1750`), Effect-TS/ui `85b64f6`, Rune `45e2375`, rquickjs 0.15.0
(quickjs-ng 0.18), boa_engine 0.22.

## 1. Architecture

Effect UI does not know about SwiftUI or Rune. Its renderer (`@effect/ui/Renderer`) diffs views and
drives a `Host<Node>`: `createElement`, `createText`, `setText`, `setProp`, `insertBefore`,
`remove`, `setEvents`, `commit`, and a few optional members. effect-swiftui's TS adapter implements
that `Host` on top of seven globals the Swift side installs in JavaScriptCore (`__suRoot`,
`__suCreate`, `__suInsert`, `__suRemove`, `__suSet`, `__suListen`, `__suOnClose`). Swift keeps a
mirror of the node tree and SwiftUI renders the mirror.

effect-rune keeps that split and swaps both ends:

```mermaid
flowchart LR
  subgraph TS["app bundle (TypeScript, built with bun/esbuild as one IIFE)"]
    C["@effect/ui components<br/>Model · Message · Command"] --> R["@effect/ui Renderer<br/>(diff, keyed children, lifetimes)"]
    R --> H["effect-rune adapter<br/>Host&lt;RuneNode&gt; + vocabulary h.*"]
  end

  subgraph JS["QuickJS (rquickjs), on the UI thread"]
    H -- "op batch per flush<br/>__rnCommit(ops)" --> B
    T["prelude: timers, console,<br/>performance, queueMicrotask"]
  end

  subgraph RS["effect-rune crate (Rust)"]
    B["Bridge<br/>decode ops"] --> M["Mirror tree<br/>NodeId → {kind, props, children, listening}"]
    M --> V["Builder: mirror → rune::El<br/>(memo per subtree version)"]
    REG["Registrations<br/>custom:name → fn(Props, Emit, children) → El"] --> V
    Q["Event dispatch"] -- "__rnDispatch(id, payload)<br/>then drain jobs + timers" --> JS
    CL["Clock: poll() runs due timers<br/>Tx::wake_at(next)"] --> JS
  end

  subgraph RUNE["Rune app"]
    V --> E["El tree from view(&S, cx)"]
    E --> L["layout (Taffy) · text · springs · GPU"]
    L -- "on_press / on_change / on_edit handlers<br/>(&mut S, &mut Tx)" --> Q
  end
```

Flow of one interaction (the same as effect-swiftui's, step for step):

1. Rune runs an element handler (say a button's `on_press_tx`) between frames with `&mut S` and a `Tx`.
2. The handler, which holds a `Weak` to the surface, calls `__rnDispatch(id, payload)` in QuickJS.
3. The adapter's listener hands the payload to Effect UI's `dispatch`; the component's `update`
   runs, Effect schedules the flush (a microtask or `setTimeout 0`).
4. The bridge drains QuickJS jobs and due timers before returning. The renderer's flush calls the
   host's `set`/`insert`/`remove`, the adapter collects them, and `commit` sends one batch.
5. Rust applies the batch to the mirror and bumps the version of each touched subtree. The handler
   returns `true`, so Rune re-runs `view`, which rebuilds only changed subtrees and commits them with
   the motion the `Tx` asked for (springs by default for presses).

Commands that outlive the event (an `Effect.sleep`, an HTTP call) leave a timer or a pending host
call; `poll` picks them up on later frames (section 3.4).

## 2. JS engine

### Requirements

- Runs Effect v4 and `@effect/ui` unmodified: ES2022+ (classes with private fields, generators,
  `WeakRef`/`FinalizationRegistry` optional), Promises with a microtask queue, `Symbol.for`,
  `globalThis`, `TextEncoder` (the effect-swiftui runtime polyfills it).
- We drive the event loop: the engine must let the host drain microtasks (`run jobs`) and must not
  own timers, so `setTimeout` can sit on Rune's frame clock.
- Sync, re-entrant calls from Rust into JS and JS into Rust on one thread, cheap enough to cross per
  event and once per flush.
- Builds for macOS first, then Windows, Linux, iOS (no JIT allowed), and fits the web story.
- Small and fast to start: a Rune hello-world is a few MB and opens in well under 100 ms.

### Options

| | rquickjs (quickjs-ng) | deno_core / rusty_v8 (V8) | Boa | JavaScriptCore (system) |
| --- | --- | --- | --- | --- |
| Effect v4 + @effect/ui | **Measured: works** (counter, scoped lifetimes, failure isolation) | Works (Deno/Node run Effect) | **Measured: counter works**, 4× slower eval | Works (effect-swiftui ships on it) |
| Binary cost | ~1 MB (spike binary 1.09 MB stripped) | Adds tens of MB per target; prebuilt `librusty_v8` archives per target (~90–100 MB for debug) | ~6–7 MB (spike 7.2 MB) | 0 on Apple, not available elsewhere (WebKitGTK on Linux only, nothing on Windows) |
| Startup (ctx + 182 KB bundle + first mount) | **36–38 ms** | not measured; a V8 startup snapshot should beat QuickJS | 150 ms | not measured |
| Event → patch | **0.16–0.21 ms** | not measured (JIT; expected faster) | 0.4–1 ms | not measured |
| Microtasks / timers | `Ctx::drain_jobs`, `Runtime::is_job_pending`; timers are ours | Full event loop (tokio), timers built in; harder to put on our clock | `Context::run_jobs`, job executor trait; timers are ours | Microtasks automatic; timers ours (as effect-swiftui does) |
| iOS | **Cross-compiles** to `aarch64-apple-ios` (checked, `bindgen` feature) | Possible only jitless; heavy build, not supported by deno_core upstream | Pure Rust, should work | System framework |
| Web (wasm32) | Possible (C → wasm), but pointless: the browser has a JS engine | No | Possible | n/a |
| Maintenance | quickjs-ng is active (bnoordhuis, saghul); rquickjs releases every few months | Deno team, very active, but V8 upgrades churn the Rust API and the build | Active, 95.6% test262, MSRV moves fast (0.22 needs Rust 1.91) | Apple |
| Build | `cc` only, ~10 s | Downloads a prebuilt V8 per target or a 30-min source build | Pure Rust, ~1 min release | Apple only |

Others considered and dropped: Hermes (built for React Native's JS, Rust bindings are not
maintained, would need its own Promise/microtask integration); SpiderMonkey via `mozjs` (Servo's
build, large and hard to cross-compile); Nova/Kiesel/Starlight-class engines (not complete enough
for Effect yet).

### Recommendation: rquickjs

rquickjs on quickjs-ng. It ran Effect v4.1.7 + `@effect/ui` unmodified in the spike (1 MB, 37 ms to
first mount, 0.2 ms per event), it lets Rust own the microtask drain and the timer clock, which is
what fits Rune's frame loop, and it builds for iOS with nothing but `cc`. V8 would be faster per
event but costs tens of MB of binary and a heavy build for no gain at UI-event scale. Boa works but is
4× slower to start and its MSRV runs ahead of stable.

Keep the engine behind a small Rust trait (`Engine`: eval, call global, drain jobs, register host
function) so we can:

- on **web**, skip QuickJS: run the bundle in the page's own JS engine and connect the adapter to
  the Rune wasm module through `wasm-bindgen`. The protocol (section 3) is the same, the transport
  is a `#[wasm_bindgen]` export instead of an rquickjs function.
- swap in V8 later if a heavy app needs JIT speed on desktop.

Precompile bundles to QuickJS bytecode (`rquickjs::Module::write`/`Ctx::compile`) at build time
once we see startup matter: it skips parsing the 180 KB bundle, which is most of the 37 ms.

## 3. Host-op protocol

### 3.1 Reuse or mirror effect-swiftui's?

Mirror the shape, do not share the globals. effect-swiftui's adapter is small (one file,
`src/swiftui.ts`, ~380 lines) and is tied to its SwiftUI vocabulary (`stack`, `row`, `button`,
`checkbox`, `slider`, `label`, `custom:*`), to `__su*` globals, and to JavaScriptCore specifics
(the `direct` JSValue path for small events). We copy its structure and semantics:

- opaque native nodes created by the host, one host per root;
- a `WeakMap<RuneNode, State>` in the adapter tracking kind, children, parent, listener;
- controlled values (`checked`, `value`) re-applied after a rejected edit;
- custom leaves and containers (`custom:<name>`) whose props are plain JSON, checked on the TS side;
- `__rnOnClose` for the surface's teardown and Scope release (effect-swiftui's `lifetime` fixture
  semantics: release finalizers run, even async ones, before the surface goes away).

And we change three things:

1. **Batching.** effect-swiftui calls into Swift once per op. Effect UI's `Host.commit` runs once at
   the end of each flush, so the adapter buffers ops and sends one `__rnCommit(batch)` per flush.
   One boundary crossing per flush instead of ~30 at mount; Rust applies the batch atomically, so
   the mirror is never seen half-patched.
2. **Node ids are integers allocated in JS**, not objects returned by the host. `create` no longer
   needs a round trip, which is what makes batching possible. The adapter keeps `RuneNode` opaque to
   app code (a frozen `{ id }`, as in the spike).
3. **Props are typed values, not strings.** effect-swiftui sends every prop as a string (`"true"`,
   `"0.4"`, JSON for shortcuts). We send JS values and decode them in Rust with serde.

### 3.2 Ops

```ts
type Op =
  | [0 /* create */, id: number, kind: string]            // "col", "row", "text", "button", "custom:Preset", ...
  | [1 /* text */,   id: number, value: string]           // createText / setText
  | [2 /* set */,    id: number, key: string, value: Json | undefined] // undefined removes the prop
  | [3 /* insert */, parent: number, id: number, before: number | null]
  | [4 /* remove */, id: number]                          // detaches; subtree freed when no longer referenced
  | [5 /* listen */, id: number, on: boolean]             // whether Rust should report events for this node

declare function __rnCommit(ops: ReadonlyArray<Op>): void
declare function __rnDispatch(id: number, payload?: unknown): void   // installed by the adapter, called by Rust
declare function __rnOnClose(release: () => Promise<void> | void): () => void
declare const __rnRoot: number                                       // always 0
```

Node `0` is the surface root. `kind` is checked against the vocabulary plus `custom:<name>` for
registered names; an unknown `custom:` name renders an error card in Rust (as rune-luau does for a
script that fails) rather than throwing in JS, so a missing registration is visible.

### 3.3 Serialization

Inside QuickJS, the batch crosses as a JS array that Rust reads with rquickjs's `FromJs`
(`Vec<Op>` with a hand-written `FromJs`, or `rquickjs-serde`). No JSON text in the hot path. Custom
`props` are converted from the JS value to `serde_json::Value` once per change and then to the
registration's `Props: DeserializeOwned` when the node is built; decoding errors render an error
card and log, as effect-swiftui logs `cannot decode props`.

On the web the same array crosses `wasm-bindgen` as a `JsValue` and is read with
`serde-wasm-bindgen`. Events go the other way as serde-serialized values (numbers, booleans,
strings, plain objects), never as JSON strings.

### 3.4 Threading and the event loop

Everything runs on Rune's UI thread, as effect-swiftui runs JavaScriptCore on the main actor:

- `rquickjs::Runtime` and `Context` are `!Send` by default; Rune element handlers and `view` run on
  the UI thread with `&mut S`; so the engine lives next to the state.
- **Events**: the handler calls into JS, then drains jobs (`Ctx::drain_jobs`) and runs due timers
  until nothing is runnable at the current clock, then applies the batch. All of that happens inside
  the handler, so the change commits in the same frame and gets the handler's `Tx` motion. The spike
  measured 0.16–0.21 ms for press → patched title.
- **Timers**: the prelude implements `setTimeout`/`setInterval`/`clearTimeout` on a timer heap keyed
  by Rune's frame clock (`Tx::clock()`). After each entry into JS, Rust asks for the next deadline and
  arms `Tx::wake_at(due)`. `AppSpec::poll` (or the surface's `poll`, which the app calls from its
  own) runs what is due. With nothing due it never enters JS, so an idle surface costs nothing.
- **Off-thread work** that Effect starts (HTTP, file IO) goes through host functions that complete
  from any thread and wake Rune with the `Waker` from `AppSpec::setup` / `AppHandle::update`, the
  way rune-luau's `async_function` + `Completer` do. The completion is queued and delivered to JS on
  the UI thread at the next `poll`.
- **Budget**: a watchdog via QuickJS's interrupt handler stops any single entry that runs longer
  than a configurable limit (rune-luau uses 250 ms CPU), logs the stack and leaves the surface on its
  last good tree. Memory limit via `Runtime::set_memory_limit` (spike used 64 MB; the counter uses
  1.2 MB).

A JS worker thread (engine on its own thread, batches sent to the UI thread through
`AppHandle::update`) stays possible because the protocol is already batch-shaped, but it costs a
frame of latency per event and makes controlled inputs race. Not planned unless profiling demands it.

## 4. Mapping host ops onto Rune

### 4.1 Rune's model, briefly

Rune is not retained-mode like SwiftUI's view graph and not a virtual DOM. The app owns plain state
`S`; `view(&S, &mut Cx<S>) -> El` builds an element tree whenever state changes; handlers run
between frames with `&mut S` and a `Tx`; Rune keeps layout, scroll, focus, springs and text state
across rebuilds by **key**. `rune::memo(id, version, build)` reuses a subtree whose version did not
change. rune-luau, Rune's own scripting layer, uses exactly this to put a foreign VM's UI into a
Rune app, and it is our closest template.

### 4.2 Mirror tree to `El`

```rust
struct Node {
    kind: Kind,                 // Col, Row, Text, Button, ..., Custom(Rc<Registration>)
    props: Props,               // typed per kind, plus Map<String, serde_json::Value> for custom
    children: Vec<NodeId>,
    parent: Option<NodeId>,
    listening: bool,
    version: u64,               // bumped on any change to this node or below
}
```

`apply(batch)` updates nodes and bumps `version` up the parent chain. `surface.view(cx)` walks from
the root and, for each node, returns `rune::memo(format!("rn:{surface}:{id}"), node.version, || build(node))`.
An unchanged subtree costs one hash lookup; a press that changes one label rebuilds one `El` path.

Every `El` gets `.key(...)`: the Effect UI key if the author set one (`h.row.key(id)`), else
`rn:{id}`. Effect UI already keeps a keyed node's id stable when siblings move, and the renderer
reuses node ids across patches, so node ids are stable keys and Rune's layout springs, focus and
scroll state stay with the right element.

### 4.3 Vocabulary

Start with effect-swiftui's set so its examples port directly, named for Rune where Rune differs,
and grow toward rune-kit:

| Tag (`h.*`) | Rune | Props | Events |
| --- | --- | --- | --- |
| `col`, `row` (alias `stack`) | `rune::col()`, `rune::row()` | layout and style (4.4) | `press`, `hover` |
| text children, `label` | `rune::text(..)` | `value`, text style | none |
| `button` | `rune_kit::Button` | `title`, `disabled`, `keyboardShortcut`, `focused` | `press` |
| `checkbox`, `switch` | `rune_kit::Checkbox`, `rune_kit::Switch` | `title`, `checked` (controlled) | `change: boolean` |
| `slider` | `rune_kit::Slider` | `value` (controlled), `min`, `max`, `step`, `accessibilityLabel` | `change: number` |
| `textField` (M2) | `rune::text_input(&TextEdit, style)` | `value` (controlled), `placeholder`, `secure` | `change: string`, `submit` |
| `scroll` (M2) | `El::scroll(..)` | axis, `stickBottom` | `scroll` (coalesced) |
| `list` (M3) | `El::virtualize(..)` / `virtual_rows` | `estimatedRowHeight` | `scroll` |
| `custom:<name>` | app registration (section 5) | JSON `props` | `event` |

Effect UI's `textParents` lists which tags may hold bare strings (`col`, `row`, `button`), as in
effect-swiftui.

**Controlled inputs.** Rune's text field edits a `TextEdit` the app owns, routed with
`on_edit(|s| &mut s.field)`. The mirror node owns that `TextEdit`; the handler lens points into the
surface's mirror (found through the `Weak` the handler holds, not through `S`). Edits go to JS as
`change`; when the Model rejects or rewrites the value, the next `set value` overwrites the
`TextEdit` text (keeping the caret clamped). This is effect-swiftui's `wanted/actual` logic moved
into Rust, where the edit actually lives.

### 4.4 Layout and styling

Props for layout map one-to-one onto rune-luau's `@rune/ui` prop names, which already cover Rune's
`El` builders and were designed for a dynamic language: `w`/`h` (points, `"full"`, `"40%"`),
`minW`..`maxH`, `grow`, `shrink`, `pad`, `px`..`pl`, `gap`, `align`, `justify`, `wrap`, `fill`,
`radius`, `border`, `opacity`, `clip`, `role`, `label`. Reusing these names (and, if Rune exposes it,
rune-luau's prop decoder) gives TS authors the same vocabulary as Luau authors and saves us a
second spec. In TS: `h.row.style({ gap: 8, pad: 16, fill: "surface" })`, typed by a `Style`
interface the npm package exports, with `style()` merging as OpenTUI's adapter does.

Colors are token names resolved against the `rune_kit::Kit` palette (`"surface"`, `"text"`,
`"accent"`), or `"#rrggbb"`. Kit controls take their theme from the `Kit` the app passes to the
surface, so a TS UI picks up `rune-theme-opencode` (or any theme crate) with no TS change.

### 4.5 Text

Text nodes become `rune::text(value)` with the inherited text style; `label` accepts `font`,
`size`, `weight`, `color`, `lines`, `align`. Rune shapes and wraps the text, so the adapter never
measures. Rich text (spans, links, markdown) is a later addition through rune-kit's `markdown`
component as a `markdown` tag.

### 4.6 Lists and keys

Effect UI's renderer does the keyed diff in JS and emits `insert`/`remove` with `before`, the same
ops effect-swiftui handles. We keep children as `Vec<NodeId>` and rebuild the `Vec<El>` for a
changed parent; Rune matches children by key. For long lists, `list` maps to `El::virtualize`: Rune
asks only for visible rows. M3 decides between (a) JS renders all rows and Rust virtualizes the
built `El`s (simple, fine to a few thousand rows), and (b) a windowed protocol where Rust reports the
visible range and JS renders only those rows (needs a small Effect UI component on the TS side).

### 4.7 Animation and springs

Do not animate in JS. Rune animates what changes between commits:

- layout changes spring by default after a press or key; `El::animate_layout` opts a node in for
  other changes;
- `enter`/`exit` transitions (`"fade slide-up:24 spring:0.25"`) and `matched` shared-element flights;
- per-commit motion via `Tx::motion(spring)`, `Tx::instant()`, `Tx::animated()`.

The adapter exposes these as props (`enter`, `exit`, `layout`, `matched`, same strings as
rune-luau) and, per message, an optional commit motion: `h.button.on("press", Msg.Next, { motion:
"snappy" })` maps to `Tx::motion` in the dispatching handler. Effect UI's `$.viewTransition` maps to
`Tx::animated()` for that flush (the host's optional `viewTransition` member). Reduced motion is
honoured by Rune.

## 5. Registration API (Rust)

The counterpart of `NativeViewRegistration`, typed with serde:

```rust
use effect_rune::{EffectSurface, Emit, Registration, Script};
use rune::{col, text, El};
use rune_kit::Kit;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct PresetProps { options: Vec<String>, selected: usize }

#[derive(Serialize)]
#[serde(tag = "_tag")]
enum PresetEvent { Selected { index: usize } }

fn preset_picker() -> Registration {
    Registration::leaf("PresetPicker", |props: &PresetProps, emit: Emit<PresetEvent>, kit: &Kit| {
        rune_kit::SegmentedControl::new(&props.options, Some(props.selected))
            // Kit handlers are generic over the app's state; Emit ignores it.
            .on_pick(move |_: &mut (), index, _tx| emit.send(PresetEvent::Selected { index }))
            .build(kit)
    })
}

fn card() -> Registration {
    Registration::container("Card", |props: &CardProps, _emit: Emit<()>, kit: &Kit, children: Vec<El>| {
        col().pad(16.0).radius(12.0).fill(kit.c.layer_01).children(children)
    })
}

struct App { effect: EffectSurface }

fn init() -> App {
    let script = Script::from_bytes(include_bytes!(concat!(env!("OUT_DIR"), "/counter.js")));
    App { effect: EffectSurface::new(script, [preset_picker(), card()]) }
}
fn view(s: &App, cx: &mut Cx<App>) -> El { s.effect.view(cx) }
fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool { s.effect.poll(now, tx) }
fn setup(s: &mut App, waker: Waker) { s.effect.set_waker(waker) }
```

- `Registration::leaf` / `::container` take `Props: DeserializeOwned + 'static` and
  `Event: Serialize + 'static`; the builder closure returns an `El`. Containers receive their Effect
  children already built. (The `&mut ()` in the sketch stands for the state type: Rune handlers are
  generic over `S`, so `Registration` builders are generic too and the surface instantiates them
  with the app's `S`, as rune-luau's `attach::<S>()` does.)
- `Emit<Event>` is `Clone + 'static`, holds a `Weak` to the surface and the node id, and works
  inside any Rune handler closure regardless of the app's `S`. `emit.send(ev)` serializes `ev`,
  dispatches it into JS, drains and applies, exactly like a built-in event. Sending after the node
  is gone is a no-op.
- Event shape: the TS side's `defineRuneView<Props, Event>(name)` decodes the payload with its own
  `Schema` if given, so the Rust `Serialize` and the TS `Schema` are the two halves of one contract.
  A shared JSON fixture test per example checks they agree (effect-swiftui has no such check).
- `EffectSurface::with_options(..)` adds: memory and time limits, a log sink, host modules
  (`register_async("fetchTrip", |args, completer| ..)` on the rune-luau `Host::async_function`
  model), and the `Kit`.
- `surface.view(cx)` is memoized on the surface version like rune-luau's `script.view`; a surface
  whose script failed to start renders an error card with the exception and stack.
- `surface.close()` (also on drop) calls the `__rnOnClose` releases and runs the JS loop until they
  settle or a timeout passes, mirroring effect-swiftui's `closeSurface`.

TS side:

```ts
import { component, defineRuneView, start } from "effect-rune"

const PresetPicker = defineRuneView<{ options: string[]; selected: number }, { _tag: "Selected"; index: number }>("PresetPicker")

h.col.style({ gap: 8 }).children(
  PresetPicker({ options, selected }, ev => Msg.Picked({ index: ev.index })),
  h.button.prop("title", `Count: ${model.count}`).on("press", Msg.Increment())
)
```

## 6. Package and crate layout

One repo (`just-be-dev/effect-rune`), a Cargo workspace and a Bun workspace side by side:

```
effect-rune/
├── Cargo.toml                 # [workspace] members = ["crates/*", "examples/*"]
├── package.json               # bun workspaces: ["packages/*", "examples/*"]
├── crates/
│   ├── effect-rune/           # the crate apps depend on: EffectSurface, Registration, Emit, vocabulary → El
│   ├── effect-rune-qjs/       # rquickjs engine, prelude, timers, watchdog (behind the Engine trait)
│   └── effect-rune-build/     # build.rs helper: bun build the TS entry → IIFE (→ QuickJS bytecode later), OUT_DIR
├── packages/
│   └── effect-rune/           # npm "effect-rune": Host<RuneNode>, vocabulary, defineRuneView/Container, runtime prelude types
├── examples/
│   ├── counter/               # port of effect-swiftui's counter (button, checkbox, slider, label, shortcut)
│   ├── presets/               # custom leaf registration (segmented picker)
│   ├── notebook/              # list + async Command + host module (port of effect-swiftui's NotebookSync)
│   └── kit-gallery-ts/        # every vocabulary tag, used by headless snapshot tests
├── spikes/                    # throwaway engine checks (exists)
└── docs/DESIGN.md
```

- npm: `effect-rune`, peer deps `effect ^4.1.7` and `@effect/ui` (pinned to the same `pkg.pr.new`
  build effect-swiftui uses until `@effect/ui` publishes). Subpath `effect-rune/runtime` for the
  polyfills effect-swiftui ships in `runtime.js` (`TextEncoder` etc.).
- crates: `effect-rune` (re-exports the engine crate's types it needs), `effect-rune-qjs`,
  `effect-rune-build`. `effect-rune` features: `kit` (default, rune-kit controls), `watch`
  (rebuild and reload the bundle on save), `web` (wasm-bindgen transport instead of QuickJS).
- Rune is not on crates.io (its crates are `0.0.1`, and `rune-core` on crates.io is a different
  project), so we depend on it by git rev, pinned in the workspace `Cargo.toml`, and our crates stay
  `publish = false` until Rune publishes.
- Toolchain: Rune pins Rust 1.99.1 in `rust-toolchain.toml`; we pin the same.
- Examples build their TS with `effect-rune-build` from `build.rs`, so `cargo run -p counter` is
  the one command (bun must be on PATH; mise installs both).

## 7. Plan

### Milestones (macOS first)

| # | Goal | Done when |
| --- | --- | --- |
| M0 | Workspace skeleton | Cargo + bun workspaces, Rune git dep builds, CI (fmt, clippy, test, `bun test`, typecheck) on macOS. |
| M1 | Counter on macOS | `effect-rune-qjs` with prelude, timers on the frame clock, watchdog; `effect-rune` mirror tree, batch apply, `col`/`row`/text/`label`/`button`/`checkbox`/`slider`; npm adapter with batching; `examples/counter` matches effect-swiftui's counter. Tests: headless Rune `Runtime` presses the button and reads the tree; Rust unit tests for batch apply; TS tests for the adapter against a fake bridge. |
| M2 | Real apps | Registrations (leaf + container, typed events), `textField` with controlled `TextEdit`, `scroll`, style props, Kit tokens, error cards, `__rnOnClose` teardown, port of effect-swiftui's compatibility fixtures (`lifetime`, `failures`, `form`) as headless tests. `examples/presets`. |
| M3 | Async and lists | Host modules with off-thread completion via `Waker`, `examples/notebook`, `list` with virtualization, transitions/`matched`/commit motion props. Bytecode precompile if startup > 50 ms. |
| M4 | Dev loop | `watch`: rebuild bundle and reload the surface, keeping Model state through Effect UI's `hot` swap hook where it applies. |
| M5 | Windows, Linux | CI on both; nothing engine-specific expected. |
| M6 | iOS | rquickjs for `aarch64-apple-ios` (verified to compile), Rune's iOS shell; run counter on a simulator. |
| M7 | Web | `web` feature: bundle runs in the page, ops through `wasm-bindgen`, no QuickJS. |

### Risks

1. **`@effect/ui` is pre-release and moving.** effect-swiftui pins a `pkg.pr.new` build
   (`82a1750`); `Effect-TS/ui` main is already far ahead (`85b64f6`), and the `Host` interface is
   marked experimental with optional members added over time. Effect v4's own `main` has breaking
   changes after 4.1.7. Mitigation: pin both, port effect-swiftui's compatibility fixtures as our
   regression suite, keep the adapter small so upgrades are cheap.
2. **Rune is young and unpublished.** Git dependency on a fast-moving repo (`0.0.1`, large API
   surface, one main maintainer team), the toolchain pin (1.99.1) moves, and APIs we lean on
   (`memo`, handler lenses, `TextEdit`, rune-kit control builders) may change. Mitigation: pin a
   rev, touch Rune through one module (`build.rs` mapping) so upgrades are local, and ask upstream
   whether rune-luau's prop decoder can be shared.
3. **Two event loops on one thread.** Effect code that does CPU work or long synchronous loops
   blocks Rune's frame. JavaScriptCore has the same problem in effect-swiftui, but QuickJS is an
   interpreter, several times slower than JSC's or V8's JIT tiers on hot code. The watchdog keeps the UI alive
   but a heavy app may need a worker thread (protocol allows it) or V8 on desktop.

Smaller ones: controlled-text edge cases (IME composition while JS rewrites the value); the web
target needs a different transport and its own tests; Boa/V8 fallback would need its own prelude
work; the spike's QuickJS needs `IPHONEOS_DEPLOYMENT_TARGET` set or the iOS link fails.

### What complicates this, by project

- **effect-swiftui**: no batching (one call per op); props are strings; no TS↔native event
  contract check; its adapter is one file with SwiftUI-specific logic mixed in, so we mirror rather
  than import. Its `Tests/compatibility` fixtures are the best spec of expected lifetimes and
  failure behaviour, and we should port them early.
- **Effect UI**: `Host` is experimental; no published npm release yet (`pkg.pr.new` builds only).
- **Rune**: no crates.io release; handlers are generic over the app's `S`, so the surface must
  reach its own data through captured `Weak` handles (rune-luau shows the pattern); text inputs need
  app-owned `TextEdit`s, which we host inside the mirror; Rune's own scripting story is Luau, so
  upstream may see a JS bridge as out of scope and not keep APIs stable for it.

### Open questions for you

1. **Vocabulary**: copy effect-swiftui's small tag set and grow it, or expose rune-kit's components
   as tags from the start (bigger surface, more to keep in sync with Rune)?
2. **Shell**: library-only (you embed `EffectSurface` in your own Rune app, like
   `EffectSwiftUISurface`), or also a zero-Rust runner (`effect-rune run app.ts` opens a window)?
3. **Web priority**: is the browser target (M7) wanted at all, given the TS could also run as a
   plain web app there?
4. **Engine trait**: OK to commit to QuickJS only for now, with the trait kept internal, or do you
   want V8 as a supported desktop option?
5. **Upstream**: should we ask the Rune maintainers to expose rune-luau's prop decoder, or own a
   copy of the prop names?
6. **Repo hygiene**: keep `spikes/` in the repo (current choice, small and documented) or drop it
   after review?

## Appendix: spike results

See [`spikes/README.md`](../spikes/README.md) for how to reproduce. Summary, release builds on an
M-series Mac, effect-swiftui bundles (Effect 4.1.7 + `@effect/ui@82a1750`, ~180–206 KB minified IIFE):

| | rquickjs 0.15 | boa_engine 0.22 |
| --- | --- | --- |
| Binary (stripped, spike + engine) | 1.09 MB | 7.2 MB |
| Context + prelude | ~2 ms | 1–7 ms |
| Eval + first mount, counter (31 host ops) | 36–38 ms | 152 ms |
| Press → patched title | 0.16–0.21 ms | 0.43–1.05 ms |
| JS heap after mount + 4 events | 1.17 MB | n/a |
| `lifetime` fixture: scoped acquire/release around root replacement, async finalizer with `Effect.sleep` | correct order (`acquire 1, release 1, acquire 2, …`) | not run |
| `failures` fixture: child Command dies | child replaced by `Child unavailable`, parent keeps running | not run |
| `aarch64-apple-ios` cross-compile | builds | not tried |
