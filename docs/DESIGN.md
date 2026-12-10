# effect-rune: design

Status: draft for review, v6. No code yet beyond the throwaway checks in
[`spikes/`](../spikes/README.md).

effect-rune lets you write a UI in TypeScript with [Effect](https://effect.website) v4 and
Effect UI ([`effect/ui`](https://effect.website), in core since Effect 4.2: components, Model,
messages, Commands), and show it
in a [Rune](https://github.com/anomalyco/rune) window. The TypeScript side is an `effect/ui`
host; the Rust side is a Rune app that renders what that host commits. It ships two ways
(section 6): as a **library** you embed in your own Rune app, and as a prebuilt **runner**
(`effect-rune run app.ts`) so TS developers need no Rust or Rune setup.

effect-rune is for native apps on the platforms Rune supports natively: macOS, Windows and Linux
first, then iOS. It does not target the web: `effect/ui` already renders to the DOM there, so a
browser build of the same app needs no Rune.

| Part | What it is |
| --- | --- |
| npm `@just-be/effect-rune` | `Host<RuneNode>` for `effect/ui`, the `h`/`kit` vocabulary, `defineRuneView`, the `effect-rune` CLI |
| JS runtime | QuickJS via `rquickjs` on its own `effect-js` thread |
| Bridge | one `Commit` per flush: the records of changed nodes, as owned Rust data |
| Rust side | a plain-data `EffectView` in the Rune app's state, turned into `El`s by the view function |
| App-supplied views | `Registration` (serde props and events, builds an `El`), the same API the built-in Kit controls use |
| Runner | prebuilt binary from npm: Kit controls, standard host services, no Rust needed |

Versions this design was checked against: `effect` 4.2.0 (Effect UI as `effect/ui`; before 0.2.0
this used the preview `@effect/ui` package from `pkg.pr.new`), Rune `45e2375`, rquickjs 0.15.0 (quickjs-ng 0.18).

## 1. Architecture

### 1.1 The two models we connect

**`effect/ui`** keeps the Model, runs `update` and Commands as Effects, diffs views, and drives a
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

- the JS side reduces `effect/ui`'s imperative host calls to a **record per changed node** and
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
    C["effect/ui components<br/>Model · update · Commands"] --> R["effect/ui Renderer<br/>diff, keys, lifetimes"]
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
2. The `effect-js` thread wakes, calls the adapter's dispatch, `effect/ui` runs `update` and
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
Effect v4.2 (with `effect/ui`) unmodified, adds about 1 MB to the binary, and builds with `cc` alone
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
  does. Failures inside components are `effect/ui`'s to isolate and never reach us.
- **Stack**: the thread gets an 8 MB stack and `Runtime::set_max_stack_size` slightly below it.

### Startup

Context and prelude take about 1 ms; parsing and running the 180 KB bundle to the first commit took
15–38 ms in the spike. Most of that is parsing, so M3 adds build-time precompilation to QuickJS
bytecode (`rquickjs::Module::write`, loaded with `Module::load`) if startup passes 50 ms. The window
opens without waiting: the `EffectView` shows a placeholder until the first commit.

Measured in M3 (`examples/feed/tests/startup.rs`, 206 KB minified bundle, M-series Mac): thread
start to the first commit takes 18.7 ms median (18.1–19.6 ms over 20 runs) in release and 18.3 ms
in debug (QuickJS is built optimized in both). That is under 50 ms, so there is no bytecode
precompilation; the test is there to re-measure when bundles grow.

### Building

`rquickjs` with features `futures` (Promise ↔ Rust future for host functions) and `bindgen` (needed
when cross-compiling, including iOS; since M5 only on iOS, where rquickjs-sys has no
pregenerated bindings, so desktop builds need no libclang). The iOS build needs `IPHONEOS_DEPLOYMENT_TARGET` set, or
linking fails.

## 3. Protocol

### 3.1 Design choice

`effect/ui` dictates the JS-facing side (the `Host<Node>` interface). What crosses into Rust is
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

/// JS → UI thread, one per effect/ui flush.
struct Commit {
    seq: u64,
    upsert: Vec<NodeRecord>,      // new or changed nodes, full records
    drop: Vec<NodeId>,            // nodes no longer in the tree (subtrees listed in full)
    requests: Vec<Request>,       // focus(node), scroll_to(node, ..), scroll_to_end(node), blur,
                                  // set_selection / insert_text (UTF-16 offsets, section 4.5),
                                  // scroll_to_highlight / clear_selection (section 4.9)
    motion: Motion,               // how Rune should animate this commit (section 4.7)
    replies_to: Option<EventId>,  // the input event that caused it, if any
}

struct NodeRecord {
    id: NodeId,                   // u32, allocated in JS, 0 = root
    kind: Kind,                   // Row, Col, Box, Text, Spacer, VirtualList, Registered(Name),
                                  // Shortcut, Menu, MenuItem, MenuSeparator, Popover
    key: Option<String>,          // the effect/ui key if the author set one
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
calls the adapter's dispatch.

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
  runs the `onClose` releases (`effect/ui` scope finalizers, including async ones) until they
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
`effect/ui` keeps a keyed node's identity when siblings move, so ids are stable keys and Rune's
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
| text children, `text` | `rune::text(..)` | text style props; `{}`-interpolation stays in TS; `selectable`, `highlights`; `selection`, `highlightPress` (section 4.9) |
| `spacer` | `rune::spacer()` | |
| `virtualList` | `El::virtualize` / `virtual_rows` | section 4.6 |
| `scroll` (on `col`/`row`/`box`) | `El::scroll(ScrollSpec)` | `scrollY`, `stickBottom`, `onScroll` (coalesced) as in rune-luau |
| `kit.button`, `kit.iconButton` | `rune_kit::Button`, `IconButton` | `press` |
| `kit.toggle` | `rune_kit::Switch` | controlled `checked`, `change: boolean` |
| `kit.slider` | `rune_kit::Slider` | controlled `value`, `range`, `step`, `change: number` |
| `kit.textField` | `rune::text_input(&TextEdit, ..)` via Kit's field | controlled `value`, `change: string`, `submit` |
| `kit.textArea` | `rune_kit::TextArea` | multi-line editor: controlled `value`, `rows`/`maxRows`, `submitKeys`; `change`, `selection`, `submit`, `focus`, `blur`, `paste`, `drop` (section 4.5) |
| `kit.list` | `rune_kit::List` (optional search, grouped rows, active and selected row) | items, controlled `selected`, `select`, `activate`; large lists use `virtualList` inside |
| `kit.markdown` | `rune_kit::Markdown` (code frames, inline mermaid, images) | `source`, theming, `highlights`, `find`; `link`, `copy`, `imageError`, `selection`, `highlightPress`, `find` (section 4.9) |
| `kit.mermaid` | `rune_mermaid` (`try_prepare_drawing`) | `source`; failure shown in place, `error` |
| `kit.image` | `rune::Image` via a shared `ImageCache` | `src`/bytes, `fit`; `load`, `error` |
| `kit.listRow` | `rune_kit::SidebarRow` | `label`, `subtitle`, `detail`, `icon` (typed `IconName`), `badge`, `badgeTone`, `status`, `selected`, `depth`; `select`, `close` |
| `kit.checkbox` | `rune_kit::Checkbox` | controlled `checked`, `indeterminate`, `label`, `description`; `change: boolean` |
| `kit.segmented`, `kit.tabs` | `rune_kit::SegmentedControl` (`as_tabs`) | typed `options` (`value`, `label`, `icon`, `help`, `shortcut`, `badge`), controlled `value`; `change: string` |
| `kit.select` | `rune_kit::Select` | typed `options`, controlled `value`, `appearance`; `change: string` (the listbox's open flag is Rust-side state; see "Stateful registrations" in M3 as built) |
| `kit.sheet` | `rune_kit::Dialog` | controlled `open`, `title`, children are the body; `close` |
| `kit.splitView` | `rune_kit::SplitView` | `sidebar`/`inspector` panes (`width`, `open`, `min`, `max`); children `[sidebar?, main, inspector?]`; `resize: PaneChange` |
| `shortcut` | `AppSpec::on_key` / `El::on_key_preview` + `rune::Keybind` | draws nothing; `keys`, `scope`, `disabled`, `repeat`; `fire` (section 4.8) |
| `menu`, `menuItem`, `menuSeparator` | `rune::MenuItem` via `AppHandle::set_menu` (macOS) | draw nothing; `title`; `label`, `keys`, `role`, `disabled`, `checked`; `select` (section 4.8) |
| `popover` | `rune_kit::popover::anchored` in `rune_kit::root`'s overlay layer, `Cx::caret`, `Cx::selection_rects`, `Cx::window_layout` | hangs from `anchor`, its caret, the text selection or a highlight; `placement`, `gap`, `width`, `bare`; `key` (sections 4.5, 4.9) |
| `defineRuneView(name)` | app registration (section 5) | |

### 4.3 Controlled inputs across a thread

`effect/ui` treats `checked`/`value` as controlled: the Model decides the value, and a user edit the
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
typed by a `Style` interface generated from the Rust `Style` struct. Colors (`color`, `fill`,
`borderColor`) are typed `ColorProp`: a `ColorToken` (`"card"`, `"text"`, `"accent"`, any `Palette`
field) or a `` `#${string}` `` hex color (`#rgb`, `#rrggbb`, `#rrggbbaa`; no `rgb(...)`). The
`ColorToken` union is generated by ts-rs from the Rust `ColorToken` enum, whose exhaustive
`paint` match is also the decoder, so the TS union and the runtime cannot drift; `"fg"` is a type
error. On the wire a color stays a string, so untyped JS with an unknown token still gets the
runtime warning (`effect-rune: unknown color`) and the default color. Resolved against the `Kit` the app passes in, so
a theme crate (`rune-theme-opencode`) restyles a TS UI with no TS change. Rune does layout (Taffy)
and measurement; JS never sees sizes.

### 4.5 Text

Text nodes become `rune::text(value)` with the inherited text style; `text` accepts `font`, `size`,
`weight`, `color`, `lines`, `align`. Rune shapes and wraps. Rich text is `kit.markdown`
(rune-kit's `Markdown`), with `kit.mermaid` and `kit.image` beside it; see "Rich text as built".

**Editors.** `kit.textArea` is rune-kit's `TextArea`, controlled like a text field (4.3). It is
`rows` lines tall (3 by default); with `maxRows` it grows with its text from `rows` to `maxRows`
lines, then scrolls inside (`maxHeight` caps it in points instead). `placeholder`, `label`,
`error`, `width`, `plain` (no border: an editor inside a box of its own), `readOnly`, `disabled`.

- Keys: Return types a newline (Rune's editor submits on a plain Return in a paragraph; the
  registration's `on_submit` types the newline instead). `submit` is sent on `submitKeys`, a
  `Chords` value like a shortcut's, `"mod+enter"` (⌘↩, Ctrl+Enter off macOS) by default; the
  editor's `on_key` matches it before the editor sees the key, so it can be plain `"enter"` for
  chat-style sending (⇧↩ still breaks the line). A focused editor hears keys before window
  shortcuts and menu items (4.8): with a menu item on ⌘↩, ⌘↩ in the editor submits and nothing
  else; elsewhere the item fires. Return mid-IME-composition is the input method's.
- `selection: { anchor, focus }` is sent when the caret or selection moves (equal when it is a
  caret), deduplicated, without holding the frame. Offsets are **UTF-16 code units**, what JS
  string indices count (`value.slice(anchor, focus)`), translated from `TextEdit`'s UTF-8 bytes
  (`effect_rune::utf16`); an emoji is two units. It follows `change` for the same edit.
- `focus`, `blur`: unit events.
- `paste`: a paste of something other than text, consumed before the editor sees it:
  `{ image?: { png, width, height }, files: string[] }`. `png` is the image's PNG bytes in base64,
  which a `data:image/png;base64,` URL shows and an upload sends as is; Rune's clipboard already
  hands images over as validated PNG (at most 32 MiB / 64 MP), so there is nothing to re-encode
  and no temp file to clean up. A temp-file path was the other option; it would need a lifetime
  owner and a host function to read it, for no saving across the thread (the bytes still cross
  once). `files` are absolute paths of copied files (Finder, Explorer). A text paste (with or
  without HTML/RTF) is not an event: the editor pastes the plain text and sends `change`.
- `drop: { files }`: files dropped on the editor (`El::on_drop_files`).

**Editing from TS.** Protocol v5 adds `Kind::Popover` and two requests (3.2) that edit an input in place, both with UTF-16 offsets:
`RuneCommand.setSelection(ref, { anchor, focus }, f)` (`Request::SetSelection`) and
`RuneCommand.insertText(ref, text, f, { from?, to? })` (`Request::InsertText`), which replaces
`from..to` (the selection when absent) with `text` and puts the caret after it as one undoable
edit. Both work on `kit.textField` too. The edit then sends `change` and `selection` as typing
would, so the Model hears the new text from Rust rather than writing it itself: there is one
writer, and the revision protocol (4.3) stays as it is. An @-mention completes with
`insertText(ref, "@ada ", f, { from: atIndex, to: caret })`.

**Popovers.** `h.popover` puts its children on Kit's raised surface (`bare` for none), anchored to
the element whose Rune key is `anchor` with `rune_kit::popover::anchored`: `placement` is one of
Rune's twelve (`"bottomStart"` by default), `gap` points away (4), and Rune flips it to the other
side when it would leave the window and clamps it inside. It is open while it is mounted: render
it conditionally. It is built in the overlay layer of `rune_kit::root`, which wraps every surface,
so it floats over the layout and is not clipped by scroll containers. With `caret`, it hangs from
the caret line of the focused text input at or inside `anchor` (`Cx::caret`, in window points after
scrolling and at the IME cursor): the view builds a zero-size keyed element at that rect for the
popover to anchor on, and because a view that reads `Cx::caret` reruns when the caret moves, the
popover follows typing and scrolling with no JS round trip. Without a focused caret it hangs from
the element.

A popover that listens to `key` gets the list keys while focus is inside its anchor: ↑ ↓ ↩ ⇥ Esc,
unmodified, are sent as `"up" | "down" | "enter" | "tab" | "escape"` and taken from the focused
field (Return types no newline, Tab moves no focus). The root's `on_key_preview` routes them, so
they arrive before the editor and before window shortcuts; letters, ⇧↩, ⌘↩ and the editing chords
still reach the editor. The Model keeps the highlighted row and answers Enter with `insertText`
and Escape by unmounting the popover. `examples/composer` puts it together.

Text wraps at its container's width by default (`El::wrap`). `wrap` picks the mode:
`"word"` (the default: break at spaces), `"anywhere"` (also break inside a word wider than the
line: long URLs, paths, hashes; `El::wrap_anywhere`, CSS `overflow-wrap: anywhere`, what the Rust
`ui::para` helper does) and `"none"` (one line, only `\n` breaks; `El::nowrap`). On text,
`true`/`false` mean `"word"`/`"none"`; on a container `wrap: true` is still flex-wrap. `lines: n`
clamps the wrapped text to n lines with an ellipsis (`max_lines`), and `truncate: true` is one
line cut with an ellipsis. Before this default, text was one line unless `lines` was set, so a
layout that relied on long text overflowing needs `wrap: "none"` or `truncate`. Headless
layout tests measure the heights (`crates/effect-rune/tests/view.rs`).

### 4.6 Lists and keys

`effect/ui` does the keyed diff; we only see the resulting children order. `virtualList` maps to
Rune's virtual rows: Rune asks the view for the rows in view, and since `view` cannot call into JS,
JS sends records for every row (cheap data) and `virtual_rows(count, key, build)` builds `El`s only
for visible rows from those records in `&S`, with `virtual_rows_version` bumped when the row list
changes. That holds to tens of thousands of simple rows. Past that, a windowed mode where Rust
reports the visible range as an event and JS renders a window plus overscan; decided in M3 with a
benchmark. **Decided (M3): no windowed mode.** `virtual_rows` builds rows from records in `&S`
and mounts 1,000 or 10,000 of them in about 1 ms; see "M3 as built".

### 4.7 Motion

Animation stays in Rune; JS describes intent:

- **Per node**: `enter`, `exit`, `matched` and `layout` style props, with rune-luau's strings
  (`"fade slide-up:24 spring:0.25"`), become Rune transitions, shared-element flights and layout
  springs.
- **Per commit**: `Commit.motion` sets the `Tx` in `apply`: `Default` (what Rune would do for the
  input that caused it: springs after a press), `Instant`, `Spring(name)`. `effect/ui`'s
  `$.viewTransition` sets it for its flush through the host's `viewTransition` member, and a message
  can carry one (`.on("press", Msg.Next, { motion: "snappy" })`).
- **Continuous values**: a JS `Stream` or `SubscriptionRef` bound to `opacity`, `offset`, `scale`,
  `rotation`, `blur`, a text color or a range value becomes a Rune `Live` binding. The JS thread
  holds the `Live` handle and calls `Live::set` directly: no commit, no `update`, no view rerun;
  `Live` is thread-safe and wakes the window itself, and Rune samples it on the next frame (Rune's
  plan: "high-frequency values … never go through models"). Optional smoothing with `Live::smooth(spring)`.
- **Press-to-reply in one frame**: event handlers call `tx.hold_frame(max)` (Rune: "defers the
  upcoming redraw … while waiting for another thread's reply"). On macOS, Windows and Linux the
  reply usually lands in the same frame as the press. `hold_frame` is a no-op on iOS and
  headless; there the reply lands a frame later.

Reduced motion is Rune's job and needs nothing from us.

### 4.8 Commands: shortcuts and menus

Shortcuts and menus are view elements, not `RuneCommand`s: a menu's enabled and checked state is
derived from the Model like any other view, and a shortcut lives exactly as long as the subtree
that declares it. `RuneCommand` stays for one-shot requests (focus, scroll). Command elements draw
nothing; `EffectView` keeps them out of layout and rebuilds a key table and a menu description
from the node table after every commit.

```ts
view: (h, model) => h.col.children(
  h.menu.title("File").children(
    h.menuItem.label("Run").keys("mod+r").disabled(!model.canRun).on("select", Msg.Run()),
    h.menuSeparator,
    h.menuItem.label("Find in Files").keys("mod+shift+f").on("select", Msg.FindInFiles()),
    h.menu.title("Recent").children(/* a submenu */)
  ),
  h.menu.title("Window").children(h.menuItem.label("Merge").keys("mod+alt+m").on("select", Msg.Merge())),
  h.menu.title("Edit").children(h.menuItem.role("undo"), h.menuItem.role("copy"), h.menuItem.role("selectAll")),
  model.searchOpen
    ? h.col.children(
      h.shortcut.keys("mod+f").on("fire", Msg.FocusSearch()),             // while the pane is mounted
      h.shortcut.keys("escape").scope("focusWithin").on("fire", Msg.CloseSearch()),
      h.kit.textField.prop("value", model.query)
    )
    : null
)
```

**Chords.** `keys` takes a `Chord` (`"mod+shift+f"`, `"f5"`, `"escape"`), a list of alternatives,
and optionally other chords per platform (`.keys("mod+y", { mac: "mod+shift+z" })`). The TS type
`Chord` checks the shape at compile time: modifiers in the order `mod`, `ctrl`, `alt`, `shift`,
`super`, then one key (a letter, digit, punctuation, `f1`–`f24` or a named key). `mod` is ⌘ on
macOS and Ctrl on Windows and Linux; `ctrl` is always Control. Rust parses them with Rune's
`Keybind`, so the matching (shifted characters, keyboard layouts, AltGr) is Rune's. A chord that
does not parse is logged and binds nothing.

**Precedence**, in Rune's key routing order:

1. `focusWithin` shortcuts, while focus is inside the shortcut's parent element: the parent gets an
   `on_key_preview`, which runs before the focused element. Outer parents first. Use it for keys a
   field would otherwise take (Escape in a search box).
2. The focused element. A text field keeps what it types and its own editing chords (⌘A, ⌘Z,
   ⌘C/⌘X/⌘V, arrows, rich-text ⌘B/⌘I/⌘U); a Kit control keeps Space/Enter.
3. Window shortcuts and menu items' keys, in tree order, from `AppSpec::on_key`. Any ⌘/Ctrl chord
   a field does not use (⌘R, ⌘F, ⇧⌘F, ⌥⌘M) gets here even while typing; plain keys do not. With
   nothing focused, they hear every key.

So "focused editor beats shortcut" holds for what the editor uses, and ⌘/Ctrl shortcuts win
otherwise. Key repeat fires only with `.repeat()`. A disabled shortcut or item, or one inside a
disabled menu, does not take the key.

**Menus.** Top-level `h.menu`s form the app's menu bar (`.app()` puts items into the application
menu); nested ones are submenus. `select` arrives when an item is picked or its keys are pressed
(step 3 above). A `role` (`undo`, `redo`, `cut`, `copy`, `paste`, `selectAll`, `minimize`,
`close`, `quit`, `toggleFullScreen`) is a standard item: its label and keys are the platform's
and the action runs without a message; editing roles act on the focused field and so never steal
keys from it.

| Platform | Menus | Keys |
| --- | --- | --- |
| macOS | Native menu bar (`AppHandle::set_menu`, `MenuItem::key_equivalent`), replaced on every change; the runner adds Rune's `standard_menus()` (Edit, Window), so roles AppKit already has are skipped | Window `on_key` first (Rune routes key equivalents through it, once), then AppKit |
| Windows, Linux | None: Rune has no in-window menu bar and `set_menu` is unsupported. Apps that want one draw it (`EffectView::menus()` describes the bar, `pick_menu_item` fires an item) | Same precedence, from `on_key` |
| iOS, headless | None | Same, from `on_key` (hardware keyboards) |

**Hot reload.** The menus and key table are derived from the node table, which a swap replaces, so
after a reload the bar is the new code's and nothing is added twice. A Rust host calls
`EffectView::on_key` from its `AppSpec::on_key` and `with_menu_bar(f)` to receive `MenuItem`s; the
runner does both.

**Tests.** `crates/effect-rune/tests/commands.rs` synthesizes key events against a headless runtime
(fires on the chord only; a focused field keeps typing and editing chords; `focusWithin` scope;
unmount and disable; menus and roles). `crates/effect-rune-runner/tests/todo.rs` drives the todo
example with `Harness::chord("mod+n")`, including a hot swap that renames a menu item.

### 4.9 Text ranges: selection, highlights, find

Read-only text reports what the user selects and paints ranges the Model chooses: comments
anchored to words, find in page (`crates/effect-rune/src/ranges.rs`, protocol v6). Both build on
Rune's own text selection (`El::selectable`, `El::on_selection_change`) and paint-only highlights
(`TextHighlight`, rune-kit's `Markdown::highlights`); nothing is laid out again for them.

**Offsets.** Every range crosses as `{ start, end }` in **UTF-16 code units**, like
`kit.textArea`'s selection (4.5): an `h.text`'s offsets index its text, a `kit.markdown`'s index
its `source`. A comment is therefore two numbers in the Model that stay valid however the text
draws (window width, theme, rewrapping, `streaming`) and change only when the text does. For
Markdown the source offsets come from rune-kit's `Rendered::source_ranges`, which maps drawn text
back to the source; a highlight over syntax (`**`, a link's URL) paints only the text it draws.

**Selection.** `h.text.selectable()` makes a text selectable (Markdown is by default). With a
`selection` handler the element sends `{ start, end, text, rect, backward }` when a drag releases
or the keyboard selects (not on every drag frame), and no payload (JS gets `undefined`) when the
selection clears or leaves it; repeats are dropped. `text` is what was drawn (Markdown formatting
dropped), `rect` the box around the texts holding it in window points.

- **Across elements.** Rune keeps one selection per window, which may run through several texts
  and Markdown blocks. Each element hears only its part: an `h.text` its own range, a
  `kit.markdown` one source range from its first selected character to its last, blocks between
  included, and `text` the drawn blocks joined by `\n`. A selection running from one element into
  another sends one event to each; the Model joins them if it wants. There is no single range
  that spans two elements.
- **Limits.** Markdown source offsets come from matching the drawn texts to rune-kit's
  `Rendered::texts()` blocks (paragraphs, headings, list items, table cells, code). Drawn text that
  is no block (list markers, a mermaid diagram's labels, a code frame's chrome) is in `text` but
  adds nothing to `start..end`; a selection made only of such text sends no range (`undefined`).
  `rect` is the box around the selected texts' elements, not the selected lines: for those, hang
  a popover from the selection (below).

**Highlights.** `highlights: [{ start, end, id?, tone?, current? }]` on `h.text` and
`kit.markdown` paint ranges behind the text. `tone` is `find` (Kit's find-match yellow, the
default), `accent`, `info`, `success`, `warning` or `danger`, from Kit's palette for the current
theme; `current` adds the current-match fill and ring. Overlapping highlights both paint. A
highlight with an `id` is named in the window as `"{elementKey}~{id}"` (Rune's highlight key, an
`ElementInfo` with role `mark`), which three things use:

- a press on it sends `highlightPress: { id }` (Rust finds the mark under the press point with
  `Tx::read_elements`; the press still selects or follows a link as usual),
- `h.popover.anchor(elementKey).highlight(id)` hangs a popover from it (a comment's thread),
- `RuneCommand.scrollToHighlight(ref, id, f, { block? })` (`Request::ScrollToHighlight`) scrolls
  it into view, centred with `block: "center"`.

**Find.** `kit.markdown`'s `find: { query, caseSensitive?, current? }` paints every match of
`query` in the drawn text (rune-kit's `markdown::find`, case folded by default) as `find`
highlights with ids `find-0`, `find-1`, …, `current` marking one, and sends `find: { query,
count }` when the count for a query changes. Find next is the Model bumping `current` and
running `scrollToHighlight(ref, "find-" + current)`. `h.text` has no `find`: its text is in the
Model already, so the Model computes the ranges and passes `highlights`.

**Popovers on a selection.** `h.popover.selection()` hangs from the window's selection (the box
around its line rects, `Cx::selection_rects`) while there is one, else from `anchor`; it reruns as
the selection moves, with no JS round trip. Presses inside it keep the selection
(`El::keeps_text_selection`), so a Comment button can act on it before it clears;
`RuneCommand.clearSelection(f)` (`Request::ClearSelection`) clears it afterwards. The pattern
(`examples/markdown`, its notes page): `selection` stores the range, a selection popover shows
Comment, Comment appends `{ start, end, id }` to the Model's notes (rendered as `highlights`) and
clears the selection, `highlightPress` opens the note's popover anchored with `.highlight(id)`.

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

### 5.1 Host streams

A host function answers once. A host stream sends many values: a daemon's events, a file being
tailed, a progress feed. Rust pushes into a `StreamSink<T>`; TS gets a typed `Stream`.

```rust
HostFunctions::new()
    // On a thread of its own: blocking I/O is fine. `Err(e)` fails the TS Stream with `e`.
    .add_stream_blocking("latestStories", |a: After, sink: StreamSink<Story>| {
        while let Some(story) = next_story(&a)? {
            if sink.send_blocking(story).is_err() { break } // the script stopped listening
        }
        Ok::<_, FeedError>(())
    })
    // Or async, on the same executor as `add`: `sink.send(v).await` waits for room.
    .add_stream("ticks", |every: u64, sink: StreamSink<u64>| async move { /* ... */ Ok::<_, ()>(()) })
```

```ts
const latestStories = RuneHostFn.stream("latestStories", {
  args: Schema.Struct({ after: Schema.Number, topic: Schema.NullOr(Schema.String) }),
  item: Story,          // each value is decoded with this
  error: FeedError      // the producer's Err, decoded; omit for HostCallError
})
// Stream<Story, FeedError | HostCallError, RuneHost>
Subscription.make("live", latestStories({ after, topic }).pipe(Stream.map(Message.Arrived)))
```

- **Sink.** `send(v).await` / `send_blocking(v)` return `Err(Closed)` once the script stopped
  listening; `is_closed()`, `closed().await` (to `select!` a slow wait against) and
  `on_close(f)` (runs `f` once, on close, from the closing thread: shut a socket down there to
  end a blocked read) tell the producer to stop. Returning `Ok(())` ends the Stream; `Err(e)`
  fails it with `e` (JSON, decoded by `error`). Bad arguments, an item that does not encode or a
  producer panic fail it with `HostCallError`. An async producer is dropped at its next wake
  after a close, like a cancelled call.
- **Buffer and backpressure.** Each stream has a bounded queue between the producer thread and
  the `effect-js` thread, sized and ruled from TS: `latestStories(args, { capacity, strategy })`
  (default 256, `"suspend"`). `suspend`: a full queue makes `send` wait until JS takes values
  (the socket is not read meanwhile); `dropping`: the new value is lost; `sliding`: the oldest is.
- **Batching.** The producer wakes JS only when the queue goes from empty to not empty; a pull
  takes everything queued as one chunk, which `Stream.fromPull` hands on as one `Chunk`. A burst
  of 10k values costs a handful of JS wakeups, not 10k. Values arrive on the `effect-js` thread
  and microtasks are drained after each wake, as for calls. A pull that finds values without
  having waited yields (`Effect.yieldNow`) first, so a producer that keeps the queue full gets
  one event-loop turn per batch and never runs the script into its `time_limit`.
- **Cancellation.** Closing the Stream's scope (a `take` is satisfied, the fiber is interrupted,
  a Subscription goes away, the runtime shuts down) closes the queue: waiting `send`s return
  `Err(Closed)`, `on_close` callbacks run, an async producer is dropped. Each producer's thread
  ends when it returns; `effect_rune_js::running_host_threads()` counts them for leak tests.
- **Live.** No separate API: `RuneLive.drive(key, name, stream)` takes any Stream, so a host stream
  can drive a `Live` value without commits.
- **Measured** (arm64 Mac, debug build). Rust to the JS inbox (`crates/effect-rune-js/tests/streams.rs`):
  100k values in about 10 ms (10M/s), one value p50 8 µs, p99 32 µs. Through `RuneHostFn.stream`
  with Schema decoding per item (`examples/presets/tests/streams.rs`): 100k items in about
  205 ms (480k/s), one value sent to its `runForEach` p50 30 µs, p99 0.1 to 0.6 ms. 1000
  open/close cycles take about 0.4 s and leave no thread.

## 6. Two ways to ship

The same TS app runs in both. They use the same adapter, the same `Commit`/`Event` protocol, the
same QuickJS runtime on the `effect-js` thread and the same `EffectView` on the Rune side; they
differ in who owns the Rust `main`.

| | Library | Runner |
| --- | --- | --- |
| You write | Rust app + TS | TS only |
| You install | Rust toolchain, Rune (git dep) | `npm i @just-be/effect-rune` |
| Rust `main` | yours | prebuilt `effect-rune` binary (or a custom runner, below) |
| Custom views | `Registration`s | Kit + layout tags only |
| Host functions | your Rust, any you register | the runner's standard services |

Every TS entry ends the same way, so one file works in both:

```ts
import { RuneApp } from "@just-be/effect-rune"
RuneApp.run(App) // App: the root effect/ui component
```

`RuneApp.run` connects to the `__rune` globals from the native prelude. Before the first commit it
sends a `Hello` with the protocol version; a host that speaks a different version shows an error
card naming both versions instead of rendering garbage.

### 6.1 Library

Sections 2–5: your Rune app owns `S`, puts an `EffectView` in it, registers its own views and host
functions, and starts `EffectRuntime::spawn`. `effect-rune-build` bundles the TS from `build.rs`.
This is the base the runner is built on.

### 6.2 Runner: `effect-rune run app.ts`

For apps with no Rust. The runner is the library with fixed choices, compiled once and shipped as
a binary per platform, so a TS developer never installs Rust, Rune's toolchain pin or its system
build dependencies.

**Commands** (the `effect-rune` npm bin):

- `effect-rune run app.ts`: bundle, open a window, run. `--watch` rebuilds on save and reloads the
  bundle in the open window (`effect/ui`'s `hot` hook keeps Model state where it can).
- `effect-rune bundle app.ts -o app.js`: the bundle alone (what `effect-rune-build` calls too, so
  library and runner bundles are built the same way).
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

| Service | TS | Runner |
| --- | --- | --- |
| HTTP | Effect `HttpClient` layer | Rust HTTP client on Rune's task pool |
| Preferences | `KeyValueStore` layer | Rune's `prefs` in the app's config dir |
| Files | `RuneFiles` (app data dir, open/save dialogs) | `std::fs` + Rune's file dialogs |
| Clipboard, open URL, notifications | `RuneShell` | Rune's clipboard and `Tx::open_url` inside an `AppHandle::update`; `rune-notify` |
| Sockets | `RuneSocket.lines(address, options)` / `.json(address, schema, options)` | Host stream `effect-rune/socket.lines` (section 5.1): a Unix socket or TCP reader thread |

`RuneSocket` reads a daemon's line protocol (NDJSON events) as a `Stream`, without polling or a
long-poll call: `{ unix: "~/.app/daemon.sock" }` or `{ tcp: "127.0.0.1:7777" }`, an optional
`send` written on connect (a subscribe request), `maxLineBytes` (1 MiB) and the stream buffer.
Closing the Stream shuts the socket down, which ends the blocked read at once. Failures are a
`SocketError` with a `reason` (`badAddress`, `connect`, `write`, `read`, `lineTooLong`, and
`decode` for `.json`). We chose a socket reader over a "spawn a process, stream its lines"
service because the case that asked for streams is a daemon socket, and a shell service would
be a far larger surface to keep stable (arguments, environment, stdin, exit codes, killing).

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
  `@just-be/effect-rune-win32-x64-msvc` (M5)

All are published together with one version; the bin refuses a binary whose version differs. No
`postinstall` download. Binaries come from CI release builds (`lto`, stripped). Rust users can also
`cargo install --git` the runner crate.

### 6.3 Packaging a finished app

`effect-rune package app.ts` (M7) copies the runner binary (prebuilt or custom) and the
production bundle into this platform's installable: a signed `.app` (zipped; notarized when given
credentials), a per-user MSI, or an AppImage. Name, id, version, icon and publisher come from
`package.json` (`"effectRune"`, then the package's own fields), window options as for `run`.
Details in "M7 as built".

## 7. Package and crate layout

```
effect-rune/
├── Cargo.toml                 # [workspace] members = ["crates/*", "examples/*"]
├── package.json               # bun workspaces: ["packages/*", "examples/*"]
├── crates/
│   ├── effect-rune/           # EffectView, Registration, Registry, Emit, protocol types, El building
│   ├── effect-rune-js/        # EffectRuntime: effect-js thread, rquickjs, prelude, timers, host functions
│   ├── effect-rune-kit/       # rune-kit controls as registrations (Registry::kit())
│   ├── effect-rune-runner/    # Runner builder (lib) + the prebuilt `effect-rune-runner` binary
│   ├── effect-rune-ios/       # iOS host: LayerHost + effect-js thread, C ABI + header, Swift EffectRuneView
│   └── effect-rune-build/     # build.rs helper: runs `effect-rune bundle` into OUT_DIR (→ bytecode later)
├── packages/
│   ├── effect-rune/           # npm "@just-be/effect-rune": adapter, h/kit, defineRuneView, RuneApp, services, CLI bin
│   └── platform/              # npm "@just-be/effect-rune-<os>-<arch>": one prebuilt runner binary each (CI-filled)
├── examples/
│   ├── counter/               # buttons, toggle, slider, text, keyboard shortcut
│   ├── counter-ios/           # the counter as an iOS app: staticlib crate + Xcode project (ios/)
│   ├── presets/               # app registration (segmented picker), container registration
│   ├── form/                  # text fields, controlled values, validation in the Model
│   ├── feed/                  # virtualList, async Commands, host functions, Live progress
│   ├── markdown/              # kit.markdown, kit.mermaid, kit.image; links routed by the model
│   ├── gallery/               # every tag, used by headless snapshot tests
│   ├── todo-ts/               # TS only: `effect-rune run`, no Cargo.toml
│   └── presets-runner/        # custom runner: Runner + an app registration
├── spikes/                    # runtime checks behind section 2 and the appendix (kept)
└── docs/DESIGN.md
```

- npm `@just-be/effect-rune` (bin `effect-rune`): peer dep `effect ^4.2.0` (Effect UI is `effect/ui` in it); dependency `esbuild`; `optionalDependencies` on the `@just-be/effect-rune-<os>-<arch>`
  platform packages, same version. Subpaths: `@just-be/effect-rune/services` (standard host
  services), `@just-be/effect-rune/runtime` (the native prelude's polyfills, for tests). `bin`: `effect-rune`.
- crates: `effect-rune` does not depend on QuickJS (it only needs the protocol types and an
  `EventSender`, which keeps it testable with a fake transport); `effect-rune-js` is the runtime.
  `effect-rune-runner` depends on both and on `effect-rune-kit`. Features:
  `effect-rune-js/watch` (reload the bundle when its file changes).
- Rune is not on crates.io (its crates are `0.0.1`, and `rune-core` on crates.io is a different
  project): git dependency pinned to a rev in the workspace, our crates `publish = false` until Rune
  publishes. Toolchain pinned to Rune's (`1.99.1`).
- Examples build their TS from `build.rs` through `effect-rune-build`, so `cargo run -p counter` is
  the one command (Node or Bun on PATH; mise installs it). `todo-ts` runs with
  `bunx effect-rune run app.ts` against the locally built runner.
- Releases: one CI workflow builds the runner for each desktop target, fills the
  platform packages, and publishes all npm packages with one version.

## 8. Plan

### Milestones (macOS first)

| # | Goal | Done when |
| --- | --- | --- |
| M0 | Skeleton | Cargo + bun workspaces, Rune git dep builds, CI on macOS (fmt, clippy, test, `bun test`, typecheck), protocol types with generated TS. |
| M1 | Counter (library) | `effect-js` thread with timers and teardown; adapter (`Host` → dirty set → `Commit`), `Hello` handshake, `RuneApp.run`; `EffectView` apply + memoized view; `row`/`col`/`box`/`text`/`spacer`; Kit `button`/`toggle`/`slider`; `hold_frame` on events. Tests: TS adapter against a fake transport; Rust apply/view unit tests; headless Rune run that presses the button and reads the element tree. |
| M2 | Real apps (library) | Registrations (leaf, container, typed events, schema fixture test), `textField` with revisioned controlled values, `scroll`, full `style`, Kit tokens, error cards, focus/scroll requests, `examples/presets` and `examples/form`. Headless tests for scoped lifetimes (acquire/release order, async finalizers) and failure isolation. |
| M3 | Async, lists, motion (library) | Host functions with off-thread completion, `virtualList` (+ benchmark to decide windowing), Kit `list`, transitions, `matched`, commit motion, `Live` bindings, `examples/feed`. Bytecode precompile if startup > 50 ms. **The macOS library is complete here.** |
| M4 | Runner (macOS) | `effect-rune run/bundle/init` CLI, esbuild bundling with source maps, `--watch` reload (keeping Model state through `effect/ui`'s `hot` hook where it applies), window options from `package.json`, `Registry::kit()`, standard services (HTTP, preferences, files, shell), custom runners via `Runner`, `@just-be/effect-rune-darwin-*` packages from CI, `examples/todo-ts`. Done when `npm i @just-be/effect-rune && npx effect-rune run app.ts` opens the todo app on a clean Mac. |
| M5 | Windows, Linux | CI on both; runner packages for `linux-x64-gnu`, `linux-arm64-gnu`, `win32-x64-msvc`. Done when `todo-ts` runs from `npx effect-rune run` on each. |
| M6 | iOS | Library on `aarch64-apple-ios` (compile verified), Rune's iOS shell, counter on a simulator. No runner on iOS (apps there are built in Xcode anyway). |
| M7 | App packaging | `effect-rune package`: signed, notarized `.app`; MSI; AppImage (section 6.3). Done when `todo-ts` installs and runs from each on a clean machine. |

### M1 as built (changes to the plan above)

- **Kit registrations live in `effect-rune`** (`effect_rune::kit`, `Registry::kit()`), not a
  separate `effect-rune-kit` crate. Three controls did not justify a crate; split it out when the
  M2 controls grow it (or when the runner needs Kit without the rest).
- **`effect-rune-build` runs `bun build`** (`--target=browser --format=iife
  --conditions=production --minify`), the command the spikes used. The `effect-rune bundle` CLI
  (esbuild, source maps) is M4; the helper's signature (`bundle(entry, env_var)`) stays and it
  switches to the CLI then.
- **Registered nodes are not memoized.** A Kit slider keys its own root (`{key}-field`), and
  `memo` replaces a subtree root's key with the memo id, which broke the slider's keys. So
  `EffectView` memoizes layout and text nodes only; a registration builds whenever its parent
  does, and gets the node's key on its root when it set none. Registrations are leaves or thin
  wrappers, so this costs little; revisit with a per-registration memo flag in M2 if a heavy one
  shows up.
- **`EffectRuntime::start(script, options, sink)`** sits beside `spawn(script, handle, lens)`:
  the same thread with any transport. A headless `Runtime` has no `AppHandle` loop, so the
  headless tests (`examples/counter/tests/headless.rs`) use it with a channel and apply the
  messages with `Runtime::update`, as `AppHandle::update` would.
- **Teardown**: the example takes its `EffectRuntime` out of the state in `App::on_quit` and
  shuts it down there (closes the adapter's scope, waits up to `shutdown_timeout` for async
  finalizers). ⌘Q exits 0 after it.
- **Rune's `--snap`/`--script`/`--tree` need its tooling**, which is on in debug builds only
  (or with Rune's `tooling` feature). A release binary given `--snap` opens a window instead.

### M2 as built (changes to the plan above)

- **Protocol v2** (`PROTOCOL_VERSION = 2`). Section 3.2's `controlled: Option<Controlled>` is
  not a separate field: a controlled input's value is an ordinary prop (`kit.textField`'s
  `value`) and `NodeRecord.rev: u32` says which input revision the record answers. `Event.rev`
  is `u32` too. `Request` is `Focus { node, ring } | Blur | ScrollIntoView { node } |
  ScrollCenter { node } | ScrollToBottom { node }`; arbitrary `scroll_to(node, x, y)` waits
  for an app that needs it. Rust carries requests out through `Tx` after it applies the commit
  that carries them, so a request for a node created in the same commit finds it.
- **Revisions (4.3) as built**: the UI thread keeps a `TextEdit` and the latest local `rev` per
  input node (`EffectView::input`). Each edit bumps `rev`, sends `change` with it and holds the
  frame. A record whose `rev` is older than the local one is ignored; an equal one is
  authoritative: if its value differs (rejected or reformatted, e.g. the form's upper-cased
  invite code), the field takes it, keeping the selection unless the caret was at the end. JS
  bumps the node's `rev` to the event's before dispatch, so every record it sends after the
  edit answers it. A composing (IME) field is never overwritten. Tests: 14 in
  `crates/effect-rune/tests/inputs.rs` (bursts, replies out of order and two edits late,
  rewrites, composition), 10 TS adapter tests, and `examples/form/tests/form.rs` through the
  real JS thread with a slow Model (40 ms per keystroke, replies a few edits behind): the field
  shows exactly what was typed after every key. Disabling the stale-revision check makes the
  slow-Model and rewrite tests fail, so they do test it.
- **Text field edits do not rebuild through commits**: `EffectView` folds a hash of every
  input's `TextEdit` into the memo versions, so typing re-renders the field's path at once.
- **Focus and scroll are Commands**, `RuneCommand.focus(ref, f, { ring })`, `blur`,
  `scrollIntoView(ref, f, { block: "center" })`, `scrollToBottom`, mirroring `HtmlCommand`:
  they run right after the render commits (`effect/ui`'s onCommit marker), resolve the ref,
  and report `{ found }`. `found` says the ref named a live node in JS; Rust silently skips a
  key that is gone by the time the request lands. The adapter reaches the surface through a
  `RuneHost` service that `RuneApp` provides.
- **`scroll` is a style** (`scroll: "y" | "x" | "xy"`, `stickBottom`), not a tag; `onScroll`
  events wait for M3 (virtual lists need them).
- **Style grew Kit tokens**: `font` (Kit type roles: `ui`, `uiMedium`, `small`, `body`, `mono`,
  …), `radius` as points or a Kit token (`xs`..`xl`, `full`), `shadow` as a Kit elevation,
  `textAlign`, `lines`, `truncate`, `selectable`, `aspect`, `help`, plus palette color names
  beyond the first few (`page`, `hover`, `scrim`, …).
- **Error cards**: one Rust `error_card` renders all failures: an unknown registration or props
  that do not decode (in place of that node only), a failed script (the whole surface), and
  JS fallbacks through `kit.errorCard`, which `RuneApp` uses for a failed root.
- **Kit registrations** are still in `effect-rune` (`button`, `toggle`, `slider`, `textField`,
  `errorCard`); `kit.textField` is Kit's `Field` + `TextInput` (label, placeholder, error,
  clear button, secure). `kit.list` moves to M3 with `virtualList`.
- **App registrations**: Rust `Registration::leaf`/`container`/`text_input`; TS
  `defineRuneView(name, { event })`/`defineRuneContainer`, where the optional `event` Schema
  decodes the registration's events (an undecodable payload throws: a Rust/TS contract bug).
  Props are typed in TS only; Rust decodes them with serde and shows an error card on mismatch.
- **Headless test harness** is shared: `effect_rune_js::testing::Harness` behind the
  `testing` feature (press, type, keys, focus, rects, logs, `until`). The lifetime and failure
  fixtures live in `examples/presets/fixtures/` (bundled by its `build.rs`) until
  `examples/gallery` exists.
- **CI** (`.github/workflows/ci.yml`, an M0 item that was missing): macOS 15, mise for the
  toolchains, `Swatinem/rust-cache` for `~/.cargo` and `target/` (Rune compiled from git),
  fmt, clippy `-D warnings`, `cargo test`, a check that the generated protocol TS is committed,
  the adapter's `bun test`, and `bun run check`.
- **Snapshots use virtual time, JS timers wall time**: `--snap --at 2` renders after 2 s of
  Rune's clock, but the script's timers run on the JS thread's real clock, so a ticking
  Subscription shows fewer ticks in a snapshot than the timestamp suggests.

### M3 as built (changes to the plan above)

- **Protocol v3** (`PROTOCOL_VERSION = 3`). `NodeRecord.live: Vec<LiveBinding>`
  (`{ prop, live, smooth? }`, `prop` one of `opacity`, `scale`, `rotation`, `blur`, `offset`);
  `Commit.motion` is `Default | Instant | Animated | Spring { duration, bounce }`: section 4.7's
  `Spring(name)` became numbers, since named springs are Kit tokens that the JS side has no names
  for. `Kind::VirtualList` is new; `Style` gained `enter`, `exit`, `matched` and `layout`.
- **Host functions.** Rust: `HostFunctions::new().add(name, async fn)` /
  `.add_blocking(name, fn)` in `Options::host`. Arguments and results are serde JSON. Each call
  runs on its **own thread** (a small park/unpark executor), not on `rune::task::spawn` as section
  3.4 said: the `effect-js` thread is not Rune's, and a thread per call keeps a blocking function
  harmless. A function that needs tokio enters its own runtime. The reply goes through the JS
  inbox and settles the call's callback; interrupting the Effect cancels the call (the future is
  dropped at its next wake). TS: `RuneHostFn.call(name, args)` and the typed
  `RuneHostFn.make(name, { args, success })` (Schema-encoded args, decoded result), both failing
  with `HostCallError` (not registered, `Err`, or a result that does not decode).
- **`virtualList`** (`h.virtualList.rowHeight(56)`): every row's record still goes over the
  protocol (cheap), and Rust builds `El`s only for the mounted window. With
  `EffectView::with_reader(|s| &s.fx)` it uses `El::virtual_rows` (rows built by index from
  `&S`); without one it falls back to `El::virtualize` over memoized rows. The benchmark
  (`crates/effect-rune/tests/virtual_bench.rs`, release, one row change and a scroll frame):

  | mode | rows | mount ms | change ms | scroll ms/frame |
  | --- | ---: | ---: | ---: | ---: |
  | full (no windowing) | 100 | 2.1 | 0.16 | 0.05 |
  | full | 1,000 | 16.2 | 1.18 | 0.25 |
  | `virtualize` | 1,000 | 1.9 | 0.20 | 0.11 |
  | `virtualize` | 10,000 | 8.5 | 1.90 | 0.29 |
  | `virtual_rows` | 100 | 0.9 | 0.11 | 0.10 |
  | `virtual_rows` | 1,000 | 0.9 | 0.12 | 0.15 |
  | `virtual_rows` | 10,000 | 1.4 | 0.16 | 0.16 |

  Decision: `virtual_rows` from records; no windowed JS mode (it would add a round trip on
  every scroll). Use `virtualList` past about 100 rows; a plain `col` with `scroll` is fine below.
  Rune mounts the viewport plus two viewports of overscan (at least 32 rows).
- **Kit `list`** (`h.kit.list`): `rune_kit::List` with `items` (`label`, `group`, `selected`),
  `active`, `divider`, `emptyMessage`, and an optional search field (`searchPlaceholder`) whose
  text is a controlled `value` like a text field's. Events: `select` (row index), `change` (search
  text). Filtering is the Model's job. Kit keys the rows `item{i}` and the field `input`.
  It is for short lists; long ones are a `virtualList`.
- **Kit breadth** (`kit.listRow`, `checkbox`, `segmented`, `tabs`, `select`, `sheet`,
  `splitView`; `examples/app-shell` uses all of them). Props and events are the typed
  `protocol/*Props.ts` (ts-rs). Icons are the `IconName` union, the glyphs rune-kit ships; a row's
  status is `busy | attention | unread`. `secure: true` on `kit.textField` masks the text and
  disables copy, with the controlled-input protocol unchanged.
- **Stateful registrations.** Some state is the UI thread's, not JS's: whether a select's
  listbox is open, a pane's width while the user drags it. `Registration::stateful(name,
  container, overlay, build)` gives the build a `Ctx` with that node's `NodeState` (kept in
  `EffectView` beside the text inputs, dropped with the node), the `Emit`, the children and the
  window's overlay `layer`. Overlay registrations (`select`, `sheet`) build twice: in the tree
  they draw nothing (a trigger for `select`), and `EffectView::view` builds them again outside any
  memo into the window's layer (`rune_kit::root(base, layers)`), so a popup sits above the whole
  window and Rune's modal focus trap and Escape handling apply. A sheet's `open` is JS's
  (controlled): Escape, the close button and an outside press send `close` and the sheet stays
  until the Model answers. A select's `value` is JS's too; its open flag is not.
- **Pane layout is reported, not driven.** `splitView` panes take `width`, `open`, `min`, `max`
  as props. Rune owns the width while a drag is in flight and nothing is sent mid-drag; once it
  settles (and on a toggle), `resize` carries `{ pane, width, open }`. Setting the same values
  back is a no-op (no echo); setting different ones applies.  `title` goes in the title band.
- **Motion (4.7) as built.** Per node: `enter`/`exit` take rune-luau strings (`fade[:o]`,
  `scale[:s]`, `slide-up|down|left|right[:pts]`, `blur[:sigma]`, `spring:<secs>[:<bounce>]`,
  `none`); a string that does not parse is logged and the node renders without it. `matched: id`
  is `El::matched`. `layout` differs from the plan: Rune already springs every node to its new
  frame on an animated commit, so `layout: true` adds `El::animate_layout` (horizontal motion of a
  row's contents) and `layout: false` lands that node at once. Per commit: `$.viewTransition(types)`
  goes through the adapter's `Host.viewTransition`; `["instant"]` gives `Instant`,
  `["spring:<secs>[:<bounce>]"]` gives `Spring`, anything else gives `Animated`, and the motion
  applies to that one commit only. Per-message motion (`.on("press", Msg, { motion })`) is not
  built: `viewTransition` in `update` covers it.
- **Live bindings.** `.live(prop, name, smooth?)` binds a node's paint to a named `Live`;
  `RuneLive.set(name, value)` sets it from the JS thread (number, or `[x, y]` for `offset`) and
  `RuneLive.drive(key, name, stream)` is a Subscription that sets it from a `Stream`. A name keeps
  the kind it was first set with. No commit, no `update`, no view rerun; Rune samples the value on
  the next frame and wakes the window. Optional `rest` springs from the plan were left out (no
  use for them yet).
- **`examples/feed`**: a story feed. Pages come from `fetchStories` and live polling from
  `fetchLatest`, two blocking host functions with 350 ms latency and an offline switch for tests.
  (Later: the polling became the `latestStories` host stream, section 5.1.)
  It has a `virtualList` of 56-point rows (vote button, hide, slide-down/fade motion), a Kit list
  of topics with search, a loading dot pulsed by a `Live` value, and an error card with a retry.
  It has 7 headless tests (`examples/feed/tests/feed.rs`), a startup measurement
  (`tests/startup.rs`, ignored by default) and a `snap.json`.
- **Tests added in M3**: `crates/effect-rune/tests/motion.rs` (6: enter/exit, instant, layout
  spring, `layout: false`, matched flight, Live without commits; mutation-checked),
  `motion.rs`/`live.rs`/`host.rs` unit tests, `packages/effect-rune/test/m3.test.ts` (adapter:
  motion, live bindings, host calls, virtualList, kit list), and the feed's tests. `bun run test`
  at the root runs the adapter's tests and then `cargo test --workspace`.
- **For M4 (runner)**: the runner's standard services (HTTP, preferences, files, shell) are
  `HostFunctions` it registers itself, with the same JSON bridge. `RuneHostFn.make` is the TS
  side, so the runner should ship a typed TS module for its services. The runner has to call
  `with_reader` (or `virtualList` falls back to `virtualize`). Startup is about 19 ms for a
  206 KB bundle, so `--watch` reload can re-evaluate from source; source maps (M4) only add parse
  time. `Harness::keys()` lists element keys and paths when writing a headless test.

### M4 as built (changes to the plan above)

The runner works as section 6.2 describes: `npm i @just-be/effect-rune` then
`npx effect-rune run main.ts` opens `examples/todo-ts` from packed tarballs in a clean folder.
What differs, and what was settled along the way:

- **Crates and packages.** New `crates/effect-rune-runner`: a lib (`Runner`, `RunnerState`,
  `services`, `config`) and the `effect-rune-runner` binary (`Runner::from_args().run()`). Kit
  stays inside `effect-rune` (`Registry::kit()`, as in M1), so there is no `effect-rune-kit`
  crate. There is no `packages/platform/` folder: `scripts/pack.mjs` writes the platform
  packages from a built binary at pack time, and adds the `optionalDependencies` to the library's
  tarball, so the repo's `package.json` names no unpublished packages.
- **The CLI** (`packages/effect-rune/cli/`, plain JS with JSDoc types, runs under Node or Bun):
  `run`, `bundle`, `init`, `--version`. The runner binary is found in this order: `--runner`,
  `EFFECT_RUNE_RUNNER` (an explicit override: it beats the app's own setting; relative to the
  working folder; `cli/runner.js` `chooseRunner`, tested in `test/runner.test.ts`), `"effectRune.runner"` in `package.json` (a binary, or a crate folder
  that `run` builds with `cargo +<rust-toolchain.toml channel> build --release`; the explicit
  channel beats a version manager's `RUSTUP_TOOLCHAIN`), the platform package, then this repo's
  `target/{release,debug}`. A runner from a platform package must report the CLI's exact version
  (`effect-rune-runner --version` prints `effect-rune-runner X protocol N`); custom runners skip
  that check, and the `Hello` handshake still checks the protocol.
- **Window options.** `"effectRune": { title, size, minSize, resizable, theme, appId, runner }`
  in `package.json`, overridden by `--title`, `--size WxH`, `--min-size`, `--resizable`,
  `--theme`, `--app-id`. `theme` is `system | light | dark` (the runner compiles in Rune's
  default theme only; named theme crates wait until someone asks). `appId` names the config and
  data folders. Arguments after `--` go to Rune (`--snap`, `--tree`, `--script`, `--realtime`).
  The prebuilt runner is built with `--features tooling`, so those work in release.
- **Bundling.** esbuild 0.28 (a dependency of the npm package): one IIFE, `es2022`, platform
  neutral, external source map. `run` writes to the app's `node_modules/.cache/effect-rune/`
  (else the temp folder). A `--prod` run uses production conditions and minifies. Source maps load with the script
  (`Script::with_source_map`); `effect_rune_js::sourcemap` remaps error stacks to `app.ts:line:col`
  in the error card and the log.
- **`--watch` and hot reload.** The dev bundle comes in two parts: `vendor.js` (every
  `node_modules` import, evaluated once) and `app.js` (the app's own modules, which register on
  `__rune.hot`). The **CLI**, not the binary, watches the sources: esbuild's watch mode rebuilds
  `app.js` and the CLI writes `reload` on the runner's stdin (the plan had the binary watching
  the bundle file; the stdin line is simpler and has no partial-write race). The runner calls
  `Reloader::hot`, which evaluates the new `app.js` and swaps components through
  `effect/ui`'s `Symbol.for("effect/ui/hot/swap")` hook (the app is mounted with `hot: true`
  under `--watch`). A component keeps its Model when its Model schema still accepts the old
  value and its structure (layer, parts, subscriptions) is unchanged; otherwise the runner
  restarts the script (a full re-run is about 20 ms) and logs `restarting`. Reload costs about
  100–200 ms, mostly esbuild.
- **Services** (`effect-rune/<service>.<fn>` host functions; TS in `@just-be/effect-rune`'s
  `services.ts`, also re-exported from the root). Every call is an `Effect` failing with
  `HostCallError` and needing `RuneHost`, which `RuneApp.run` provides.

  | TS | Host functions | Rust |
  | --- | --- | --- |
  | `RuneHttp.request/get/post/put/patch/delete/getJson`, `text`/`bytes`/`header` | `http.request` | `ureq` 3, blocking, on the call's own thread |
  | `RunePrefs.get/set/remove/keys`, `layerKeyValueStore` (Effect `KeyValueStore`) | `prefs.*` | `rune_core::prefs::Prefs` in the app's config dir |
  | `RuneFiles.dirs/readText/readBytes/readJson/writeText/writeBytes/writeJson/stat/exists/list/makeDir/remove` | `files.*` | `std::fs`; `~` expands to home |
  | `RuneFiles.openDialog/saveDialog/folderDialog` | `files.*Dialog` | Rune's native file dialogs, in `AppHandle::update` |
  | `RuneShell.run/output` (args, cwd, env, stdin, timeout), `openUrl`, `openPath` | `shell.*` | `std::process`; `Tx::open_url`/`open_path` |
  | `RuneClipboard.copy/read` | `clipboard.*` | Rune's clipboard, in `AppHandle::update` |

  Deviations from 6.2: HTTP is a small `RuneHttp` module, not an Effect `HttpClient` layer (an
  `HttpClient` over one host function is a thin wrapper an app can write; the module avoids
  pinning `effect/unstable/http`). Calls run on their own threads like every host function
  (M3), not on Rune's task pool. **Notifications are not built**: `rune-notify` needs an app
  bundle identity on macOS that `effect-rune run` does not have; they belong with packaging (M7).
  Bytes cross as base64 (`effect/encoding/Base64`).
- **`Runner`** is the builder both the binary and custom runners use: `Runner::from_args()` or
  `Runner::new(config)`, then `.registry(fn() -> Registry<RunnerState>)` (default
  `Registry::kit`), `.host_functions(|h| h.add(...))`, `.without_services()`, `.dirs_root(path)`
  (tests), and `.run()` or `.app()`. It sets `with_reader`, so `virtualList` uses
  `virtual_rows`. `effect-rune init --rust` writes such a crate (`runner/`) with Rune's
  `[patch.crates-io]` block (a dependency's patches do not reach the app's workspace), the
  `tooling` feature and `rust-toolchain.toml`; it builds and runs the scaffolded app (checked
  against path dependencies; the git URLs need the repo pushed). Section 6.2's
  `.register(view)` / `.host_async(name, f)` became `.registry(fn)` / `.host_functions(f)`.
- **`examples/todo-ts`**: TS only (excluded from the Cargo workspace). Todos with add, toggle,
  delete, filter (`All`/`Active`/`Done`), clear done, persisted to `todos.json` in the data dir
  through `RuneFiles`, and "Show file" through `RuneShell.openPath`. Rows use enter/exit motion.
  `bun run start` / `bun run dev` in its folder.
- **Distribution.** `scripts/pack.mjs` packs `@just-be/effect-rune` and
  `@just-be/effect-rune-<os>-<cpu>` (the binary in `bin/`) into `dist/npm/`; it never
  publishes. `.github/workflows/release.yml` (manual `workflow_dispatch`) builds the runner on
  `macos-15` (arm64) and `macos-15-intel` (x64), packs, uploads the tarballs as artifacts, and
  publishes only with `publish: true` and the `npm` environment's approval, by npm trusted
  publishing (OIDC, no token; set up once by `scripts/npm-bootstrap.sh`, which publishes a
  `0.0.0` placeholder per name because npm trusts only existing packages). 0.1.0 was published
  this way (release run 46934787212, with provenance). Its `init` template failed its own
  `npm run check`, so 0.1.1 fixes it (`src/globals.ts`, `RuneApp.run(App, {})`) and CI gains
  `scripts/init-check.mjs`. 0.2.0 moves to Effect 4.2, which ships Effect UI in core as `effect/ui`:
  the `@effect/ui` preview dependency is gone and the peer dependency is `effect ^4.2.0` (a
  breaking change for apps). Effect UI grew on the way into core: the production counter bundle
  is 227 KB minified / 80 KB gzipped (was 198 / 69), feed 244 / 86 KB (was 214 / 75), nearly all
  of it new `effect/ui` internals (state codecs, serialization, layer and bound runs), and feed's
  startup to first commit is ~23 ms (was ~20 ms). Workspace and npm versions are `0.2.0`; release
  builds use thin LTO and strip. **Size**: the arm64 runner is 34 MB (16 MB as a tarball), larger than the
  20–30 MB guess, mostly Rune (wgpu, text shaping, Kit) plus QuickJS; no themes to split out.
- **Tests added in M4**: runner `config` and `services` unit tests (argv parsing, files,
  `~`, shell output/timeout, HTTP round trip against a local server, prefs round trip);
  `crates/effect-rune-runner/tests/todo.rs` (headless: add/toggle/remove/persist through the
  real CLI bundle; a view edit hot-swaps and keeps the Model, a Model-schema edit restarts);
  `effect_rune_js::sourcemap` unit tests; `packages/effect-rune/test/services.test.ts` (8,
  against a fake host). Rows in todo-ts use `enter: "slide-down fade"`, `exit: "fade"`.
- **For M5 (Windows, Linux)**: the CLI already picks `@just-be/effect-rune-<platform>-<arch>`
  and `.exe`; add the targets to `PLATFORMS` in `scripts/pack.mjs` and the release matrix
  (Linux needs Rune's system packages on the runner image). `std::process` shell calls, `~`
  expansion and `Tx::open_path` are the platform-specific services to check. On macOS,
  `--snap` needs `--realtime` for the todo app: on virtual time the first frames run before the
  JS thread's first commit lands.

### M5 as built (changes to the plan above)

The runner ships for five platforms and CI checks three systems. Verified locally on macOS
(arm64) and on Linux arm64 (Ubuntu 24.04 and 22.04 in Docker); Windows is type-checked locally
through the `x86_64-pc-windows-gnu` target and built, tested and smoke-tested only in CI.

- **Platform names.** `packages/effect-rune/cli/platform.js` lists them once, for the CLI and
  `scripts/pack.mjs`: `darwin-arm64`, `darwin-x64`, `linux-x64-gnu`, `linux-arm64-gnu`,
  `win32-x64-msvc` (each with its os, cpu, Rust target and `.exe`). Linux and Windows names carry
  the libc/ABI the way esbuild and Biome do, so a musl package can come later without a rename.
  The CLI asks for `@just-be/effect-rune-<hostPlatform()>` (glibc is detected from
  `process.report`'s `glibcVersionRuntime`; on musl the error lists the prebuilt platforms and
  says to build one). Platform packages set `os`, `cpu` and, on Linux, `libc: ["glibc"]`, so npm
  installs only the matching one.
- **Packing.** `pack.mjs --runner <binary> --platform <name>` packs any platform's binary
  (`bin/effect-rune-runner.exe` on Windows). It runs `--version` on a binary only when it can run
  here (this machine's platform, or either macOS architecture on macOS through Rosetta); the
  release jobs check each binary on its own runner first.
- **Install smoke test** (`scripts/smoke.mjs`), the "todo-ts runs from `npx effect-rune run`"
  check: in an empty temp folder, `npm install` the library tarball, this machine's platform
  tarball and `effect`; copy todo-ts's `app.ts`/`main.ts` and its `effectRune`
  options; run `npx effect-rune run main.ts -- --script <json> --realtime --tree <out>`
  headless. The script clicks the draft field, types and submits three todos, and ticks the
  second. The test reads Rune's `--tree` JSON (the three labels, `2 items left`,
  `Clear done (1)`) and the `todos.json` the app saved through `RuneFiles`, with data folders
  under `RUNE_DIRS_ROOT` in the temp folder. **Deviation**: it checks the tree and the file, not
  pixels; Metal, lavapipe and WARP rasterize text differently, so `--snap` pictures are uploaded
  as CI artifacts for a person to look at, not diffed.
- **CI** (`ci.yml`): one job per system: `macos-15`, `ubuntu-24.04`, `windows-2025` (fmt, clippy
  `-D warnings`, `cargo test`, generated-types check, `bun test`, typecheck, then the smoke test
  against the debug runner, which has Rune's tooling and optimised dependencies). The workflows
  install Rust with `rustup` from `rust-toolchain.toml` and Bun with `oven-sh/setup-bun` from
  `packageManager`, instead of `jdx/mise-action`: one way on all three systems, without relying
  on mise's Windows support. `mise.toml` stays the local setup. `.gitattributes` forces LF
  checkouts so generated files compare equal on Windows.
- **Release** (`release.yml`): a job per platform on `macos-15`, `macos-15-intel`,
  `ubuntu-22.04`, `ubuntu-22.04-arm` (GitHub's arm64 runners, available to private repos) and
  `windows-2025`. Each builds `--release --features tooling` natively (no cross-compiling),
  prints `--version`, packs its own tarballs and runs the smoke test; then one job packs all six
  tarballs, and `publish` (still manual and gated) publishes the platform packages before the
  library. Ubuntu 22.04 puts the Linux runners' glibc floor at 2.35 (Ubuntu 22.04+, Debian 12+,
  Fedora 36+); a 24.04 build needs 2.39.
- **Linux runtime.** The runner links only glibc (`libc`, `libm`, `libgcc_s`). winit and wgpu
  load X11 (`libX11`, `libXcursor`, `libXi`) or Wayland, `libxkbcommon`, `libvulkan` and
  fontconfig at run time, so the platform package has no install-time dependencies, and a
  machine without them fails at window creation with the loader's message. Vulkan is wgpu's
  Linux backend; Mesa's lavapipe (`mesa-vulkan-drivers`) renders headless runs and windows with
  no GPU. A windowed run under Xvfb + lavapipe was checked in Docker (the todo window at its
  `package.json` size). Linux arm64 headless frames run around 7–15 ms on lavapipe in Docker,
  against 0.2 ms on Metal.
- **Services per platform.** Nothing in the services needed `cfg`; each leans on `std` or Rune:

  | Service | macOS | Linux | Windows |
  | --- | --- | --- | --- |
  | `RuneShell.run` | `std::process::Command`, no shell: the app passes `sh -c` or `cmd /C` itself | same | same; `.exe` found on `PATH` |
  | `~` (files, shell cwd and command) | `rune::dirs::home()` (`HOME`) | same | `USERPROFILE`; `~\` too |
  | `RunePrefs`, data dir (`todos.json`) | `~/Library/Application Support/<appId>` | `$XDG_CONFIG_HOME` / `$XDG_DATA_HOME` (`~/.config`, `~/.local/share`) | `%APPDATA%\<appId>` |
  | `openPath` / `openUrl` | Rune: Finder / default browser | session file manager or the OpenURI portal | Explorer / `ShellExecute` |
  | file dialogs | rfd (AppKit) | XDG desktop portal FileChooser over D-Bus (needs a portal, e.g. `xdg-desktop-portal-gtk`) | rfd (common dialogs) |

  `expand` became `rune::dirs::home()`-based (it was `HOME` only, which is unset on most Windows
  machines). The shell test runs `/bin/sh` + `sleep` on Unix and `cmd /C` + `ping` on Windows
  (`timeout.exe` refuses redirected stdin). Dialogs and open-path/URL need a desktop session, so
  they are not exercised in CI on any platform.
- **QuickJS bindings.** `rquickjs` no longer enables `bindgen`: `rquickjs-sys` 0.15 ships
  pregenerated bindings for every desktop target here, so no platform needs libclang (section
  2.1). iOS (M6) has none and adds `bindgen` for `cfg(target_os = "ios")`.
- **Local tooling.** `scripts/linux.Dockerfile` + `scripts/linux.sh` (Linux in Docker, with
  volumes for `target/`, `node_modules` and Cargo's caches); Windows is checked from a Mac with
  `cargo clippy --target x86_64-pc-windows-gnu` and zig as the C compiler (CONTRIBUTING.md).
- **For M6 (iOS, Android)**: platform names extend `platform.js`, but mobile apps do not run
  through `npx`; the packaging work (M7) is the closer model. `rquickjs` needs `bindgen` (and
  libclang in CI) on iOS. Rune's dirs and open-URL code already cover mobile. The smoke test's
  tree check is the pattern to reuse for simulator/emulator runs.

### M6 as built (changes to the plan above)

The counter runs on the iOS simulator (iPhone 18 Pro, iOS 27.2, Xcode 27.2, Apple silicon Mac),
and taps go through UIKit into Rune and the `effect-js` thread. Not run on a physical device
(that needs a signing team). Android is not part of this milestone.

- **No Rune iOS shell to reuse.** Rune at our rev has no UIKit window host; it has
  `rune::embed::LayerHost`, which draws a `Runtime` onto a `CAMetalLayer` the app owns and
  steps one frame when asked (`frame() -> EmbedFrame { drew, animating, wake_after_secs, cpu_us }`),
  plus `prewarm()` for the Metal device. So the "iOS shell" is ours, in two parts:
  - `crates/effect-rune-ios` (Rust): `IosApp<S>` (the `AppSpec`, initial state, bundle,
    `Options`, and a lens to the `EffectView`) and `Embedded<S>`, which owns the `LayerHost`,
    the `EffectRuntime` and a channel. The JS thread's messages are posted to the channel and
    wake the view; each frame pumps them into `runtime_mut().update(..)` on the main thread,
    which is what `AppHandle::update` does on desktop. A C ABI (`ffi.rs`, declared in
    `include/effect_rune.h`) erases the state type behind an opaque `EffectRuneApp *`: prewarm,
    frame, touch, resize, safe area, dark mode, detach surface (backgrounding), elements JSON,
    startup times, free. The one per-app symbol, `effect_rune_app_new`, comes from the
    `effect_rune_ios::export!(app)` macro in the app's `staticlib` crate. The crate builds on
    macOS too, so `cargo test` runs it on a window-less `CAMetalLayer` (touch → press →
    commit → element tree).
  - `crates/effect-rune-ios/swift/EffectRuneView.swift` (UIKit, Swift 6): a `UIView` backed
    by `CAMetalLayer`; attaches on the first layout, then a `CADisplayLink` (up to 120 Hz)
    calls `frame` and pauses when nothing animates, with a `Timer` for `wake_after_secs`.
    `wake` from the JS thread hops to the main queue and unpauses the link. Touches map to
    `TouchPhase` with `UITouch.timestamp`; safe area, trait changes (dark mode) and
    background/foreground are forwarded. Swift apps add the file to their target (no Swift
    package yet).
- **Accessibility and UI tests.** Rune draws into one layer, so UIKit sees no controls. The
  view builds `UIAccessibilityElement`s from `effect_rune_app_elements`: every keyed element
  on screen as `{key, role, label, text, rect}` (a keyed element without text gets its
  descendants' text), cached per drawn frame. The key becomes the `accessibilityIdentifier`,
  so XCUITest finds `count`, `increment`, `reset` from `app.ts`'s keys. This also gives
  VoiceOver a basic reading. Rune's own accessibility tree, when it exists, should replace it.
- **Safe area.** `EffectView::view` pads the root by `cx.safe_area()` and paints the page
  color under the insets (notch, home indicator). Desktop has none, so it is a no-op there.
- **`examples/counter-ios`.** A `staticlib` (+ `rlib`, so workspace clippy and tests build it)
  that reuses `examples/counter`'s `State`, view and bundle: `IosApp { spec, state, script:
  counter::script(), .. }` and `export!(app)`. The bundle is compiled into the library by
  `counter`'s `build.rs` (`include_bytes!` of its output, `Script::bytes`), so the Xcode app ships no JS file and the JS
  cannot drift from the binary. `ios/` is an Xcode project generated by XcodeGen from
  `project.yml` and committed: a SwiftUI `@main` app hosting `EffectRuneView`, a "Build Rust"
  pre-build phase (`build-rust.sh`), and a `CounterUITests` target. iOS 17.0 minimum,
  arm64 only (Apple silicon simulators and devices).
- **Building from Xcode.** `build-rust.sh` maps `PLATFORM_NAME` to `aarch64-apple-ios-sim` or
  `aarch64-apple-ios`, and the configuration to the cargo profile, and runs cargo in a clean
  environment. Xcode exports `SDKROOT` (the iOS SDK), `CC` and many other settings that break host
  build scripts (`build.rs` of proc-macro dependencies links for iOS). A global
  `RUSTUP_TOOLCHAIN` overrides `rust-toolchain.toml`. It sets `IPHONEOS_DEPLOYMENT_TARGET` and
  `BINDGEN_EXTRA_CLANG_ARGS_<target>=--sysroot=<iOS SDK>`; without the sysroot rquickjs's
  bindgen parses the macOS headers and fails. libclang is Xcode's.
- **Measured** (Release, simulator, 8 cold launches):
  - Thread start → first commit (the 50 ms budget in section 2): **19.8–23.8 ms**, as on
    macOS (18.7 ms). No bytecode precompilation needed.
  - Attach → first frame drawn with content: **44–52 ms** (one outlier at 66 ms; the very
    first launch after install was 111 ms). Breakdown: `attach` (Rune's Metal setup on the main
    thread) ~16 ms; the JS commit arrives at ~20 ms in parallel; the first display-link tick
    fires at ~35 ms, after UIKit's launch layout; that frame costs 3–5 ms of CPU. Process
    launch → first frame is ~450 ms on the simulator, mostly simulator/UIKit launch.
  - Bundle: 196 KB minified (200,230 bytes; 68 KB gzipped). Under the 206 KB of M3.
  - App: `Counter.app` 28 MB (Release, simulator); the executable is 29.7 MB, 25.1 MB with
    debug symbols stripped (11.7 MB gzipped). Nearly all of it is Rune (wgpu, fonts, text
    shaping) and QuickJS; desktop's stripped `effect-rune-runner` is 34 MB. Not reduced in
    this milestone: candidates are `opt-level = "z"`/fat LTO for the iOS profile and Rune
    features the app does not use.
- **`hold_frame`** is a no-op here, as planned: a tap's reply is applied at the next
  display-link frame (one 8–16 ms frame later than on desktop).
- **CI.** A `ios-sim` job on `macos-15`: `cargo clippy -D warnings` for
  `aarch64-apple-ios-sim`, the Xcode build, and the XCUITest on the newest available iPhone
  simulator (iPhone 17 Pro, iOS 26.2 with Xcode 16.4 on the image). The first hosted run
  (46757195153) built everything, but the UI test failed: "Timed out while launching
  application via Xcode". `xcodebuild test` booted the simulator cold, and its first-boot work
  outlasted XCTest's 60 s launch timeout; the app was never started, so rendering was not the
  problem. The job now boots the simulator and waits for `bootstatus`, then launches the app
  once with `simctl` and waits for its startup line (printed only after a frame with the
  script's first commit is drawn), saving a screenshot, before running the UI test. Run
  46761985169 passed both on the hosted runner (Metal renders in its simulator; startup there
  is slow, 3 s to first frame, and not budgeted), so both steps are required. The `.xcresult`,
  launch log and screenshot are uploaded as the `counter-ios` artifact
  (`docs/screenshots/m6-counter-ios-ci.png` is one).
- **Not done**: device builds (need a `DEVELOPMENT_TEAM`), a Swift package for
  `EffectRuneView`, app size work, iOS services (`RunePrefs`/`RuneFiles` paths use
  `rune::dirs`, which maps into the app sandbox, but they are not exercised on iOS), keyboard
  and text input (the counter has none; Rune's text fields on iOS need the soft keyboard
  bridged by the view, which `EffectRuneView` does not do yet).

### M7 as built (changes to the plan above)

`effect-rune package main.ts` turns `examples/todo-ts` into an ad hoc signed `.app` (zipped) on
macOS, a per-user MSI on Windows and an AppImage on Linux. CI builds each one, installs it as a
user would and drives it headless, then a second job does the same on a fresh VM from the
downloaded package alone (no Rust, Bun or repo dependencies). Notarization and Windows code
signing are implemented but have not run: they need the user's credentials (CONTRIBUTING.md,
"Packaging apps").

**Verified on all three platforms** (CI run 46933426482): each package builds, installs,
runs and (MSI) uninstalls in the `check` jobs, and installs and runs on a fresh VM in the
`installed-*` jobs.

- **One `app` folder in every format.** The package holds the runner binary (renamed to the
  app's slug, e.g. `todos`) and an `app` folder: `app.json` (the runner's arguments, as
  `effect-rune run` would pass them: `--title=Todos --size=520x640 ... app.js`), the production
  bundle and its source map, and `icon.png`. The runner looks for `app.json` relative to its own
  path before parsing the command line (`config::packaged_dir`): `../Resources/app` in a
  `.app`, `app` next to the exe (MSI), `../share/<exe name>/app` (AppImage, whose binary is
  `usr/bin/<slug>`). Arguments from the command line are appended, so the smoke test can add
  `--script`/`--tree`. macOS's `-psn_*` launch argument is dropped. This keeps one binary for
  `run` and packaged apps; nothing is embedded in the executable, so code signatures cover the
  bundle as plain resource files.
- **Metadata** from `package.json`: `effectRune.title` (or `name`) for the display name,
  `appId` (reverse-DNS, checked; default `dev.effect-rune.<slug>`), `icon`, `publisher`
  (default: `author`), `category` (macOS `LSApplicationCategoryType`), `linuxCategories`,
  `copyright`; `version` cut to `major.minor.patch` (MSI's limit). The `.app`'s
  `CFBundleIdentifier`, the MSI's shortcut AppUserModelID and the desktop entry's name and
  `StartupWMClass` are all the app id, which is also what `rune-notify` registers.
- **Icons without image tools** (`cli/icon.js`, on `node:zlib`): a PNG decoder (8-bit
  RGB, RGBA or grey, not interlaced) and encoder, an area-averaging premultiplied resize,
  `.icns` (PNG entries 16 to 1024 px, read by `iconutil`), `.ico` (PNG entries 16 to 256 px)
  and a 256 px PNG for Linux. An app without an icon gets a drawn default. The runner also takes
  `--icon <png>` (`rune::set_app_icon`) for the window and taskbar on Windows and Linux; the
  `.app` uses its `AppIcon.icns` instead.
- **macOS**: `Contents/{MacOS/<slug>, Resources/{AppIcon.icns, app/}, Info.plist}`,
  `NSHighResolutionCapable`, `LSMinimumSystemVersion` 11.0. Signed ad hoc by default, or with
  `--sign`/`APPLE_SIGN_IDENTITY` (hardened runtime and secure timestamp; QuickJS has no JIT,
  so no entitlements). `--notarize` zips with `ditto`, runs `notarytool submit --wait` with a
  keychain profile, an App Store Connect API key or an Apple ID, then staples and validates.
  The smoke test checks `codesign --verify --strict` and the bundle id after `ditto -x`.
- **Windows**: WiX v4-schema source built with WiX 6.0.2 (`dotnet tool install --global wix`).
  WiX 7 is refused rather than passing `-acceptEula` for the user: 7 and later need the OSMF
  EULA accepted, 4 to 6 do not. Per-user (`Scope="perUser"`, no UAC prompt), into
  `%LOCALAPPDATA%\Programs\<Name>`, with a Start menu shortcut carrying the AppUserModelID,
  an Apps & features entry with the icon, and an UpgradeCode derived from the app id so a new
  version replaces the old. `signtool` signs the exe and the MSI when
  `WINDOWS_CERTIFICATE_PATH` is set. The smoke test installs with `msiexec /qn`, checks the
  shortcut, runs the installed exe, uninstalls, and checks the folder and shortcut are gone.
  The runner links the C runtime statically (`+crt-static` in `.cargo/config.toml`), so it
  starts on a Windows without the Visual C++ Redistributable (hosted runners have it, a clean
  machine may not); the smoke test reads the installed exe's PE imports and fails if any is
  `vcruntime*`, `msvcp*`, `ucrtbase` or `api-ms-win-crt-*`.
- **Linux**: an AppDir (`AppRun` symlink, `usr/bin/<slug>`, `usr/share/<slug>/app`, the desktop
  entry and 256 px icon at the root and under `usr/share`), packed by `appimagetool`
  (continuous build; it needs the `file` command, which the Docker image lacked). Without FUSE
  (CI, containers) `APPIMAGE_EXTRACT_AND_RUN=1`. The AppImage carries only the runner; Vulkan,
  `libxkbcommon` and X11/Wayland come from the system, as for `effect-rune run` (glibc 2.35+
  when built on Ubuntu 22.04 as releases are; CI's packages come from 24.04).
- **Notifications** (`RuneNotify`, deferred from M4): `available`, `permission`,
  `requestPermission`, `post({ id, title, body, sound, info, actions })`, `remove(...ids)`
  and a `clicks` stream (`{ id, action, info }`), over `rune-notify` at our Rune rev. The
  runner calls `rune_notify::register` at startup with the app id, name and icon (on Windows
  this writes the AppUserModelID's registry entry, so the first post needs no setup) and
  starts collecting clicks at once, so a click that launched the app is not lost. todo-ts
  posts "All done" when the last open todo is ticked. On macOS, an ad hoc app run from a build
  or temp folder is refused without a prompt ("Notifications are not allowed for this
  application"); a probe app copied to `~/Applications` got the system prompt. So notifications
  are checked by unit tests and by the permission answer, not by seeing a banner in CI.
- **Measured** (todo-ts, release runner without tooling, arm64 Mac): `.app` 31 MB, zip
  14.4 MB (runner 32 MB, bundle 197 KB + 386 KB map). CI packages hold the debug runner with
  Rune's tooling, so they are larger: zip 18.6 MB (53.5 MB installed), AppImage 24.1 MB
  (x86_64), MSI 13.1 MB (41.1 MB installed, static CRT). The arm64 Linux AppImage (Docker on
  a Mac) was 17.5 MB.
- **CI**: the `check` matrix gained "package smoke test" (WiX on Windows, appimagetool on
  Linux), uploading each package as `todo-ts-<platform>`; `installed-<platform>` jobs then run
  `scripts/package-smoke.mjs --package <file>` on a fresh `macos-15`, `ubuntu-24.04` (only
  `libvulkan1 mesa-vulkan-drivers libxkbcommon0` added) and `windows-2025`. Getting there:
  Windows failed first on the `wix` lookup, then (46847955380) on WIX0230 (per-user components
  need explicit GUIDs); after a billing pause, run 46927392700 passed every `check` job but
  failed all three `installed-*` jobs on finding the package (`ls` of the two absent formats
  under `pipefail`; now a glob). Run 46933426482 (`0122e49`) is green on every job.
- **Not done**: a notarized build and a signed MSI (no credentials), universal or x64 macOS
  builds (the package is the build machine's arch), MSI for arm64, auto-update, file
  associations and URL schemes (`rune-notify`'s activation scheme is not wired), Flatpak or
  `.deb`, DMG.

### Rich text as built

`kit.markdown`, `kit.mermaid` and `kit.image` (`crates/effect-rune/src/rich.rs`, images in
`media.rs`), shown by `examples/markdown`.

- **Markdown** is rune-kit's `Markdown` with `MarkdownStyle::from_kit`, scaled by `size`
  (`small` 13 pt, `regular` Kit's body, `large` 17 pt) and recoloured by token props. Selection
  spans blocks; code is highlighted by rune-kit (13 languages) and wraps by default. **Links are
  events, never opened by Rust**: `on_link_tx` sends `link { href, text? }`, the words found by
  parsing the source with `pulldown-cmark` (the handler gets only the URL). With a `link`
  handler links are Tab stops (Enter opens). Each code block is wrapped (`code_frame`) with a
  Kit ghost `IconButton` (`kit.i.copy`, key `<node>/copy<i>`) that copies the code to the
  clipboard and sends `copy { text, language? }`. ```` ```mermaid ```` fences draw inline.
- **Mermaid**: `try_prepare_drawing` then `try_render_with_hover`, so a bad source never panics;
  it shows "Diagram error: …" and the source, and sends `error { kind, message, line? }` with
  `kind` one of `empty`, `unsupported`, `syntax`, `tooLarge`, `internal`.
- **Images** go through one process-wide `ImageCache` (`media::cache`). Sources: paths, `file:`,
  `data:` (base64 or percent-encoded; TS's `.bytes(data, mime)` builds one, without `btoa`),
  and `http(s):` (native: a background `ureq` thread behind the `http` feature, which the runner
  and examples turn on; 404/410 is `notFound`). A pending picture keeps its box so layout does
  not shift; a failed one shows rune-kit's broken glyph and the `alt`. `fit` is `contain`,
  `cover` or `fill` when both `width` and `height` are set; one alone keeps the aspect ratio.
- **Rebuilding when pictures land.** `EffectView` memoizes subtrees by commit version, so a
  decoded image would not appear until the next commit. Registrations can say `.media()`;
  `EffectView` folds `media::epoch()` (bumped on every arrival) into those nodes' and their
  ancestors' versions. `EffectRuntime::spawn_with_options` sets the cache's waker to an empty
  `handle.update`, since `wake` alone polls without building; the test `Harness` does the same
  in `pump`. `load`/`error` events are sent once per node and value (`media::first_report`).
  Decoded pictures stay held per (src, size) (up to 1,024) so a rebuild does not refetch.
- **Measured** (`crates/effect-rune/tests/rich_bench.rs`, release, M1 Pro, 720×900 window;
  medians of 3 runs): a 200 KB document (≈180 sections: lists, quotes, code, tables) mounts in
  ~48 ms; an empty rebuild costs 2.6 ms, a sibling's commit 7.4 ms, a one-word edit at the end
  (full re-parse and layout) 12.6 ms, a wheel frame 2.2 ms. 20 KB: 6.6 / 0.16 / 0.5 / 1.3 /
  0.24 ms. 500 Markdown rows in a `virtualList` (`rowHeight` 96 estimate) mount in 2.4 ms
  (28 rows mounted, measured heights 83/98/141 pt min/mean/max), a row edit 0.4 ms, a wheel
  frame 0.5 ms; 100 rows cost the same.
- **Limits**: rune-kit's `Markdown` lays out the whole document (no block virtualization), so
  documents past a few hundred KB should be split into `virtualList` rows; Mermaid covers
  flowchart, sequence and the other `rune_mermaid` types, not kanban and friends (they report
  `unsupported`); SVG and raster images decode through Rune (`resvg`, `image`); remote images
  on web use the browser's fetch.

### Malleable apps: LiveStore and LiveCode (experimental)

A minimal malleable app (`examples/malleable`): the window shows a counter and an editor on the
counter's own source. Apply type-checks the edit, rebuilds the bundle and swaps it in; the count
survives the swap, a restart, and a schema change it no longer fits. Both pieces are marked
experimental: their API may change without a protocol bump.

**LiveStore: state outside the script.** The QuickJS runtime is disposable, so state that must
outlive it lives in the host. `effect_rune_js::LiveStore` is a map of JSON snapshots by key
(shared, cheap to clone). `Options::store` hands it to a runtime, which exposes it to JS
as synchronous `__rune.store` get/set/keys (synchronous so `init` can read it before the first
render, with no host call round trip). The runner keeps one store for its whole life and gives
it to every script it starts (`Runner::store`), so a restart reads what the last script wrote.
Snapshots are held in memory only; they are not written to disk.

On the TS side `LiveStore.persist(component, { key? })` wraps a component: after each `update`
that changed the Model it encodes the Model with the component's schema and writes it to the
slot (the component's name by default, or a key per instance from its props), and its `init`
starts from the slot when there is one. `LiveStore.get/set/remove/keys` are there for state that
is not a Model.

**Schema changes fall back, never fail.** A snapshot that does not decode with the current
Model schema (a field renamed or retyped) does not stop the app: `init` runs as on a first
start, the snapshot moves to a `<key>~stale` slot, and `LiveStore.fallbacks()` lists it so the app
can say so (the example's editor shows a warning line per fallback, with the decode error).
Reading a slot tries the stale one too, so an undo that brings the old schema back also brings
the old state back.

**LiveCode: the edit loop.** `effect-rune run main.ts --live` passes the runner
`--live-code {root, bundle, check}`: the source root, the command that rebuilds the bundle (this
CLI's own bundle step) and the checker argv (`tsc --noEmit --pretty false -p <root>` from the
app's `typescript`, or `EFFECT_RUNE_CHECKER`; with neither, edits are not checked and the CLI says
so). The runner's `LiveCode` installs host functions behind `LiveCode` in TS:

| TS | What it does |
| --- | --- |
| `LiveCode.read(file)` | The source of a `.ts`/`.tsx` file under the root (relative, no `..`) |
| `LiveCode.apply(file, source)` | Write, check, bundle, reload; `Applied`, `Rejected` (diagnostics) or `BuildFailed` |
| `LiveCode.undo()` | Put back the file of the last applied edit, rebuild, reload |
| `LiveCode.reload()` | Rebuild from the files on disk and reload (the in-app Reload) |
| `LiveCode.status()` | Editable files, undo depth, the last outcome, the reload time |

A rejected or failed edit puts the file back before returning; the running script is not
touched. The checker is a trait (`live_code::Checker`); the default shells out and parses
`file(line,col): error TSxxxx: message` lines, keeping the raw output for anything else. The
undo stack and the last outcome live in the host, because a reload replaces the script that
asked for it, usually before the reply arrives: the new script reads them with `status()`.

**Hot swap or restart.** After a successful build the runner reloads the app part as `--watch`
does: `effect/ui`'s hot hook swaps the new code in and keeps the running Models (an edit to a
view, to `update`, or to `init`, which only runs when there is no Model). When the swap is
refused (the Model schema changed), the runner restarts the script, and persisted components come
back from `LiveStore`, or fall back as above.

**Measured** (`crates/effect-rune-runner/tests/malleable.rs` and the example, debug runner,
M1 Pro, tsc 7.0.2 warm): check 300 to 330 ms, bundle 180 to 190 ms, hot swap 5 ms, restart
about 120 ms; a rejected edit costs the check only (about 310 ms). The test drives the whole loop
headless on a sandbox copy of the example: a UI edit from the in-app editor (hot), an `init`
edit (hot, count kept), a schema change (restart, count restored), a breaking schema change
(fresh counter, fallback listed; undo restores the old count) and a type error (rejected,
nothing reloads, file unchanged).

**Gaps.** Snapshots are in memory, so quitting the app loses them (a disk-backed store is the
next step, keyed by app id). No migrations: a snapshot either decodes or falls back. The check
runs the whole project each time; tsgo's LSP mode would make it incremental. The editor is a
plain `kit.textArea` (no highlighting, no inline diagnostics). Only files at the app's root are
editable.

![The editor rejected a type error; the count kept](screenshots/malleable-type-error.png)

**Later pieces and where they plug in.** Out of scope for this first step:

- *Embedded checker (tsrs).* `live_code::Checker` is the seam: one method,
  `check(root) -> CheckReport { ok, diagnostics, output }`. An in-process checker implements it
  and is passed with `LiveCode::with_checker`; `apply`, `undo`, the TS API and the editor stay as
  they are. A long-lived checker (tsrs or tsgo's LSP) would also make checks incremental.
- *Capability sandbox for agent-written code.* Code reaches the host only through
  `HostFunctions`, which the runner assembles before the script starts (`Runner::options`). A
  sandboxed unit would run with a smaller set: a second `HostFunctions` without `LiveCode`, files
  or sockets, chosen per unit. `LiveCode::apply` is also where a policy check on the source would
  go, next to the type check, before anything is written to the running app.
- *Slots and mods.* A slot is a named place in the view that a mod fills. In effect-rune terms a
  mod is a unit (its own component, persisted under its own `LiveStore` key) and a slot is a
  view function that renders whichever units are registered for its name. `LiveCode`'s file list
  would grow to the mods' directories, and a mod's broken schema falls back on its own key
  without touching the rest of the app.

### 0.3.0 (release candidate)

0.3.0 gathers six feature branches; workspace and npm versions are `0.3.0`, protocol **v7**
(the adapter and host must match exactly: `EffectView::hello` fails the surface otherwise).

- **Commands** (4.8): `h.menu`, `h.menuItem`, `h.menuSeparator`, `h.shortcut` with typed chords.
- **Editor** (4.5): `kit.textArea` (grows, `submitKeys`, `selection`, `paste`, `drop`),
  `h.popover` (anchor, caret, keys), `RuneCommand.setSelection` / `insertText`.
- **Rich text** (rich text as built): `kit.markdown`, `kit.mermaid`, `kit.image` with typed
  `link`, `copy`, `imageError`, `load`, `error` events. Markdown's `color`, `mutedColor`,
  `linkColor`, `headingColor` are typed `ColorProp` (a `ColorToken` or `#hex`), as style
  colors are.
- **Text ranges** (4.9): `h.text.selectable()`, `highlights`, `selection`, `highlightPress`,
  markdown `find`, `h.popover.selection()` / `.highlight(id)`, `RuneCommand.scrollToHighlight`.
- **Text wrapping**: text wraps at its container's width by default (`wrap: "word"`;
  `"anywhere"`, `"none"`, or a boolean); typed `ColorToken`; the runner's environment beats
  `package.json`. Markdown and `kit.textArea` wrap inside their own widgets; `kit.listRow`
  keeps one cut line per label (`tests/together.rs` checks all three).
- **Kit breadth**: `kit.listRow`, `kit.checkbox`, `kit.segmented`, `kit.tabs`, `kit.select`,
  `kit.sheet`, `kit.splitView`, secure `kit.textField`, typed `IconName`; stateful
  registrations (`Registration::stateful`, Rust-side open and pane state).
- **One overlay layer**: overlay registrations (sheets, listboxes) and popovers share one
  `rune_kit::root` above the window, sheets first, then popovers in node order.
- **Host streams** (5.1): `HostFunctions::add_stream` / `add_stream_blocking` with a
  `StreamSink`, `RuneHostFn.stream` on the TS side, `RuneSocket.lines` / `json` in the runner.

### Risks

1. **Effect UI is new and marked unstable.** It ships in core since Effect 4.2 (`effect/ui`),
   but its modules, `Renderer.Host` included, are `@stability unstable` and gain members over
   time (4.2 added `createElement` props, `visible`, `fits`). Mitigation: peer on `^4.2.0`, pin
   the exact version in dev, keep a fixture suite (lifetimes, failures, controlled inputs) as our regression check, keep the
   adapter small.
2. **Rune is young and unpublished.** Git dependency on a fast-moving repo (`0.0.1`, large API), a
   moving toolchain pin, and APIs we lean on (`memo`, `AppHandle::update`, `hold_frame`, `Live`,
   `TextEdit` lenses, Kit builders) may change. Rune's scripting story is Luau, so upstream may not
   keep APIs stable for a JS bridge. Mitigation: pin a rev, keep all Rune calls in `effect-rune`'s
   builder module, talk to upstream early.
3. **The async boundary.** With JS off the UI thread, every reply is a message: controlled inputs
   need the revision scheme (4.3) to be right, and on iOS, where `hold_frame` does nothing,
   a reply may land one frame after the press. Rune's local press feedback hides most of it, but a
   UI that changes structure on press can show one frame of the old state there.
4. **The runner is a public surface we must keep stable and ship.** Its standard services, CLI
   flags, `package.json` options and protocol version become a contract with TS-only apps, and
   every release needs prebuilt binaries for five platform targets. Version skew between the npm
   adapter and a binary is caught by the `Hello` handshake and the exact-version check, but only at
   runtime. The macOS arm64 binary is 34 MB (16 MB packed; M4); Linux binaries need the system's Vulkan/GL and Wayland or X11 libraries. Mitigation:
   keep the service set small, version the protocol, measure size in M4 and drop themes into
   features if it is large.

Smaller: a TS-only app that outgrows the runner has to adopt Rust (a custom runner) for one custom
view or host function; `effect-rune init --rust` keeps that step small. A commit records full
nodes, so a node with a huge prop (a long text, a big array for a registration) re-sends it on any
change; split such data into children if it shows up. Owning the style-name table means following
Rune's builder changes ourselves.

### Decided

- **Ships two ways, native only**: library and prebuilt no-Rust runner (section 6), on Rune's
  native platforms. No web target: `effect/ui` already renders to the DOM.
- **JS runtime**: rquickjs (section 2).
- **npm**: the `@just-be` scope. `@just-be/effect-rune` (CLI command `effect-rune`),
  `@just-be/effect-rune-<os>-<arch>` for runner binaries.
- **Style props**: our own name table, matching rune-luau's names; no upstream request for now (4.4).
- **First Kit controls**: button, text field, toggle, slider, list (4.2).
- **First standard services**: HTTP, preferences, files, shell (clipboard, open URL,
  notifications) (6.2).
- **App packaging**: `effect-rune package`, one format per platform, built on that platform (6.3, M7).
- **`spikes/`**: stays in the repo as the record of the runtime checks.

No open questions remain for this draft.

## Appendix: spike results

See [`spikes/README.md`](../spikes/README.md) to reproduce. Release builds on an M-series Mac, with
Effect 4.1.7 + `@effect/ui@82a1750` (the preview package) bundles (180–206 KB minified IIFE) and a mock host. Times vary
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
