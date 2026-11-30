# effect-rune: design

Status: draft for review, v5. No code yet beyond the throwaway checks in
[`spikes/`](../spikes/README.md).

effect-rune lets you write a UI in TypeScript with [Effect](https://effect.website) v4 and
[`@effect/ui`](https://github.com/Effect-TS/ui) (components, Model, messages, Commands), and show it
in a [Rune](https://github.com/anomalyco/rune) window. The TypeScript side is an `@effect/ui`
host; the Rust side is a Rune app that renders what that host commits. It ships three ways
(section 6): as a **library** you embed in your own Rune app, as a **runner** (`effect-rune run
app.ts`) for apps with no Rust, and on the **web**, where the bundle runs in a Web Worker and Rune
draws to a canvas.

| Part | What it is |
| --- | --- |
| npm `@just-be/effect-rune` | `Host<RuneNode>` for `@effect/ui`, the `h`/`kit` vocabulary, `defineRuneView`, the `effect-rune` CLI |
| JS runtime | QuickJS via `rquickjs` on its own `effect-js` thread; a Web Worker on the web |
| Bridge | one `Commit` per flush: the records of changed nodes, as owned Rust data |
| Rust side | a plain-data `EffectView` in the Rune app's state, turned into `El`s by the view function |
| App-supplied views | `Registration` (serde props and events, builds an `El`), the same API the built-in Kit controls use |
| Runner | prebuilt binary from npm: Kit controls, standard host services, no Rust needed |

Versions this design was checked against: `effect` 4.1.7, `@effect/ui` from `pkg.pr.new` at
`82a1750` (Effect-TS/ui main is at `85b64f6`), Rune `45e2375`, rquickjs 0.15.0 (quickjs-ng 0.18).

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

## 2. JS runtime: rquickjs

effect-rune runs the bundle in QuickJS (the quickjs-ng fork) through
[`rquickjs`](https://github.com/DelSkayn/rquickjs) 0.15, in the `effect-rune-js` crate. It runs
Effect v4.1.7 and `@effect/ui` unmodified, adds about 1 MB to the binary, and builds with `cc` alone
for macOS, Windows, Linux and iOS (no JIT, so nothing iOS forbids).

### What the bundle gets

The TS entry is bundled by `effect-rune bundle` (esbuild, section 6.2) into one IIFE (about 180 KB minified for the counter). Before
it runs, `effect-rune-js` evaluates a small prelude that gives Effect what a browser or Node would:

- `console.*` → the runtime's log sink (Rust `tracing` by default).
- `performance.now()` → the JS thread's monotonic clock.
- `setTimeout`/`setInterval`/`clearTimeout`/`clearInterval`, implemented as a timer heap in the
  prelude that the event loop runs (below). Effect's scheduler yields through `setTimeout(0)`, so
  timers must be cheap.
- `TextEncoder`/`TextDecoder` polyfills (QuickJS has neither).
- The bridge globals the adapter calls: `__rune.commit(commit)`, `__rune.call(name, args)` for host
  functions, and the adapter registers `__rune.dispatch(event)` for Rust to call.

No module loader, no `fetch`: IO goes through host functions the app registers.

### The `effect-js` thread

`rquickjs::Runtime` is `!Send` (we do not enable the `parallel` feature), so `EffectRuntime::spawn`
creates the thread first and builds the runtime and context on it; they never move. The thread's
loop:

```text
loop {
    settle:   drain microtasks (Runtime::is_job_pending / Ctx::drain_jobs)
              run due timers, repeat until no job is pending and no timer is due
    flush:    if the adapter produced a commit, convert it to Rust types and post it
              with AppHandle::update
    wait:     inbox.recv_timeout(next timer deadline), or recv() with no timers
    handle:   Event → __rune.dispatch, HostReply → resolve the pending Promise,
              Reload → re-evaluate (`--watch`), Shutdown → teardown and exit
}
```

Idle, the thread blocks on its inbox and uses no CPU. The spike runs this loop: 82 µs median,
129 µs p99 from sending a press to receiving the commit, over 200 presses.

### Limits and failures

- **Time**: `Runtime::set_interrupt_handler` checks a deadline per dispatch or timer callback
  (default 250 ms, like rune-luau's budget). Past it the callback is interrupted, the stack is logged,
  and the view keeps its last good commit.
- **Memory**: `Runtime::set_memory_limit` (default 64 MB; the counter uses 1.2 MB of heap).
- **Exceptions**: an uncaught error on start, or a dead runtime later, is sent as a `Commit` that
  marks the surface failed; the view shows an error card with the message and stack, as rune-luau
  does. Failures inside components are `@effect/ui`'s to isolate and never reach us.
- **Stack**: the thread gets an 8 MB stack and `Runtime::set_max_stack_size` slightly below it.

### Startup

Context and prelude take about 1 ms; parsing and running the 180 KB bundle to the first commit took
15–38 ms in the spike. Most of that is parsing, so M3 adds build-time precompilation to QuickJS
bytecode (`rquickjs::Module::write`, loaded with `Module::load`) if startup passes 50 ms. The window
opens without waiting: the `EffectView` shows a placeholder until the first commit.

### Building

`rquickjs` with features `futures` (Promise ↔ Rust future for host functions) and `bindgen` (needed
when cross-compiling, including iOS). The iOS build needs `IPHONEOS_DEPLOYMENT_TARGET` set, or
linking fails. On the web there is no QuickJS: the bundle runs in a Web Worker in the browser's own
engine and the same protocol travels over `postMessage` (section 7), so `effect-rune` itself does not
depend on `rquickjs`.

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
/// JS → UI thread, once at startup: protocol version, adapter version.
struct Hello { protocol: u32, adapter: String }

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

- **`effect-js` thread** (one per `EffectRuntime`): owns QuickJS and runs the loop in section 2;
  sends at most one commit per settle. Timers and `performance.now()` use its monotonic clock.
- **UI thread**: never runs JS. It applies commits in `update`s (Rune guarantees call order), builds
  `El`s, runs handlers that only send events.
- **Host IO** (HTTP, files, app services): host functions the app registers; JS calls them, they run
  on Rune's task pool (`rune::task::spawn`) or the app's own threads, and complete by posting to the
  JS inbox. Calls that need app state go through `AppHandle::update` and post their result back.
- **Budget**: a long synchronous JS computation does not freeze the window; it only delays
  replies. The time and memory limits in section 2 stop runaway code.
- **Teardown**: dropping the `EffectRuntime` (or closing the window) sends `Shutdown`; the JS thread
  runs the `onClose` releases (`@effect/ui` scope finalizers, including async ones) until they
  settle or a timeout passes, then exits.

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

### 4.2 Vocabulary

Tags are Rune's own building blocks, named and shaped the way rune-luau exposes them to Luau
(`ui.row`, `ui.col`, `ui.box`, `ui.text`, `ui.spacer`, `ui.virtualList`), so a Rune user reads the
same words in TS, Luau and Rust. Controls come from rune-kit and are not special: they are
registrations shipped in `effect-rune-kit`, built with the same API an app uses for its own views.
The first five are button, text field, toggle, slider and list; the rest follow as apps need them.

| `h.*` | Rune | Notes |
| --- | --- | --- |
| `row`, `col`, `box` | `rune::row()`, `rune::col()`, a layered box | layout/paint via `style` (4.4); `box` stacks children |
| text children, `text` | `rune::text(..)` | text style props; `{}`-interpolation stays in TS |
| `spacer` | `rune::spacer()` | |
| `virtualList` | `El::virtualize` / `virtual_rows` | section 4.6 |
| `scroll` (on `col`/`row`/`box`) | `El::scroll(ScrollSpec)` | `scrollY`, `stickBottom`, `onScroll` (coalesced) as in rune-luau |
| `kit.button`, `kit.iconButton` | `rune_kit::Button`, `IconButton` | `press` |
| `kit.toggle` | `rune_kit::Switch` | controlled `checked`, `change: boolean` |
| `kit.slider` | `rune_kit::Slider` | controlled `value`, `range`, `step`, `change: number` |
| `kit.textField` | `rune::text_input(&TextEdit, ..)` via Kit's field | controlled `value`, `change: string`, `submit` |
| `kit.list` | `rune_kit::List` (optional search, grouped rows, active and selected row) | items, controlled `selected`, `select`, `activate`; large lists use `virtualList` inside |
| `kit.checkbox`, `kit.segmented`, `kit.select`, `kit.tabs`, … | rune-kit components, added after the first five | each is one registration |
| `defineRuneView(name)` | app registration (section 5) | |

### 4.3 Controlled inputs across a thread

`@effect/ui` treats `checked`/`value` as controlled: the Model decides the value, and a user edit the
Model rejects must be put back. Here the edit happens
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

`style` props use the same names rune-luau's `@rune/ui` gives Rune's `El` builders, so Luau and TS
read alike, but the table that decodes them is our own (`effect-rune`'s `style` module, built from
the Rust `Style` struct); we do not depend on rune-luau or ask upstream to expose its decoder. The
names: `w`/`h` (points, `"full"`, `"40%"`), `minW`..`maxH`, `grow`, `shrink`, `pad`,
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
  (`.host_async("fetchTrip", |args| async { .. })`), bundle reload (`--watch`).
- A script that throws on start, or dies later, renders an error card with the exception and stack
  in place of the surface, as rune-luau does.
- Several surfaces (windows, panels) are several `EffectView`s fed by one runtime or by one runtime
  each; one runtime per surface is the default.

TS side:

```ts
import { component, defineRuneView, h, kit } from "@just-be/effect-rune"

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

## 6. Three ways to ship

The same TS app runs in three hosts. All three use the same adapter, the same `Commit`/`Event`
protocol and the same `EffectView` on the Rune side; they differ in who owns the Rust `main` and
where the JS runs.

| | Library | Runner | Web |
| --- | --- | --- | --- |
| You write | Rust app + TS | TS only | TS (+ Rust if you embed the library) |
| Rust `main` | yours | prebuilt `effect-rune` binary | Rune's wasm entry (yours, or the prebuilt runner's) |
| JS runs in | QuickJS on the `effect-js` thread | QuickJS on the `effect-js` thread | the browser's engine, in a Web Worker |
| Custom views | `Registration`s | Kit + layout tags only | as library or runner |
| Host functions | your Rust, any you register | the runner's standard services | browser APIs in the worker, plus your Rust on the main thread |

Every TS entry ends the same way, so one file works in all three:

```ts
import { RuneApp } from "@just-be/effect-rune"
RuneApp.run(App) // App: the root @effect/ui component
```

`RuneApp.run` picks the transport at startup: the `__rune` globals from the native prelude, or
`postMessage` when it finds itself in a worker. Before the first commit it sends a `Hello` with the
protocol version; a native host or web runner that speaks a different version shows an error card
naming both versions instead of rendering garbage.

### 6.1 Library

Sections 2–5: your Rune app owns `S`, puts an `EffectView` in it, registers its own views and host
functions, and starts `EffectRuntime::spawn`. `effect-rune-build` bundles the TS from `build.rs`.
This is the base the other two are built on.

### 6.2 Runner: `effect-rune run app.ts`

For apps with no Rust. The runner is the library with fixed choices, compiled once and shipped as
a binary.

**Commands** (the `effect-rune` npm bin):

- `effect-rune run app.ts`: bundle, open a window, run. `--watch` rebuilds on save and reloads the
  bundle in the open window (`@effect/ui`'s `hot` hook keeps Model state where it can).
- `effect-rune bundle app.ts -o app.js`: the bundle alone (what `effect-rune-build` calls too, so
  library and runner bundles are built the same way).
- `effect-rune build --web app.ts -o dist/`: a static site (section 7).
- `effect-rune init [--rust]`: a new TS app, or with `--rust` a custom runner crate next to it.

**Bundling and loading.** The bin is a small Node script (also runs under Bun). It bundles the
entry with esbuild (an npm dependency of `@just-be/effect-rune`): one IIFE, `es2022`, platform neutral,
`process.env.NODE_ENV` defined, source map alongside. It then starts the platform binary with the
bundle path and the window options. The binary evaluates the bundle on the `effect-js` thread
exactly as a library app does; with `--watch` it watches the bundle file and sends `Reload` to the
JS thread when esbuild rewrites it. Errors carry the source map, so stacks in the error card point
at `app.ts`.

**Window options** are read before any JS runs, so the window opens at once with the right title
and size: `"effectRune": { "title", "size", "minSize", "theme", "resizable" }` in the app's
`package.json`, overridden by CLI flags. Things that change at runtime (title, focus, close) are
`Request`s in a commit, sent from `RuneApp.window`.

**Views.** The runner's registry is `Registry::kit()`: the layout tags (section 4.2) and every
control in `effect-rune-kit`. TS composes its own components from those; that covers most apps.
A `defineRuneView` name the runner does not know renders an error card saying the view needs a
custom runner. Themes are picked by name (`"theme": "opencode"`) from the theme crates compiled in.

**Host functions.** A no-Rust app cannot register Rust functions, so the runner ships a fixed set
of standard services, exposed to TS as Effect layers from `@just-be/effect-rune/services` and provided by
`RuneApp.run`:

| Service | TS | Runner (native) | Web |
| --- | --- | --- | --- |
| HTTP | Effect `HttpClient` layer | Rust HTTP client on Rune's task pool | the worker's `fetch` |
| Preferences | `KeyValueStore` layer | Rune's `prefs` in the app's config dir | IndexedDB |
| Files | `RuneFiles` (app data dir, open/save dialogs) | `std::fs` + Rune's file dialogs | open/save via the page; no app dir |
| Clipboard, open URL, notifications | `RuneShell` | Rune's clipboard and `Tx::open_url` inside an `AppHandle::update`; `rune-notify` | through the main thread |

Each call is `__rune.call(name, args)` returning a Promise (section 2); the runner runs it off the UI
thread and resolves it through the JS inbox. The set is small on purpose: each service is a public
API we keep stable.

**Custom runners.** When an app needs its own Rust (a view, a host function), it moves to a custom
runner, not a fork: `effect_rune_runner::Runner` is the same builder the binary's `main` uses.

```rust
fn main() {
    effect_rune_runner::Runner::from_args()   // same CLI contract as the prebuilt binary
        .register(preset_picker())
        .host_async("fetchTrip", |args| async move { trips::fetch(args).await })
        .run();
}
```

`effect-rune init --rust` writes that crate; `package.json`'s `effectRune.runner` points
`effect-rune run` at it (built with `cargo build` on first run), so the TS workflow stays the same.

**Distribution.** Everything is published under the `@just-be` npm scope. The main package
`@just-be/effect-rune` holds the adapter, the bin script (installed as the `effect-rune` command)
and the types. The
binaries ship as per-platform packages in `optionalDependencies`, the way esbuild and Biome do, so
npm installs only the one for the machine:

- `@just-be/effect-rune-darwin-arm64`, `@just-be/effect-rune-darwin-x64` (M4)
- `@just-be/effect-rune-linux-x64-gnu`, `@just-be/effect-rune-linux-arm64-gnu`,
  `@just-be/effect-rune-win32-x64-msvc` (M6)
- `@just-be/effect-rune-web`: the prebuilt runner wasm and its loader (M5)

All are published together with one version; the bin refuses a binary whose version differs. No
`postinstall` download. Binaries come from CI release builds (`lto`, stripped). Rust users can also
`cargo install --git` the runner crate.

### 6.3 Packaging a finished app

Comes after the desktop platforms (M8). Until then `effect-rune run` is a dev and personal-use tool
and the web build is a deployable static site. `effect-rune package app.ts` will copy the runner
binary (prebuilt or custom) and the precompiled bundle into a signed `.app` (notarized), an MSI and an
AppImage, with the window options from `package.json` as the app's name and icon.

## 7. Web target

### 7.1 Shape

```mermaid
flowchart LR
  subgraph W["Web Worker (browser JS engine)"]
    A["app bundle<br/>@effect/ui + effect-rune adapter"]
  end
  subgraph M["Main thread"]
    L["loader.js"] --> WASM["Rune wasm app<br/>EffectView · Rune web backend"]
    WASM --> C["canvas[data-rune-canvas]<br/>WebGPU · WebGL2 · CPU-first"]
  end
  A -- "postMessage(Commit | LiveSet | Call)" --> WASM
  WASM -- "postMessage(Event | Reply)" --> A
```

Rune's web backend (`PLAN.md` §13, `WEB.md`) runs the Rune app on the browser's main thread: winit
owns one canvas, frames come from `requestAnimationFrame`, drawing is WebGPU with an opt-in WebGL2
fallback (`webgl` feature) and a CPU canvas while the GPU starts, text input goes through a hidden
textarea, and accessibility through a DOM mirror. It needs no SharedArrayBuffer and no COOP/COEP
headers. Rust threads do not exist there.

So on the web, JS runs in a **dedicated Web Worker**, which is the browser's version of the
`effect-js` thread: the UI thread (main) never runs app JS, as on native.

- **Worker**: the same bundle `effect-rune bundle` produces, unchanged. No prelude: the worker has
  real timers, `performance`, `TextEncoder` and `fetch`. `RuneApp.run` sees it is in a worker and
  uses `postMessage` as the transport.
- **Main thread**: Rune's wasm app with an `EffectView` in `S`, as on native. `effect-rune-web`
  replaces `effect-rune-js`: `WebRuntime::spawn(worker_url, app.handle(), lens)` creates the worker
  (`web_sys::Worker`, module type), and its `onmessage` closure decodes each message with
  `serde-wasm-bindgen` and applies commits with `AppHandle::update`, the same call native uses. The
  `EventSender` posts `Event`s to the worker.
- **Protocol**: the same `Commit`, `Event` and `Hello` types (section 3.2), as structured clones
  instead of rquickjs conversions. The adapter code is identical on both sides of the transport.

### 7.2 What differs from native

- **`Live` bindings**: wasm without the atomics feature has one thread, so the worker cannot hold a
  `Live` handle. The worker sends `LiveSet { id, value }` messages instead, keeping only the latest
  value per binding and flushing at most once per animation frame; the main thread calls
  `Live::set`. Still no commit, no view rerun.
- **Same-frame replies**: `hold_frame` does nothing on the web, so a reply lands one frame after the
  input (section 4.7). Local press feedback covers most of it.
- **Host functions**: in a runner page, standard services use browser APIs in the worker (table in
  6.2); the few that need the page (clipboard, file pickers, notifications) are a `Call` to the
  main thread. In a library app built for the web, your Rust host functions run on the main thread
  (`wasm_bindgen_futures::spawn_local`, Rune's documented pattern for async work on the web) and
  reply with `Reply`.
- **Lifecycle**: closing the route calls `AppHandle::quit`; we then post `Shutdown`, give the
  worker's `onClose` releases a short timeout, and `terminate()` it.

### 7.3 Building and serving

- **Runner**: `effect-rune build --web app.ts -o dist/` writes `index.html`, `loader.js`,
  `runner_bg.wasm` (prebuilt, from `@just-be/effect-rune-web`) and `app.worker.js` (the bundle). Window
  options from `package.json` become the page title and Rune's mount options
  (`canvas_id`, `full_viewport`). Serve the folder from any static host with `.wasm` as
  `application/wasm`.
- **Library apps**: Rune's `scripts/web-build.sh your-package` builds the wasm as for any Rune app
  (`cdylib` + `wasm_bindgen(start)` entry, Rune's `hot` and `native-file-dialog` features off);
  `effect-rune-build` writes `app.worker.js` next to it.
- **Browsers**: those Rune's web target supports (WebGPU, or WebGL2 with the `webgl` feature).
  Rune lists real-device Safari keyboard input as unverified; that applies to us too.

## 8. Package and crate layout

```
effect-rune/
├── Cargo.toml                 # [workspace] members = ["crates/*", "examples/*"]
├── package.json               # bun workspaces: ["packages/*", "examples/*"]
├── crates/
│   ├── effect-rune/           # EffectView, Registration, Registry, Emit, protocol types, El building
│   ├── effect-rune-js/        # EffectRuntime: effect-js thread, rquickjs, prelude, timers, host functions
│   ├── effect-rune-web/       # WebRuntime: Web Worker transport for wasm32 (replaces effect-rune-js there)
│   ├── effect-rune-kit/       # rune-kit controls as registrations (Registry::kit())
│   ├── effect-rune-runner/    # Runner builder (lib) + the prebuilt `effect-rune-runner` binary and wasm
│   └── effect-rune-build/     # build.rs helper: runs `effect-rune bundle` into OUT_DIR (→ bytecode later)
├── packages/
│   ├── effect-rune/           # npm "@just-be/effect-rune": adapter, h/kit, defineRuneView, RuneApp, services, CLI bin
│   ├── platform/              # npm "@just-be/effect-rune-<os>-<arch>": one prebuilt runner binary each (CI-filled)
│   └── web/                   # npm "@just-be/effect-rune-web": prebuilt runner wasm + loader.js (CI-filled)
├── examples/
│   ├── counter/               # buttons, toggle, slider, text, keyboard shortcut
│   ├── presets/               # app registration (segmented picker), container registration
│   ├── form/                  # text fields, controlled values, validation in the Model
│   ├── feed/                  # virtualList, async Commands, host functions, Live progress
│   ├── gallery/               # every tag, used by headless snapshot tests
│   ├── todo-ts/               # TS only: `effect-rune run` and `effect-rune build --web`, no Cargo.toml
│   └── presets-runner/        # custom runner: Runner + an app registration
├── spikes/                    # runtime checks behind section 2 and the appendix (kept)
└── docs/DESIGN.md
```

- npm `@just-be/effect-rune` (bin `effect-rune`): peer deps `effect ^4.1.7`, `@effect/ui` (pinned to the build we test until it
  publishes); dependency `esbuild`; `optionalDependencies` on the `@just-be/effect-rune-<os>-<arch>`
  platform packages, same version. Subpaths: `@just-be/effect-rune/services` (standard host
  services), `@just-be/effect-rune/runtime` (the native prelude's polyfills, for tests). `bin`: `effect-rune`.
- crates: `effect-rune` does not depend on QuickJS (it only needs the protocol types and an
  `EventSender`); `effect-rune-js` is the native transport, `effect-rune-web` the wasm one.
  `effect-rune-runner` depends on all of them, picking the transport by target. Features:
  `effect-rune-js/watch` (reload the bundle when its file changes).
- Rune is not on crates.io (its crates are `0.0.1`, and `rune-core` on crates.io is a different
  project): git dependency pinned to a rev in the workspace, our crates `publish = false` until Rune
  publishes. Toolchain pinned to Rune's (`1.99.1`).
- Examples build their TS from `build.rs` through `effect-rune-build`, so `cargo run -p counter` is
  the one command (Node or Bun on PATH; mise installs it). `todo-ts` runs with
  `bunx effect-rune run app.ts` against the locally built runner.
- Releases: one CI workflow builds the runner for each platform target and for `wasm32`, fills the
  platform packages, and publishes all npm packages with one version.

## 9. Plan

### Milestones (macOS first)

| # | Goal | Done when |
| --- | --- | --- |
| M0 | Skeleton | Cargo + bun workspaces, Rune git dep builds, CI on macOS (fmt, clippy, test, `bun test`, typecheck), protocol types with generated TS. |
| M1 | Counter (library) | `effect-js` thread with timers and teardown; adapter (`Host` → dirty set → `Commit`), `Hello` handshake, `RuneApp.run`; `EffectView` apply + memoized view; `row`/`col`/`box`/`text`/`spacer`; Kit `button`/`toggle`/`slider`; `hold_frame` on events. Tests: TS adapter against a fake transport; Rust apply/view unit tests; headless Rune run that presses the button and reads the element tree. |
| M2 | Real apps (library) | Registrations (leaf, container, typed events, schema fixture test), `textField` with revisioned controlled values, `scroll`, full `style`, Kit tokens, error cards, focus/scroll requests, `examples/presets` and `examples/form`. Headless tests for scoped lifetimes (acquire/release order, async finalizers) and failure isolation. |
| M3 | Async, lists, motion (library) | Host functions with off-thread completion, `virtualList` (+ benchmark to decide windowing), Kit `list`, transitions, `matched`, commit motion, `Live` bindings, `examples/feed`. Bytecode precompile if startup > 50 ms. **The macOS library is complete here.** |
| M4 | Runner (macOS) | `effect-rune run/bundle/init` CLI, esbuild bundling with source maps, `--watch` reload (keeping Model state through `@effect/ui`'s `hot` hook where it applies), window options from `package.json`, `Registry::kit()`, standard services (HTTP, preferences, files, shell), custom runners via `Runner`, `@just-be/effect-rune-darwin-*` packages from CI, `examples/todo-ts`. Done when `npm i @just-be/effect-rune && npx effect-rune run app.ts` opens the todo app on a clean Mac. |
| M5 | Web | `effect-rune-web` (worker transport, `LiveSet`), worker detection in `RuneApp.run`, browser-backed services, `effect-rune build --web`, `@just-be/effect-rune-web`, library apps through Rune's `web-build.sh`. Done when `todo-ts` and `examples/form` pass a headless Chromium test (Playwright, `canvas[data-rune-canvas]`, as Rune's own web smoke test does). |
| M6 | Windows, Linux | CI on both; runner packages for `linux-x64-gnu`, `linux-arm64-gnu`, `win32-x64-msvc`. |
| M7 | iOS | Library on `aarch64-apple-ios` (compile verified), Rune's iOS shell, counter on a simulator. No runner on iOS. |
| M8 | App packaging | `effect-rune package`: signed, notarized `.app`; MSI; AppImage (section 6.3). Done when `todo-ts` installs and runs from each on a clean machine. |

### Risks

1. **`@effect/ui` is pre-release and moving.** It ships only as `pkg.pr.new` builds; the one we
   pin (`82a1750`) is already behind main (`85b64f6`), and `Host` is marked experimental with
   members added over time. Effect v4's `main` breaks things after 4.1.7. Mitigation: pin both,
   keep a fixture suite (lifetimes, failures, controlled inputs) as our regression check, keep the
   adapter small.
2. **Rune is young and unpublished.** Git dependency on a fast-moving repo (`0.0.1`, large API), a
   moving toolchain pin, and APIs we lean on (`memo`, `AppHandle::update`, `hold_frame`, `Live`,
   `TextEdit` lenses, Kit builders) may change. Rune's scripting story is Luau, so upstream may not
   keep APIs stable for a JS bridge. Mitigation: pin a rev, keep all Rune calls in `effect-rune`'s
   builder module, talk to upstream early.
3. **The async boundary.** With JS off the UI thread, every reply is a message: controlled inputs
   need the revision scheme (4.3) to be right, and on iOS and web, where `hold_frame` does nothing,
   a reply may land one frame after the press. Rune's local press feedback hides most of it, but a
   UI that changes structure on press can show one frame of the old state there.
4. **Rune's web target is experimental.** It is single-threaded wasm on the main thread, WebGPU-first
   (WebGL2 opt-in), with real-device Safari keyboard input unverified and no overlays or extra
   windows. We inherit all of that, plus our own costs there: `Live` values go through messages,
   and replies always land a frame late. Mitigation: web after the runner (M5), Playwright tests in
   CI from the start of M5, keep web-only code in `effect-rune-web`.
5. **The runner is a public surface we must keep stable and ship.** Its standard services, CLI
   flags, `package.json` options and protocol version become a contract with TS-only apps, and
   every release needs prebuilt binaries for five platforms plus wasm. Version skew between the npm
   adapter and a binary is caught by the `Hello` handshake and the exact-version check, but only at
   runtime. Binary size is unknown until M4 (Rune + Kit + themes + QuickJS; Rune does not publish a
   size); Linux binaries need the system's Vulkan/GL and Wayland or X11 libraries. Mitigation:
   keep the service set small, version the protocol, measure size in M4 and drop themes into
   features if it is large.

Smaller: a TS-only app that outgrows the runner has to adopt Rust (a custom runner) for one custom
view or host function; `effect-rune init --rust` keeps that step small. A commit records full
nodes, so a node with a huge prop (a long text, a big array for a registration) re-sends it on any
change; split such data into children if it shows up. Owning the style-name table means following
Rune's builder changes ourselves.

### Decided

- **Ships three ways**: library, no-Rust runner, web target (sections 6 and 7).
- **JS runtime**: rquickjs on native, a Web Worker on the web (section 2).
- **npm**: the `@just-be` scope. `@just-be/effect-rune` (CLI command `effect-rune`),
  `@just-be/effect-rune-<os>-<arch>` for runner binaries, `@just-be/effect-rune-web` for the wasm.
- **Style props**: our own name table, matching rune-luau's names; no upstream request for now (4.4).
- **First Kit controls**: button, text field, toggle, slider, list (4.2).
- **First standard services**: HTTP, preferences, files, shell (clipboard, open URL,
  notifications) (6.2).
- **App packaging**: after M6, as M8 (6.3).
- **`spikes/`**: stays in the repo as the record of the runtime checks.

No open questions remain for this draft.

## Appendix: spike results

See [`spikes/README.md`](../spikes/README.md) to reproduce. Release builds on an M-series Mac, with
Effect 4.1.7 + `@effect/ui@82a1750` bundles (180–206 KB minified IIFE) and a mock host. Times vary
by about 2× between runs on the same machine; ranges cover the runs we did.

| rquickjs 0.15 | |
| --- | --- |
| Binary (stripped, spike + engine) | 1.09 MB |
| Context + prelude | 0.6–2 ms |
| Eval + first mount, counter (31 host ops) | 15–38 ms |
| Press → patched title, same thread | 0.1–0.2 ms |
| Press → batch back, JS on its own thread (200 presses) | p50 82 µs, p99 129 µs |
| JS heap after mount + 4 events | 1.17 MB |
| Scoped lifetimes: acquire/release around root replacement, async finalizer with `Effect.sleep` | correct order (`acquire 1, release 1, acquire 2, …`) |
| Failure isolation: a child's Command dies | child replaced by its fallback, parent keeps running |
| `aarch64-apple-ios` cross-compile | builds |
