# effect-rune: design

Status: draft for review, v2. No code yet beyond the throwaway checks in
[`spikes/`](../spikes/README.md).

effect-rune lets you write a UI in TypeScript with [Effect](https://effect.website) v4 and
[`@effect/ui`](https://github.com/Effect-TS/ui) (components, Model, messages, Commands), and show it
in a native [Rune](https://github.com/anomalyco/rune) window. It plays the role
[effect-swiftui](https://github.com/tanvesh01/effect-swiftui) plays for SwiftUI, but its design
follows Rune's model rather than effect-swiftui's. We use effect-swiftui to learn how `@effect/ui`
plugs into a non-DOM renderer (the `Host` interface, controlled values, scoped lifetimes, teardown);
its bridge, globals and threading are SwiftUI-shaped and we do not copy them.

| | effect-swiftui | effect-rune |
| --- | --- | --- |
| TS adapter (npm) | `effect-swiftui` | `effect-rune` |
| JS engine | JavaScriptCore, on the main actor | QuickJS via `rquickjs`, on its own thread |
| What crosses the bridge | one call per host op, props as strings | one `Commit` per flush: changed node records, as owned Rust data |
| Native side | Swift mirror tree rendered by SwiftUI | a plain-data `EffectView` in the Rune app's state, turned into `El` by the view function |
| App-supplied views | `NativeViewRegistration` (Decodable props, Encodable events) | `Registration` (serde props and events, builds an `El`), the same API the built-in Kit controls use |

Versions this design was checked against: effect-swiftui `main` (pins `effect` 4.1.7 and
`@effect/ui` from `pkg.pr.new` at `82a1750`), Effect-TS/ui `85b64f6`, Rune `45e2375`, rquickjs 0.15.0
(quickjs-ng 0.18), boa_engine 0.22.

## 1. Architecture

### 1.1 The two models we connect

**`@effect/ui`** keeps the Model, runs `update` and Commands as Effects, diffs views, and drives a
`Host<Node>` imperatively: `createElement`, `createText`, `setText`, `setProp`, `insertBefore`,
`remove`, `parentOf`, `nextOf`, `setEvents`, then `commit()` once at the end of each flush. The host
also declares `controlled` props (re-applied after a user edit the Model did not follow) and may
implement `viewTransition`, `unmounting` and `hot`.

**Rune** is a keyed tree rebuilt from plain view functions. The app owns state `S`;
`view(&S, &mut Cx<S>) -> El` runs when state changes; handlers run between frames with `&mut S` and
a `Tx` that says how the resulting commit moves (spring, instant, scroll, focus). Rune keeps layout,
focus, scroll, text and spring state across rebuilds by **key**, and `rune::memo(id, version, f)`
skips subtrees whose version did not change. Animation never re-runs the view: springs, enter/exit
presence and `Live` bindings advance on their own. Other threads change state with
`AppHandle::update(|s, tx| ..)`, which Rune runs on the UI thread in call order and commits with
that `Tx`'s motion. Today one thread does view, layout, animation and paint (`ARCHITECTURE.md`,
"Single-thread frame model"); `PLAN.md` §3 plans an app-side / render-thread split later.

So in Rune's terms, the UI an Effect program renders is **state**: a description of nodes that the
view function turns into `El`s, like any other Rune app's state. That is the whole design:

- the JS side reduces `@effect/ui`'s imperative host calls to a **record per changed node** and
  ships one `Commit` per flush;
- the Rust side keeps those records in an `EffectView` inside `S`, and the app's `view` calls
  `s.effect.view(cx)`, which builds `El`s with Rune primitives, Kit controls and app registrations;
- events go back as messages; JS never runs on Rune's UI thread.

This is the same split rune-luau (Rune's own scripting layer) uses to put a foreign VM's UI into a
Rune app, except that rune-luau's VM runs on the UI thread and ours does not.

### 1.2 Threads and data flow

```mermaid
flowchart LR
  subgraph JST["effect-js thread (owns QuickJS)"]
    C["@effect/ui components<br/>Model · update · Commands"] --> R["@effect/ui Renderer<br/>diff, keys, lifetimes"]
    R --> H["effect-rune adapter<br/>Host&lt;RuneNode&gt;: JS-side tree, dirty set"]
    H -- "commit(): Commit {upsert, drop, requests, motion}" --> ENC["encode to Rust types<br/>(rquickjs → serde)"]
    LOOP["event loop: recv_timeout(next timer)<br/>drain microtasks · run timers · host IO completions"] --> C
  end

  subgraph UIT["Rune UI thread (view · layout · animation · paint)"]
    S["app state S<br/>└ effect: EffectView&lt;S&gt;<br/>&nbsp;&nbsp;records · versions · TextEdits · Live handles"]
    V["view(&S, cx) → s.effect.view(cx)<br/>memo per node version"] --> EL["El tree → Taffy layout · text · springs · GPU"]
    S --> V
    EL -- "handlers: on_press, on_edit, kit on_change …" --> EV["EventSender (Send)"]
  end

  ENC -- "AppHandle::update(|s, tx| s.effect.apply(commit, tx))" --> S
  EV -- "Event {node, name, payload, rev}" --> LOOP
  ENC -. "Live::set (no view rerun)" .-> EL
```

One interaction:

1. The user presses a Kit button. Rune runs its handler on the UI thread. The handler sends
   `Event { node: 12, name: "press" }` on a channel (a few hundred ns) and calls
   `tx.hold_frame(..)` so the press and its reply can paint in the same frame. Rune's own press
   feedback (pressed state, `pressScale`) is local and immediate.
2. The `effect-js` thread wakes, calls the adapter's dispatch, `@effect/ui` runs `update` and
   schedules a flush; the loop drains microtasks and due timers.
3. The flush calls the host; the host marks nodes dirty; `commit()` turns the dirty set into a
   `Commit` of owned Rust values and posts it with `AppHandle::update`.
4. On the UI thread the update applies the commit to `s.effect`, bumps node versions, sets the
   `Tx` motion the commit asks for, and Rune re-runs `view`, rebuilding only changed subtrees.

The spike measured steps 1–3 (send event, wake the JS thread, dispatch, flush, send the batch back)
at **82 µs median, 129 µs p99** over 200 presses of the counter (`spikes/quickjs-effect`, binary
`threaded`). A 120 Hz frame is 8.3 ms.

Commands that outlive the event (an `Effect.sleep`, an HTTP call) keep running on the JS thread and
produce commits whenever they finish; the UI thread never polls JS.

## 2. JS engine

### Requirements

- Runs Effect v4 and `@effect/ui` unmodified: ES2022+ (classes with private fields, generators),
  Promises with a microtask queue, `Symbol.for`, `globalThis`, `TextEncoder` (polyfilled, as
  effect-swiftui's `runtime.js` does).
- We own the event loop: the host drains microtasks and runs timers, so the JS thread can block on
  its channel until the next event or timer deadline and use no CPU when idle.
- Embeddable on a thread we create, with cheap calls from Rust into JS and back.
- Builds for macOS first, then Windows, Linux, iOS (no JIT allowed), and fits the web story.
- Small and fast to start: a Rune hello-world is a few MB and opens in well under 100 ms.

### Options

| | rquickjs (quickjs-ng) | deno_core / rusty_v8 (V8) | Boa | JavaScriptCore (system) |
| --- | --- | --- | --- | --- |
| Effect v4 + @effect/ui | **Measured: works** (counter, scoped lifetimes, failure isolation, on a worker thread) | Works (Deno/Node run Effect) | **Measured: counter works**, 4× slower eval | Works (effect-swiftui ships on it) |
| Binary cost | ~1 MB (spike binary 1.09 MB stripped) | Adds tens of MB per target; prebuilt `librusty_v8` archives per target (~90–100 MB for debug) | ~6–7 MB (spike 7.2 MB) | 0 on Apple, not available elsewhere (WebKitGTK on Linux only, nothing on Windows) |
| Startup (ctx + 182 KB bundle + first mount) | **15–38 ms** (varies run to run on the same machine) | not measured; a V8 startup snapshot should beat QuickJS | 150 ms | not measured |
| Event → batch | **0.1–0.2 ms** in-thread, 0.08–0.13 ms round trip from another thread | not measured (JIT; expected faster) | 0.4–1 ms | not measured |
| Microtasks / timers | `Ctx::drain_jobs`, `Runtime::is_job_pending`; timers are ours | Full event loop (tokio), timers built in | `Context::run_jobs`, job executor trait; timers are ours | Microtasks automatic; timers ours (as effect-swiftui does) |
| Threading | `Runtime` is `!Send` without the `parallel` feature: create it on the JS thread and never move it (what the spike does) | One isolate per thread | `!Send`, same approach | Any thread, one at a time |
| iOS | **Cross-compiles** to `aarch64-apple-ios` (checked, `bindgen` feature) | Possible only jitless; heavy build, not supported by deno_core upstream | Pure Rust, should work | System framework |
| Web (wasm32) | Possible but pointless: the browser has a JS engine | No | Possible | n/a |
| Maintenance | quickjs-ng is active (bnoordhuis, saghul); rquickjs releases every few months | Deno team, very active, but V8 upgrades churn the Rust API and the build | Active, 95.6% test262, MSRV moves fast (0.22 needs Rust 1.91) | Apple |
| Build | `cc` only, ~10 s | Downloads a prebuilt V8 per target or a 30-min source build | Pure Rust, ~1 min release | Apple only |

Others considered and dropped: Hermes (built for React Native's JS, Rust bindings are not
maintained, would need its own Promise/microtask integration); SpiderMonkey via `mozjs` (Servo's
build, large and hard to cross-compile); Nova/Kiesel-class engines (not complete enough for Effect
yet).

### Recommendation: rquickjs

rquickjs on quickjs-ng. It ran Effect v4.1.7 + `@effect/ui` unmodified in the spike, including on a
dedicated thread with its own event loop (about 1 MB, under 40 ms to first mount, about 0.1 ms per
event), it lets Rust own the microtask drain and the timer clock, and it builds for iOS with nothing
but `cc`. V8 would be faster per event but costs tens of MB of binary and a heavy build for no gain
at UI-event scale; with JS off the UI thread, engine speed affects how soon a reply arrives, not
whether frames drop. Boa works but is 4× slower to start and its MSRV runs ahead of stable.

Keep the engine behind a small internal trait (`Engine`: eval, call global, drain jobs, register
host function) so we can:

- on **web**, skip QuickJS: run the bundle in a Web Worker in the page's own JS engine and post
  commits to the Rune wasm module on the main thread. The protocol (section 3) is the same; the
  transport is `postMessage` + `serde-wasm-bindgen` instead of a Rust channel.
- swap in V8 later if a heavy app needs JIT speed on desktop.

Precompile bundles to QuickJS bytecode (`rquickjs::Module::write`) at build time once startup
matters: it skips parsing the 180 KB bundle, which is most of the startup time.

## 3. Protocol

### 3.1 Design choice

`@effect/ui` dictates the JS-facing side (the `Host<Node>` interface). What crosses into Rust is
ours to choose, and Rune wants **state, not instructions**: its view function describes the whole
UI from data, and its diff, keys and motion do the rest. So the adapter does not forward host ops.
It keeps the node tree in JS (it needs it anyway: `parentOf`/`nextOf` must answer synchronously),
marks the nodes each flush touches, and at `commit()` sends their **full records**.

Why full records instead of an op stream:

- **Idempotent and order-free.** Applying a record replaces a node; children are an ordered id list,
  so there is no `insertBefore` sequencing to replay and nothing can be half-applied.
- **Matches what the view function needs.** Building an `El` needs a node's whole prop set; the
  record is exactly that, so `apply` is a map insert plus a version bump.
- **Cheap.** A flush touches few nodes; the counter's press touches 1–2. Mount sends every node
  once, as an op stream would.
- **Thread-friendly.** A commit is owned data (`Send`), applied atomically inside one
  `AppHandle::update`.

### 3.2 Types

Defined once in Rust with serde; TypeScript types are generated from them (`ts-rs` or `specta`) so
the two sides cannot drift.

```rust
/// JS → UI thread, one per @effect/ui flush.
struct Commit {
    seq: u64,
    upsert: Vec<NodeRecord>,      // new or changed nodes, full records
    drop: Vec<NodeId>,            // nodes no longer in the tree (subtrees listed in full)
    requests: Vec<Request>,       // focus(node), scroll_to(node, ..), scroll_to_end(node), blur
    motion: Motion,               // how Rune should animate this commit (section 4.7)
    replies_to: Option<EventId>,  // the input event that caused it, if any
}

struct NodeRecord {
    id: NodeId,                   // u32, allocated in JS, 0 = root
    kind: Kind,                   // Row, Col, Box, Text, Spacer, VirtualList, Registered(Name)
    key: Option<String>,          // the @effect/ui key if the author set one
    text: Option<String>,         // Text nodes
    style: Style,                 // typed layout/paint props (section 4.4)
    props: serde_json::Value,     // props for registered kinds, decoded by the registration
    on: EventMask,                // which events JS listens to (press, hover, change, scroll, …)
    children: Vec<NodeId>,
    controlled: Option<Controlled>, // value + the input revision it answers (section 4.3)
    live: Vec<(LiveProp, LiveId)>, // opacity/offset/scale/... bound to a JS-driven Live value
}

/// UI thread → JS.
struct Event {
    id: EventId,
    node: NodeId,
    name: &'static str,           // "press", "change", "submit", "hover", "scroll", or a registration's
    payload: serde_json::Value,   // registration events are serialized from the app's Event type
    rev: u64,                     // input revision, for controlled values
}
```

### 3.3 Encoding

On the JS thread, the adapter builds a plain JS object for the commit and Rust converts it to
`Commit` with `rquickjs-serde` (or hand-written `FromJs`) before it leaves the thread. No JSON text,
no strings for numbers and booleans. Registration props stay a `serde_json::Value` until the
registration decodes them into its own `Props` on the UI thread; a decode error renders an error
card in place of the node and logs the error.

Events go the other way as Rust values; the JS thread converts them to JS values (`IntoJs`) and
calls the adapter's dispatch. On the web, both directions are `postMessage` structured clones read
with `serde-wasm-bindgen`.

### 3.4 Threads and the event loop

- **`effect-js` thread** (one per `EffectRuntime`): creates the QuickJS runtime, evaluates the
  bundle, and loops: `recv_timeout(next timer deadline)` on its inbox (events, host IO completions,
  shutdown), dispatch, drain microtasks, run due timers, repeat until settled, then send at most one
  commit. Idle, it blocks and costs nothing. Timers use the thread's own monotonic clock;
  `performance.now()` reads the same clock.
- **UI thread**: never runs JS. It applies commits in `update`s (Rune guarantees call order), builds
  `El`s, runs handlers that only send events.
- **Host IO** (HTTP, files, app services): host functions the app registers; JS calls them, they run
  on Rune's task pool (`rune::task::spawn`) or the app's own threads, and complete by posting to the
  JS inbox. Calls that need app state go through `AppHandle::update` and post their result back.
- **Budget**: a long synchronous JS computation no longer freezes the window; it only delays
  replies. QuickJS's interrupt handler still stops runaway code past a configurable limit (rune-luau
  uses 250 ms) and logs the stack; the view keeps its last good commit. Memory limit via
  `Runtime::set_memory_limit` (the counter uses 1.2 MB of heap).
- **Teardown**: dropping the `EffectRuntime` (or closing the window) sends `Shutdown`; the JS thread
  runs the `onClose` releases (`@effect/ui` scope finalizers, including async ones, as effect-swiftui's
  `lifetime` fixture expects) until they settle or a timeout passes, then exits.

## 4. Mapping onto Rune

### 4.1 `EffectView<S>` and the view function

```rust
pub struct EffectView<S> {
    nodes: HashMap<NodeId, Node>,   // NodeRecord + version + local input state (TextEdit, optimistic value)
    events: Option<EventSender>,    // set by the runtime's first update
    registry: Rc<Registry<S>>,      // built-ins (Kit controls) + app registrations
    lens: fn(&mut S) -> &mut EffectView<S>,
    surface: u32,                   // distinguishes several surfaces in one app
}

impl<S: 'static> EffectView<S> {
    pub fn view(&self, cx: &mut Cx<S>) -> El;          // build from the root
    pub fn apply(&mut self, c: Commit, tx: &mut Tx);   // called from the runtime's update
}
```

`apply` replaces records, removes dropped ones, bumps `version` on each changed node and its
ancestors, applies `requests` through `Tx` (focus, scroll), and sets the commit's motion on `Tx`.
`view` walks from the root; each node becomes
`rune::memo(format!("fx{surface}:{id}"), version, || build(node))`, so a press that changes one label
rebuilds one path. Every `El` gets `.key(..)`: the author's key, else `fx{surface}:{id}`.
`@effect/ui` keeps a keyed node's identity when siblings move, so ids are stable keys and Rune's
springs, focus and scroll state follow the right element.

The `lens` lets handlers and Kit controls reach node-local state in `S` (a text field's `TextEdit`,
section 4.3), the way Rune code routes edits with `.on_edit(|s| &mut s.field)`.

### 4.2 Vocabulary: Rune's, not SwiftUI's

Tags are Rune's own building blocks, named and shaped the way rune-luau exposes them to Luau
(`ui.row`, `ui.col`, `ui.box`, `ui.text`, `ui.spacer`, `ui.virtualList`), so a Rune user reads the
same words in TS, Luau and Rust. Controls come from rune-kit and are not special: they are
registrations shipped in `effect-rune-kit`, built with the same API an app uses for its own views.

| `h.*` | Rune | Notes |
| --- | --- | --- |
| `row`, `col`, `box` | `rune::row()`, `rune::col()`, a layered box | layout/paint via `style` (4.4); `box` stacks children |
| text children, `text` | `rune::text(..)` | text style props; `{}`-interpolation stays in TS |
| `spacer` | `rune::spacer()` | |
| `virtualList` | `El::virtualize` / `virtual_rows` | section 4.6 |
| `scroll` (on `col`/`row`/`box`) | `El::scroll(ScrollSpec)` | `scrollY`, `stickBottom`, `onScroll` (coalesced) as in rune-luau |
| `kit.button`, `kit.iconButton` | `rune_kit::Button`, `IconButton` | `press` |
| `kit.checkbox`, `kit.switch` | `rune_kit::Checkbox`, `Switch` | controlled `checked`, `change: boolean` |
| `kit.slider` | `rune_kit::Slider` | controlled `value`, `range`, `step`, `change: number` |
| `kit.textField` | `rune::text_input(&TextEdit, ..)` via Kit's field | controlled `value`, `change: string`, `submit` |
| `kit.segmented`, `kit.select`, `kit.tabs`, … | rune-kit components, added as needed | each is one registration |
| `defineRuneView(name)` | app registration (section 5) | |

### 4.3 Controlled inputs across a thread

`@effect/ui` treats `checked`/`value` as controlled: the Model decides the value, and a user edit the
Model rejects must be put back. effect-swiftui does this synchronously in JS. Here the edit happens
on the UI thread and the Model answers a moment later, so we use revisions:

- The UI thread applies an edit locally at once (the `TextEdit` lives in the node, reached through
  the lens), so typing never waits for JS. It bumps the node's `rev` and sends `change` with it.
- Each commit's `controlled` field carries the value the Model wants and the `rev` it has seen.
- `apply` takes the Model's value only if it answers the latest local `rev`; a stale answer is
  ignored, because a newer `change` is already on its way and the Model will answer that one.
- If the Model's value differs from the edit (rejected or reformatted), the node takes the Model's
  value; for text, the caret is clamped into the new text.

IME composition is local to Rune's `TextEdit`; JS sees only committed text.

### 4.4 Layout and styling

`style` props use rune-luau's `@rune/ui` names, which already map Rune's `El` builders for a
dynamic language: `w`/`h` (points, `"full"`, `"40%"`), `minW`..`maxH`, `grow`, `shrink`, `pad`,
`px`..`pl`, `gap`, `align`, `justify`, `wrap`, `fill`, `radius`, `border`, `opacity`, `clip`,
`pressScale`, `role`, `label`, `cursor`. In TS: `h.row.style({ gap: 8, pad: 16, fill: "card" })`,
typed by a `Style` interface generated from the Rust `Style` struct. Colors are Kit palette tokens
(`"card"`, `"text"`, `"accent"`) or `"#rrggbb"`, resolved against the `Kit` the app passes in, so
a theme crate (`rune-theme-opencode`) restyles a TS UI with no TS change. Rune does layout (Taffy)
and measurement; JS never sees sizes.

### 4.5 Text

Text nodes become `rune::text(value)` with the inherited text style; `text` accepts `font`, `size`,
`weight`, `color`, `lines`, `align`. Rune shapes and wraps. Rich text later through rune-kit's
`markdown` as `kit.markdown`.

### 4.6 Lists and keys

`@effect/ui` does the keyed diff; we only see the resulting children order. `virtualList` maps to
Rune's virtual rows: Rune asks the view for the rows in view, and since `view` cannot call into JS,
JS sends records for every row (cheap data) and `virtual_rows(count, key, build)` builds `El`s only
for visible rows from those records in `&S`, with `virtual_rows_version` bumped when the row list
changes. That holds to tens of thousands of simple rows. Past that, a windowed mode where Rust
reports the visible range as an event and JS renders a window plus overscan; decided in M3 with a
benchmark.

### 4.7 Motion

Animation stays in Rune; JS describes intent:

- **Per node**: `enter`, `exit`, `matched` and `layout` style props, with rune-luau's strings
  (`"fade slide-up:24 spring:0.25"`), become Rune transitions, shared-element flights and layout
  springs.
- **Per commit**: `Commit.motion` sets the `Tx` in `apply`: `Default` (what Rune would do for the
  input that caused it: springs after a press), `Instant`, `Spring(name)`. `@effect/ui`'s
  `$.viewTransition` sets it for its flush through the host's `viewTransition` member, and a message
  can carry one (`.on("press", Msg.Next, { motion: "snappy" })`).
- **Continuous values**: a JS `Stream` or `SubscriptionRef` bound to `opacity`, `offset`, `scale`,
  `rotation`, `blur`, a text color or a range value becomes a Rune `Live` binding. The JS thread
  holds the `Live` handle and calls `Live::set` directly: no commit, no `update`, no view rerun;
  `Live` is thread-safe and wakes the window itself, and Rune samples it on the next frame (Rune's
  plan: "high-frequency values … never go through models"). Optional smoothing with `Live::smooth(spring)`.
- **Press-to-reply in one frame**: event handlers call `tx.hold_frame(max)` (Rune: "defers the
  upcoming redraw … while waiting for another thread's reply"). On macOS, Windows and Linux the
  reply usually lands in the same frame as the press. `hold_frame` is a no-op on iOS, web and
  headless; there the reply lands a frame later.

Reduced motion is Rune's job and needs nothing from us.

## 5. Registration API (Rust)

Built-in Kit controls and app views use one API:

```rust
use effect_rune::{Emit, Registration};
use rune::{col, El};
use rune_kit::{Kit, SegmentedControl};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct PresetProps { options: Vec<String>, selected: usize }

#[derive(Serialize)]
#[serde(tag = "_tag")]
enum PresetEvent { Selected { index: usize } }

fn preset_picker<S: 'static>() -> Registration<S> {
    Registration::leaf("PresetPicker", |p: &PresetProps, emit: Emit<PresetEvent>, kit: &Kit| {
        SegmentedControl::new(&p.options, Some(p.selected))
            .on_pick(move |_: &mut S, index, _tx| emit.send(PresetEvent::Selected { index }))
            .build(kit)
    })
}

fn card<S: 'static>() -> Registration<S> {
    Registration::container("Card", |_: &(), _: Emit<()>, kit: &Kit, children: Vec<El>| {
        col().pad(16.0).radius(12.0).fill(kit.c.layer_01).children(children)
    })
}
```

Wiring into an app:

```rust
struct State { effect: EffectView<State> }

fn init() -> State {
    let registry = Registry::kit().with(preset_picker()).with(card());
    State { effect: EffectView::new(registry, |s| &mut s.effect) }
}
fn view(s: &State, cx: &mut Cx<State>) -> El { s.effect.view(cx) }

fn main() {
    let app = App::new(AppSpec::new("Counter", (420.0, 320.0), init, view));
    let _js = EffectRuntime::spawn(
        Script::bytes(include_bytes!(concat!(env!("OUT_DIR"), "/counter.js"))),
        app.handle(),
        |s: &mut State| &mut s.effect,
    );
    app.run();
}
```

- `Registration::leaf` / `::container` take `Props: DeserializeOwned` and `Event: Serialize`; the
  builder returns an `El`. Containers get their Effect children already built.
- `Emit<Event>` is `Clone + Send`: the node id plus the runtime's `EventSender`. `emit.send(ev)`
  serializes `ev` and queues it for JS; it never touches `S`, so it works in any Rune handler
  (handlers are generic over `S`; the registration is too). Sending after the node is gone is
  dropped on the JS side.
- `EffectRuntime::spawn` starts the `effect-js` thread. Its first `update` installs the event sender
  in the `EffectView`; until the first commit the view shows nothing (or a placeholder the app
  chooses). Options: memory and time limits, a log sink, host functions
  (`.host_async("fetchTrip", |args| async { .. })`), bundle reload (M4).
- A script that throws on start, or dies later, renders an error card with the exception and stack
  in place of the surface, as rune-luau does.
- Several surfaces (windows, panels) are several `EffectView`s fed by one runtime or by one runtime
  each; one runtime per surface is the default.

TS side:

```ts
import { component, defineRuneView, h, kit } from "effect-rune"

const PresetPicker = defineRuneView<
  { options: string[]; selected: number },
  { _tag: "Selected"; index: number }
>("PresetPicker")

h.col.style({ gap: 8, pad: 16 }).children(
  PresetPicker({ options, selected }, ev => Msg.Picked({ index: ev.index })),
  kit.button.prop("label", `Count: ${model.count}`).on("press", Msg.Increment())
)
```

`defineRuneView` can take a `Schema` for the event; a fixture test per example serializes every
Rust event variant and decodes it with the TS schema, so the two halves of the contract are checked.

## 6. Package and crate layout

```
effect-rune/
├── Cargo.toml                 # [workspace] members = ["crates/*", "examples/*"]
├── package.json               # bun workspaces: ["packages/*", "examples/*"]
├── crates/
│   ├── effect-rune/           # EffectView, Registration, Registry, Emit, protocol types, El building
│   ├── effect-rune-js/        # EffectRuntime: effect-js thread, rquickjs, prelude, timers, host functions
│   ├── effect-rune-kit/       # rune-kit controls as registrations (Registry::kit())
│   └── effect-rune-build/     # build.rs helper: bun build TS entry → IIFE (→ bytecode later) into OUT_DIR
├── packages/
│   └── effect-rune/           # npm "effect-rune": Host<RuneNode>, h/kit vocabulary, defineRuneView, generated types
├── examples/
│   ├── counter/               # buttons, checkbox, slider, text, keyboard shortcut
│   ├── presets/               # app registration (segmented picker), container registration
│   ├── form/                  # text fields, controlled values, validation in the Model
│   ├── feed/                  # virtualList, async Commands, host functions, Live progress
│   └── gallery/               # every tag, used by headless snapshot tests
├── spikes/                    # throwaway engine checks (exists)
└── docs/DESIGN.md
```

- npm `effect-rune`: peer deps `effect ^4.1.7`, `@effect/ui` (pinned to the build we test until it
  publishes). Subpath `effect-rune/runtime` for the polyfills.
- crates: `effect-rune` does not depend on QuickJS (it only needs the protocol types and an
  `EventSender`), so the web build can use it with a worker transport; `effect-rune-js` is the
  native runtime. Features: `effect-rune-js/watch` (rebuild and reload the bundle on save).
- Rune is not on crates.io (its crates are `0.0.1`, and `rune-core` on crates.io is a different
  project): git dependency pinned to a rev in the workspace, our crates `publish = false` until Rune
  publishes. Toolchain pinned to Rune's (`1.99.1`).
- Examples build their TS from `build.rs` through `effect-rune-build`, so `cargo run -p counter` is
  the one command (bun on PATH; mise installs both).

## 7. Plan

### Milestones (macOS first)

| # | Goal | Done when |
| --- | --- | --- |
| M0 | Skeleton | Cargo + bun workspaces, Rune git dep builds, CI on macOS (fmt, clippy, test, `bun test`, typecheck), protocol types with generated TS. |
| M1 | Counter | `effect-js` thread with timers and teardown; adapter (`Host` → dirty set → `Commit`); `EffectView` apply + memoized view; `row`/`col`/`box`/`text`/`spacer`; Kit `button`/`checkbox`/`slider`; `hold_frame` on events. Tests: TS adapter against a fake transport; Rust apply/view unit tests; headless Rune run that presses the button and reads the element tree. |
| M2 | Real apps | Registrations (leaf, container, typed events, schema fixture test), `textField` with revisioned controlled values, `scroll`, full `style`, Kit tokens, error cards, focus/scroll requests, `examples/presets` and `examples/form`. Port effect-swiftui's `lifetime` and `failures` fixtures as headless tests. |
| M3 | Async, lists, motion | Host functions with off-thread completion, `virtualList` (+ benchmark to decide windowing), transitions, `matched`, commit motion, `Live` bindings, `examples/feed`. Bytecode precompile if startup > 50 ms. |
| M4 | Dev loop | `watch`: rebuild and reload the bundle, keeping Model state through `@effect/ui`'s `hot` hook where it applies. |
| M5 | Windows, Linux | CI on both; nothing engine-specific expected. |
| M6 | iOS | Runtime on `aarch64-apple-ios` (compile verified), Rune's iOS shell, counter on a simulator. |
| M7 | Web | Bundle in a Web Worker, commits over `postMessage`, `effect-rune` without QuickJS. |

### Risks

1. **`@effect/ui` is pre-release and moving.** effect-swiftui pins a `pkg.pr.new` build
   (`82a1750`); `Effect-TS/ui` main is already far ahead (`85b64f6`), and `Host` is marked
   experimental with members added over time. Effect v4's `main` breaks things after 4.1.7.
   Mitigation: pin both, port effect-swiftui's compatibility fixtures as our regression suite, keep
   the adapter small.
2. **Rune is young and unpublished.** Git dependency on a fast-moving repo (`0.0.1`, large API), a
   moving toolchain pin, and APIs we lean on (`memo`, `AppHandle::update`, `hold_frame`, `Live`,
   `TextEdit` lenses, Kit builders) may change. Rune's scripting story is Luau, so upstream may not
   keep APIs stable for a JS bridge. Mitigation: pin a rev, keep all Rune calls in `effect-rune`'s
   builder module, talk to upstream early.
3. **The async boundary.** With JS off the UI thread, every reply is a message: controlled inputs
   need the revision scheme (4.3) to be right, and on iOS and web, where `hold_frame` does nothing,
   a reply may land one frame after the press. Rune's local press feedback hides most of it, but a
   UI that changes structure on press can show one frame of the old state there.

Smaller: a commit records full nodes, so a node with a huge prop (a long text, a big array for a
registration) re-sends it on any change; split such data into children if it shows up. Boa/V8 fallbacks would need their own prelude work. The QuickJS iOS build needs
`IPHONEOS_DEPLOYMENT_TARGET` set or linking fails.

### What effect-swiftui taught us, and where we differ

- How `@effect/ui` drives a native host: a JS-side node tree for `parentOf`/`nextOf`, `controlled`
  props, `runsMounts`, custom leaves and containers with JSON-only props, `onClose` releasing scopes
  (with async finalizers) before the surface goes. All of that carries over.
- Its `Tests/compatibility` fixtures (`lifetime`, `failures`, `form`) are the best spec of expected
  behaviour; we port them.
- What we do differently, because Rune is not SwiftUI: JS off the UI thread, state records instead
  of host ops, Rune's vocabulary and Kit instead of SwiftUI's six tags, motion and continuous values
  handled by Rune.

### Open questions for you

1. **Shell**: library-only (you embed `EffectView` in your own Rune app), or also a zero-Rust runner
   (`effect-rune run app.ts` opens a window with the Kit registry)?
2. **Web priority**: is the browser target (M7) wanted, given the TS could also run as a plain web
   app there?
3. **Engine**: QuickJS only for now with the trait internal, or V8 as a supported desktop option?
4. **Upstream**: should we ask the Rune maintainers to expose rune-luau's prop decoder (`style`
   names → `El`) for reuse, or own a copy?
5. **Kit coverage**: which rune-kit components matter first beyond button, checkbox, switch, slider,
   text field and segmented control?
6. **Spikes**: keep `spikes/` in the repo or drop it after review?

## Appendix: spike results

See [`spikes/README.md`](../spikes/README.md) to reproduce. Release builds on an M-series Mac,
effect-swiftui bundles (Effect 4.1.7 + `@effect/ui@82a1750`, 180–206 KB minified IIFE). Times vary
by about 2× between runs on the same machine; ranges cover the runs we did.

| | rquickjs 0.15 | boa_engine 0.22 |
| --- | --- | --- |
| Binary (stripped, spike + engine) | 1.09 MB | 7.2 MB |
| Context + prelude | 0.6–2 ms | 1–7 ms |
| Eval + first mount, counter (31 host ops) | 15–38 ms | 152 ms |
| Press → patched title, same thread | 0.1–0.2 ms | 0.43–1.05 ms |
| Press → batch back, JS on its own thread (200 presses) | p50 82 µs, p99 129 µs | not run |
| JS heap after mount + 4 events | 1.17 MB | n/a |
| `lifetime` fixture: scoped acquire/release around root replacement, async finalizer with `Effect.sleep` | correct order (`acquire 1, release 1, acquire 2, …`) | not run |
| `failures` fixture: child Command dies | child replaced by `Child unavailable`, parent keeps running | not run |
| `aarch64-apple-ios` cross-compile | builds | not tried |
