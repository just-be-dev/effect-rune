//! [`EffectView`]: the node records one surface shows, applied from commits and built into
//! `El`s with one `rune::memo` per node.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use rune::{
    Cx, El, GrowthSpec, KeyEvent, Keybind, MenuItem, ScrollSpec, Shortcut, TextEdit, Tx, col, memo,
    row, spacer, text,
};
use rune_kit::{Kit, PaneState};

use crate::commands::{
    Binding, MenuItemProps, MenuProps, MenuRole, ShortcutProps, ShortcutScope, keybind,
};
use crate::events::{Emit, EventSender};
use crate::kit::TextSelection;
use crate::live::Lives;
use crate::local::{Local, PaneSide};
use crate::motion::{apply_motion, spring};
use crate::popover::{PopoverKey, PopoverProps, caret_key};
use crate::protocol::{
    Commit, EventId, Hello, Kind, Motion, NodeId, NodeRecord, PROTOCOL_VERSION, ROOT, Request,
};
use crate::ranges::{
    TextProps, TextRangeSelection, highlight_key, selection_changed, text_highlight, text_selection,
};
use crate::registry::{NodeCx, Registry};
use crate::style::{apply_style, apply_text};
use crate::utf16::{to_byte, to_utf16};
use crate::{HOLD_FRAME, Outbound};

/// Where a surface is in its life.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// No commit yet: the view shows nothing.
    Waiting,
    Running,
    /// The script failed, or spoke another protocol version: the view shows this message.
    Failed(String),
}

/// A text input's local state: what the user sees, and how many edits they have made.
#[derive(Default)]
struct Input {
    edit: TextEdit,
    /// Bumped per edit sent to JS; a commit's `rev` below it is stale for the text.
    rev: u32,
    /// The selection last sent as `selection`.
    sent: Option<TextSelection>,
}

/// `edit`'s selection in UTF-16 code units.
fn selection_of(edit: &TextEdit) -> TextSelection {
    TextSelection {
        anchor: to_utf16(&edit.text, edit.anchor),
        focus: to_utf16(&edit.text, edit.focus),
    }
}

/// A window rect a popover can hang from instead of its anchor element.
#[derive(Clone, Copy)]
enum At<'a> {
    /// The caret of the focused text input at or inside the element keyed so (`Cx::caret`).
    Caret(&'a str),
    /// Something with this Rune key, a highlight's included (`Cx::window_layout`).
    Layout(&'a str),
    /// The window's text selection (`Cx::selection_rects`).
    Selection,
}

/// Where those rects are: read from `Cx` in a view, nothing in a bare build.
type AtOf<'a> = &'a dyn Fn(At<'_>) -> Option<[f32; 4]>;

struct Node {
    rec: NodeRecord,
    /// Bumped when this node or anything below it changes; the node's memo version.
    version: u64,
    key: Arc<str>,
    on: Arc<[String]>,
}

/// A menu in the menu bar, as the tree declares it (section 4.8).
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct MenuSpec {
    pub title: String,
    /// The application menu rather than a menu of its own.
    pub app: bool,
    pub entries: Vec<MenuEntry>,
}

/// One entry of a [`MenuSpec`].
#[derive(Clone, Debug, PartialEq, Hash)]
pub enum MenuEntry {
    Item {
        /// The item's id: the node's Rune key (its JS key, or `fx{surface}:{id}`).
        id: String,
        node: NodeId,
        label: String,
        keys: Option<Keybind>,
        enabled: bool,
        checked: bool,
        role: Option<MenuRole>,
    },
    Separator,
    Submenu {
        title: String,
        enabled: bool,
        entries: Vec<MenuEntry>,
    },
}

type MenuBarSink<S> = Rc<dyn Fn(Vec<MenuItem<S>>)>;

/// One surface's Effect UI, held in the app's state. See docs/DESIGN.md section 4.1.
pub struct EffectView<S> {
    nodes: HashMap<NodeId, Node>,
    parents: HashMap<NodeId, NodeId>,
    inputs: HashMap<NodeId, Input>,
    /// Nodes whose registration shows images ([`Registration::media`](crate::Registration::media)):
    /// they and their ancestors build again when one lands.
    media: HashSet<NodeId>,
    /// Rust-side state of stateful registrations (an open select, a split view's panes).
    locals: HashMap<NodeId, Local>,
    /// What a pane handler that outlived its node writes to.
    detached: PaneState,
    events: Option<EventSender>,
    lives: Lives,
    /// Text edits sent and not answered yet: their replies land at once, as typing does.
    typing: HashSet<EventId>,
    registry: Rc<Registry<S>>,
    lens: fn(&mut S) -> &mut EffectView<S>,
    /// The read-only lens `virtualList` builds its rows through (`with_reader`).
    reader: Option<fn(&S) -> &EffectView<S>>,
    /// The kit for an appearance (`true` when the window is dark).
    theme: Rc<dyn Fn(bool) -> Kit>,
    /// Bumped by [`set_theme`](Self::set_theme): part of every node's memo version, so a new
    /// theme rebuilds nodes that did not change.
    theme_rev: u64,
    surface: u32,
    /// Shown under an unknown registration's name in its error card.
    unknown_hint: Option<&'static str>,
    status: Status,
    /// Bumped on every apply; node versions are stamps of it.
    stamp: u64,
    last_seq: u64,
    /// Nodes of command kinds (shortcuts and menus), which draw nothing.
    commands: HashSet<NodeId>,
    /// Mounted shortcuts and menu items with keys: scoped ones first, then tree order.
    bindings: Vec<Binding>,
    /// Menu items that can be picked now (enabled, under enabled menus).
    pickable: HashSet<NodeId>,
    menus: Vec<MenuSpec>,
    menu_bar: Option<MenuBarSink<S>>,
    /// Mounted popovers, drawn in the overlay layer rather than in place.
    popovers: BTreeSet<NodeId>,
}

impl<S: 'static> EffectView<S> {
    /// An empty view building registered kinds from `registry`, themed with `Kit::neutral`.
    /// `lens` finds this view in the app's state, for handlers that keep node-local state there
    /// (a text field's `TextEdit`).
    pub fn new(registry: Registry<S>, lens: fn(&mut S) -> &mut EffectView<S>) -> Self {
        EffectView {
            nodes: HashMap::new(),
            parents: HashMap::new(),
            inputs: HashMap::new(),
            media: HashSet::new(),
            locals: HashMap::new(),
            detached: PaneState::new(PaneState::MIN),
            events: None,
            lives: Lives::new(),
            typing: HashSet::new(),
            registry: Rc::new(registry),
            lens,
            reader: None,
            theme: Rc::new(Kit::neutral),
            theme_rev: 0,
            surface: 0,
            unknown_hint: None,
            status: Status::Waiting,
            stamp: 0,
            last_seq: 0,
            commands: HashSet::new(),
            bindings: Vec::new(),
            pickable: HashSet::new(),
            menus: Vec::new(),
            menu_bar: None,
            popovers: BTreeSet::new(),
        }
    }

    /// Lets `virtualList` build only the rows in view (`El::virtual_rows`), reading this view
    /// from the app's state through `reader` (`|s: &State| &s.fx`, the read twin of the lens).
    /// Without it a `virtualList` still lays out only the rows in view, but builds every row's
    /// (memoized) `El` on each rebuild (`El::virtualize`), as the benchmark in
    /// `tests/virtual_bench.rs` measures.
    pub fn with_reader(mut self, reader: fn(&S) -> &EffectView<S>) -> Self {
        self.reader = Some(reader);
        self
    }

    /// Themes controls and colour tokens with `theme(dark)` instead of `Kit::neutral`.
    pub fn with_theme(mut self, theme: impl Fn(bool) -> Kit + 'static) -> Self {
        self.set_theme(theme);
        self
    }

    /// Replaces the theme while the view runs, e.g. one the person picked or one loaded from
    /// data. The next build restyles every node, memoized ones included.
    pub fn set_theme(&mut self, theme: impl Fn(bool) -> Kit + 'static) {
        self.theme = Rc::new(theme);
        self.theme_rev += 1;
    }

    /// Names this surface in element keys (`fx{surface}:{id}`), for an app with several.
    pub fn with_surface(mut self, surface: u32) -> Self {
        self.surface = surface;
        self
    }

    /// Adds `hint` to the error card of a registration this view does not know (the runner
    /// says the view needs a custom runner).
    pub fn with_unknown_hint(mut self, hint: &'static str) -> Self {
        self.unknown_hint = Some(hint);
        self
    }

    /// Forgets the tree and the script's connection, as before the first commit, keeping the
    /// registry and settings. For a host that restarts the script (`effect-rune run --watch`
    /// when a change cannot hot swap); connect the new runtime after it.
    pub fn reset(&mut self) {
        self.nodes.clear();
        self.parents.clear();
        self.inputs.clear();
        self.media.clear();
        self.locals.clear();
        self.typing.clear();
        self.events = None;
        self.lives = Lives::new();
        self.status = Status::Waiting;
        self.stamp += 1;
        self.last_seq = 0;
        self.commands.clear();
        self.popovers.clear();
        self.refresh_commands();
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The sequence number of the last applied commit.
    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    /// The record `id` holds, if it is in the tree.
    pub fn record(&self, id: NodeId) -> Option<&NodeRecord> {
        self.nodes.get(&id).map(|n| &n.rec)
    }

    /// The memo version of `id` (bumped when it or a descendant changes).
    pub fn version(&self, id: NodeId) -> Option<u64> {
        self.nodes.get(&id).map(|n| n.version)
    }

    /// How many nodes the tree holds.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The text a text input node shows, and its input revision.
    /// The node JS keyed `key` (`.key("name")`), if one is mounted.
    pub fn node_by_key(&self, key: &str) -> Option<NodeId> {
        self.nodes
            .iter()
            .find(|(_, n)| n.rec.key.as_deref() == Some(key))
            .map(|(id, _)| *id)
    }

    pub fn input(&self, id: NodeId) -> Option<(&TextEdit, u32)> {
        self.inputs.get(&id).map(|i| (&i.edit, i.rev))
    }

    /// The `TextEdit` of input node `id`, which Rune edits through `TextInput::on_edit`. A
    /// handler that outlives its node gets a detached one, dropped at the next commit.
    pub fn edit_mut(&mut self, id: NodeId) -> &mut TextEdit {
        &mut self.inputs.entry(id).or_default().edit
    }

    /// The user changed input node `id`'s text: bump its revision and send `change` with the
    /// text, holding the frame for the reply. Does nothing when JS does not listen, which leaves
    /// the revision alone so JS's values keep applying.
    pub fn text_changed(&mut self, id: NodeId, tx: &mut Tx) {
        let listens = self
            .nodes
            .get(&id)
            .is_some_and(|n| n.on.iter().any(|e| e == "change"));
        let (true, Some(events), Some(input)) = (listens, &self.events, self.inputs.get_mut(&id))
        else {
            return;
        };
        input.rev += 1;
        let event = events.send_rev(
            id,
            "change",
            serde_json::Value::String(input.edit.text.clone()),
            input.rev,
        );
        // Bounded in case the script died and stopped answering.
        if self.typing.len() > 1024 {
            self.typing.clear();
        }
        self.typing.insert(event);
        tx.hold_frame(HOLD_FRAME);
    }

    /// The caret or selection of input node `id` moved: send `selection` (UTF-16 offsets) if JS
    /// listens and it differs from the last one sent. It does not hold the frame: nothing
    /// waits on the reply as a `change` does.
    pub fn selection_changed(&mut self, id: NodeId, _tx: &mut Tx) {
        let listens = self
            .nodes
            .get(&id)
            .is_some_and(|n| n.on.iter().any(|e| e == "selection"));
        let (true, Some(events), Some(input)) = (listens, &self.events, self.inputs.get_mut(&id))
        else {
            return;
        };
        let sel = selection_of(&input.edit);
        if input.sent == Some(sel) {
            return;
        }
        input.sent = Some(sel);
        let payload = serde_json::to_value(sel).unwrap_or_default();
        let event = events.send(id, "selection", payload);
        if self.typing.len() > 1024 {
            self.typing.clear();
        }
        // A reply lands at once, as a reply to typing does.
        self.typing.insert(event);
    }

    /// Whether stateful node `id`'s popup is open (a select's listbox).
    pub fn is_open(&self, id: NodeId) -> bool {
        self.locals.get(&id).is_some_and(|l| l.open)
    }

    /// Opens or closes stateful node `id`'s popup.
    pub fn set_open(&mut self, id: NodeId, open: bool) {
        if let Some(l) = self.locals.get_mut(&id) {
            l.open = open;
        }
    }

    /// Pane `side` of split view node `id`, which Rune's grip and toggle write to. A handler
    /// that outlives its node gets a detached state.
    pub fn pane_mut(&mut self, id: NodeId, side: PaneSide) -> &mut PaneState {
        match self.locals.get_mut(&id).and_then(|l| l.pane_mut(side)) {
            Some(p) => &mut p.state,
            None => &mut self.detached,
        }
    }

    /// Installs where events go. The runtime's first `update` calls this.
    pub fn connect(&mut self, events: EventSender) {
        self.events = Some(events);
        // Handlers built before capture no sender: build everything again.
        self.stamp += 1;
        let stamp = self.stamp;
        for n in self.nodes.values_mut() {
            n.version = stamp;
        }
    }

    /// Installs the runtime's `Live` table, where the bindings in records are looked up. The
    /// runtime's first `update` calls this with [`connect`](Self::connect).
    pub fn connect_lives(&mut self, lives: Lives) {
        self.lives = lives;
        self.stamp += 1;
        let stamp = self.stamp;
        for n in self.nodes.values_mut() {
            n.version = stamp;
        }
    }

    /// The `Live` values this view binds.
    pub fn lives(&self) -> &Lives {
        &self.lives
    }

    /// Handles one message from the JS side.
    pub fn receive(&mut self, msg: Outbound, tx: &mut Tx) {
        match msg {
            Outbound::Hello(h) => self.hello(&h),
            Outbound::Commit(c) => self.apply(c, tx),
            Outbound::Failed(e) => {
                eprintln!("effect-rune: script failed: {e}");
                self.status = Status::Failed(e);
            }
        }
    }

    /// Checks the adapter's protocol version; a mismatch fails the surface.
    pub fn hello(&mut self, h: &Hello) {
        if h.protocol != PROTOCOL_VERSION {
            self.status = Status::Failed(format!(
                "@just-be/effect-rune {} speaks protocol {}, this host speaks {}",
                h.adapter, h.protocol, PROTOCOL_VERSION
            ));
        }
    }

    /// Applies a commit: replaces records, removes dropped ones, bumps the versions of changed
    /// nodes and their ancestors, reconciles text inputs with their controlled values, carries
    /// out focus and scroll requests and sets the commit's motion on `tx`.
    pub fn apply(&mut self, c: Commit, tx: &mut Tx) {
        if matches!(self.status, Status::Failed(_)) {
            return;
        }
        self.status = Status::Running;
        self.last_seq = c.seq;
        self.stamp += 1;
        let stamp = self.stamp;

        let mut commands_changed = false;
        for id in &c.drop {
            commands_changed |= self.commands.remove(id);
            self.popovers.remove(id);
            self.nodes.remove(id);
            self.parents.remove(id);
            self.inputs.remove(id);
            self.media.remove(id);
            self.locals.remove(id);
        }
        let mut changed = Vec::with_capacity(c.upsert.len());
        for rec in c.upsert {
            for &child in &rec.children {
                self.parents.insert(child, rec.id);
            }
            let key: Arc<str> = match &rec.key {
                Some(k) => k.as_str().into(),
                None => format!("fx{}:{}", self.surface, rec.id).into(),
            };
            let on: Arc<[String]> = rec.on.clone().into();
            changed.push(rec.id);
            if rec.kind == Kind::Popover {
                self.popovers.insert(rec.id);
            } else {
                self.popovers.remove(&rec.id);
            }
            if rec.kind.is_command() {
                self.commands.insert(rec.id);
                commands_changed = true;
            } else {
                commands_changed |= self.commands.remove(&rec.id)
                    || rec.children.iter().any(|c| self.commands.contains(c));
            }
            let media = matches!(&rec.kind, Kind::Registered { name }
                if self.registry.get(name).is_some_and(|r| r.is_media()));
            if media {
                self.media.insert(rec.id);
            } else {
                self.media.remove(&rec.id);
            }
            if let Kind::Registered { name } = &rec.kind
                && self.registry.get(name).is_some_and(|r| r.is_input())
            {
                let value = rec
                    .props
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                reconcile(self.inputs.entry(rec.id).or_default(), value, rec.rev);
            }
            if let Kind::Registered { name } = &rec.kind
                && self.registry.get(name).is_some_and(|r| r.is_stateful())
            {
                self.locals
                    .entry(rec.id)
                    .or_default()
                    .apply_panes(&rec.props);
            }
            self.nodes.insert(
                rec.id,
                Node {
                    rec,
                    version: stamp,
                    key,
                    on,
                },
            );
        }
        for id in changed {
            let mut at = id;
            while let Some(&p) = self.parents.get(&at) {
                let Some(parent) = self.nodes.get_mut(&p) else {
                    break;
                };
                if parent.version == stamp {
                    break;
                }
                parent.version = stamp;
                at = p;
            }
        }

        // Handlers that outlived their node may have made detached inputs.
        if self.inputs.len() > self.nodes.len() {
            let nodes = &self.nodes;
            self.inputs.retain(|id, _| nodes.contains_key(id));
        }

        if commands_changed {
            self.refresh_commands();
        }

        for r in &c.requests {
            self.request(r, tx);
        }

        match c.motion {
            // A reply to a press animates as the handler's own commit would have; a reply to
            // typing lands at once, as Rune lands typing (section 4.7).
            Motion::Default => {
                if let Some(id) = c.replies_to
                    && !self.typing.remove(&id)
                {
                    tx.animated();
                }
            }
            Motion::Instant => tx.instant(),
            Motion::Animated => tx.animated(),
            Motion::Spring { duration, bounce } => {
                tx.animated();
                if let Some(s) = spring(duration, bounce) {
                    tx.motion(s);
                }
            }
        }
        if let (Motion::Instant | Motion::Animated | Motion::Spring { .. }, Some(id)) =
            (&c.motion, c.replies_to)
        {
            self.typing.remove(&id);
        }
    }

    /// Carries out one request through `tx`. Requests for nodes not in the tree are dropped.
    fn request(&mut self, r: &Request, tx: &mut Tx) {
        let key = |node: &NodeId| self.nodes.get(node).map(|n| n.key.to_string());
        match r {
            Request::Focus { node, ring } => {
                if let Some(k) = key(node) {
                    tx.focus(k, *ring);
                }
            }
            Request::Blur => tx.blur(),
            Request::ScrollIntoView { node } => {
                if let Some(k) = key(node) {
                    tx.scroll_into_view(k);
                }
            }
            Request::ScrollCenter { node } => {
                if let Some(k) = key(node) {
                    tx.scroll_center(k);
                }
            }
            Request::ScrollToBottom { node } => {
                if let Some(k) = key(node) {
                    tx.scroll_to_bottom(k);
                }
            }
            Request::ScrollToHighlight { node, id, center } => {
                if let Some(k) = key(node) {
                    let k = highlight_key(&k, id);
                    if *center {
                        tx.scroll_center(k);
                    } else {
                        tx.scroll_into_view(k);
                    }
                }
            }
            Request::ClearSelection => tx.clear_text_selection(),
            Request::SetSelection {
                node,
                anchor,
                focus,
            } => {
                let Some(input) = self.live_input(*node) else {
                    return;
                };
                let (a, f) = (to_byte(&input.text, *anchor), to_byte(&input.text, *focus));
                input.set_selection(a, f);
                self.selection_changed(*node, tx);
            }
            Request::InsertText {
                node,
                text,
                from,
                to,
            } => {
                let Some(input) = self.live_input(*node) else {
                    return;
                };
                let (start, end) = input.range();
                let from = from.map_or(start, |u| to_byte(&input.text, u));
                let to = to.map_or(end, |u| to_byte(&input.text, u));
                input.set_selection(from.min(to), from.max(to));
                input.insert(text);
                self.text_changed(*node, tx);
                self.selection_changed(*node, tx);
            }
        }
    }

    /// The `TextEdit` of input node `id`, when it is in the tree.
    fn live_input(&mut self, id: NodeId) -> Option<&mut TextEdit> {
        if !self.nodes.contains_key(&id) {
            return None;
        }
        self.inputs.get_mut(&id).map(|i| &mut i.edit)
    }

    /// Builds the surface. Call it from the app's view function.
    ///
    /// The host's safe-area insets ([`Runtime::set_safe_area`](rune::Runtime::set_safe_area): the
    /// iOS notch and home indicator) pad the surface, with the page color running under them to
    /// the screen edges. Desktop windows have none.
    pub fn view(&self, cx: &mut Cx<S>) -> El {
        let kit = (self.theme)(cx.system_dark());
        let root = self.build_base(&kit);
        let [t, r, b, l] = cx.safe_area();
        let root = if t == 0.0 && r == 0.0 && b == 0.0 && l == 0.0 {
            root
        } else {
            col()
                .w_full()
                .h_full()
                .fill(kit.c.page)
                .pt(t)
                .pr(r)
                .pb(b)
                .pl(l)
                .children([root])
        };
        let at = |a: At<'_>| match a {
            At::Caret(key) => cx.caret(key),
            At::Layout(key) => cx.window_layout(key),
            At::Selection => bounds(&cx.selection_rects()),
        };
        self.layered(root, &kit, &at)
    }

    /// [`view`](Self::view) with a given `Kit`, for tests and apps that theme per window.
    /// Caret-anchored popovers hang from their element here.
    pub fn build_root(&self, kit: &Kit) -> El {
        self.layered(self.build_base(kit), kit, &|_| None)
    }

    /// `base` under the overlay layer (`rune_kit::root`): the overlay registrations (sheets,
    /// listboxes) and then the popovers, whose keys it also routes. Always wrapped, so an
    /// overlay opening does not move the tree under it.
    fn layered(&self, base: El, kit: &Kit, at: AtOf<'_>) -> El {
        let mut overlays = Vec::new();
        if self.status == Status::Running && self.nodes.contains_key(&ROOT) {
            let b = Build {
                kit,
                edits: Rc::new(self.edit_versions()),
            };
            overlays = self.overlays(&b);
            for &id in &self.popovers {
                if let Some(n) = self.nodes.get(&id) {
                    self.build_popover(n, &b, at, &mut overlays);
                }
            }
        }
        let root = rune_kit::root(base, overlays);
        let keyed = self
            .popovers
            .iter()
            .filter_map(|id| self.nodes.get(id))
            .any(|n| n.on.iter().any(|e| e == "key"));
        if !keyed {
            return root;
        }
        let lens = self.lens;
        root.on_key_preview(move |s: &mut S, ev, tx| lens(s).popover_key(ev, tx))
    }

    /// Popover `n`: its children on a raised surface anchored to its anchor element, that
    /// element's caret or highlight, or the text selection, pushed into `out` (after an anchor
    /// element at that rect when it has one).
    fn build_popover(&self, n: &Node, b: &Build<'_>, at: AtOf<'_>, out: &mut Vec<El>) {
        let kit = b.kit;
        let p: PopoverProps = Self::props(n);
        let mut content = apply_style(col(), &n.rec.style, kit).children(self.children(n, b));
        if let Some(w) = p.width {
            content = content.w(w);
        }
        let surface = if p.bare == Some(true) {
            content
        } else {
            rune_kit::popover::raised(kit, content, kit.radius.md)
        };
        let mut surface = self
            .lives
            .bind(apply_motion(surface, &n.rec.style), &n.rec.live);
        if p.selection == Some(true) {
            // Its buttons act on the selection: pressing one must not clear it first.
            surface = surface.keeps_text_selection();
        }
        let mut anchor = p.anchor.clone();
        let rect = if p.caret == Some(true) {
            at(At::Caret(&p.anchor))
        } else if p.selection == Some(true) {
            at(At::Selection)
        } else if let Some(id) = &p.highlight {
            at(At::Layout(&highlight_key(&p.anchor, id)))
        } else {
            None
        };
        if let Some([x, y, w, h]) = rect {
            anchor = caret_key(&n.key);
            out.push(
                rune::el()
                    .key(anchor.clone())
                    .absolute(x, y)
                    .size(w.max(1.0), h.max(1.0)),
            );
        }
        let placement = p.placement.unwrap_or_default().into();
        out.push(rune_kit::popover::anchored(
            kit,
            surface.key(n.key.to_string()),
            &anchor,
            placement,
            p.gap.unwrap_or(4.0),
        ));
    }

    /// The window's key preview while a popover listens to `key`: ↑ ↓ ↩ ⇥ Esc, unmodified,
    /// go to the first such popover whose anchor holds the focus, before the focused field.
    fn popover_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(k) = PopoverKey::of(ev) else {
            return false;
        };
        let hit = self.popovers.iter().copied().find(|id| {
            self.nodes.get(id).is_some_and(|n| {
                n.on.iter().any(|e| e == "key")
                    && tx.focus_within(&Self::props::<PopoverProps>(n).anchor)
            })
        });
        let Some(id) = hit else { return false };
        let payload = serde_json::to_value(k).unwrap_or_default();
        self.send(id, "key", payload, tx);
        true
    }

    /// The surface without the overlay layer.
    fn build_base(&self, kit: &Kit) -> El {
        match &self.status {
            Status::Failed(msg) => error_card("The Effect script failed", msg, kit),
            _ if self.nodes.contains_key(&ROOT) => {
                let b = Build {
                    kit,
                    edits: Rc::new(self.edit_versions()),
                };
                self.build(ROOT, &b)
            }
            _ => col().w_full().h_full(),
        }
    }

    /// What the overlay registrations (sheets, listboxes) draw above the window, in node order.
    /// They build outside the tree, since a memoized ancestor would skip them.
    fn overlays(&self, b: &Build<'_>) -> Vec<El> {
        let mut ids: Vec<_> = self
            .nodes
            .values()
            .filter(|n| match &n.rec.kind {
                Kind::Registered { name } => {
                    self.registry.get(name).is_some_and(|r| r.is_overlay())
                }
                _ => false,
            })
            .map(|n| n.rec.id)
            .collect();
        ids.sort_unstable();
        let mut layer = Vec::new();
        for id in ids {
            let n = &self.nodes[&id];
            if let Kind::Registered { name } = &n.rec.kind {
                self.build_registered(n, name, b, Some(&mut layer));
            }
        }
        layer
    }

    /// Rune edits a field's `TextEdit` in place, without a commit, so the memos above a text
    /// input must also change with its text, selection and focus: each input's hash, summed
    /// into every ancestor.
    fn edit_versions(&self) -> HashMap<NodeId, u64> {
        let mut out = HashMap::new();
        let hasher = std::collections::hash_map::RandomState::new();
        for (&id, input) in &self.inputs {
            let h = hasher.hash_one(&input.edit);
            self.sum_into_ancestors(&mut out, id, h);
        }
        for (&id, local) in &self.locals {
            self.sum_into_ancestors(&mut out, id, local.stamp());
        }
        // A picture landing changes what a media node shows without a commit, as typing does.
        let epoch = crate::media::epoch();
        if epoch > 0 {
            for &id in &self.media {
                let mut at = id;
                while let Some(&p) = self.parents.get(&at) {
                    let v: &mut u64 = out.entry(p).or_default();
                    *v = v.wrapping_add(epoch);
                    at = p;
                }
            }
        }
        out
    }

    fn sum_into_ancestors(&self, out: &mut HashMap<NodeId, u64>, id: NodeId, h: u64) {
        let mut at = id;
        while let Some(&p) = self.parents.get(&at) {
            let v: &mut u64 = out.entry(p).or_default();
            *v = v.wrapping_add(h);
            at = p;
        }
    }

    fn build(&self, id: NodeId, b: &Build<'_>) -> El {
        let kit = b.kit;
        let Some(n) = self.nodes.get(&id) else {
            return error_card("Missing node", &format!("node {id} was never sent"), kit);
        };
        // A registration picks its own root key (a labelled Kit slider keys its root
        // `{key}-field`), which a memo would replace, so registered nodes build each time their
        // parent does. They are leaves or cheap wrappers; their children still memo below.
        if matches!(n.rec.kind, Kind::Registered { .. }) {
            return self.build_node(n, b);
        }
        let edits = b.edits.get(&id).copied().unwrap_or(0);
        let version = (n.version, self.events.is_some(), edits, self.theme_rev);
        // The memo id is the subtree root's Rune key; memos nest, so ids are scoped by parent.
        memo(n.key.to_string(), version, || self.build_node(n, b))
    }

    fn children(&self, n: &Node, b: &Build<'_>) -> Vec<El> {
        n.rec
            .children
            .iter()
            .filter(|c| !self.commands.contains(c) && !self.popovers.contains(c))
            .map(|&c| self.build(c, b))
            .collect()
    }

    fn build_node(&self, n: &Node, b: &Build<'_>) -> El {
        let r = &n.rec;
        let mut el = self.build_kind(n, b);
        // A parent of shortcuts hears keys first while focus is inside it, for the ones scoped
        // to it (`focusWithin`): before the focused field.
        let has_shortcut = r.children.iter().any(|c| {
            self.nodes
                .get(c)
                .is_some_and(|c| c.rec.kind == Kind::Shortcut)
        });
        if has_shortcut {
            let (lens, id) = (self.lens, r.id);
            el = el.on_key_preview(move |s: &mut S, ev, tx| lens(s).on_key_within(id, ev, tx));
        }
        let el = apply_motion(el, &r.style);
        self.lives.bind(el, &r.live)
    }

    fn build_kind(&self, n: &Node, b: &Build<'_>) -> El {
        let kit = b.kit;
        let r = &n.rec;
        match &r.kind {
            Kind::Root => apply_style(col().w_full().h_full().fill(kit.c.page), &r.style, kit)
                .children(self.children(n, b)),
            Kind::Row => apply_style(row(), &r.style, kit).children(self.children(n, b)),
            Kind::Col => apply_style(col(), &r.style, kit).children(self.children(n, b)),
            Kind::Box => apply_style(rune::el(), &r.style, kit).children(self.children(n, b)),
            Kind::Spacer => apply_style(spacer(), &r.style, kit),
            Kind::VirtualList => self.build_virtual(n, b),
            Kind::Text => {
                // A text node, or a text element whose text children are joined.
                let content = match &r.text {
                    Some(t) => t.clone(),
                    None => r
                        .children
                        .iter()
                        .filter_map(|c| self.nodes.get(c)?.rec.text.as_deref())
                        .collect(),
                };
                let t = apply_text(text(content.clone()), &r.style, kit);
                // `#text` nodes and plain `h.text`s carry no props.
                let t = if r.props.as_object().is_some_and(|p| !p.is_empty()) {
                    self.text_ranges(t, n, content, kit)
                } else {
                    t
                };
                apply_style(t, &r.style, kit)
            }
            Kind::Registered { name } => self.build_registered(n, name, b, None),
            // Commands draw nothing; `children` skips them, but a virtual row may not.
            // Popovers draw in the overlay layer (`layered`).
            Kind::Shortcut | Kind::Menu | Kind::MenuItem | Kind::MenuSeparator | Kind::Popover => {
                rune::el()
            }
        }
    }

    /// `h.text`'s props: selection, highlights, and their events (section 4.9).
    fn text_ranges(&self, mut t: El, n: &Node, content: String, kit: &Kit) -> El {
        let p: TextProps = Self::props(n);
        let emit: Emit<Option<TextRangeSelection>> =
            Emit::new(n.rec.id, n.key.clone(), n.on.clone(), self.events.clone());
        for h in p.highlights.iter().flatten() {
            if let Some(h) = text_highlight(h, emit.key(), &content, kit) {
                t = t.text_highlight(h);
            }
        }
        if p.selectable != Some(true) {
            return crate::rich::on_highlight_press::<S, _>(t, &emit);
        }
        t = t.selectable(true);
        if emit.listens("selection") {
            let (emit, content): (_, Rc<str>) = (emit.clone(), content.into());
            t = t.on_selection_change(move |_: &mut S, ch, tx: &mut Tx| {
                if ch.dragging() {
                    return;
                }
                let (emit, content, sel) = (emit.clone(), content.clone(), ch.selection().cloned());
                tx.read_elements(move |_: &mut S, els, tx| {
                    let key = emit.key();
                    let ev = sel.and_then(|s| text_selection(&s, key, &content, els));
                    if selection_changed(key, ev.as_ref()) {
                        emit.send_tx("selection", ev, tx);
                    }
                });
            });
        }
        crate::rich::on_highlight_press::<S, _>(t, &emit)
    }

    /// A scroll viewport around a column of rows Rune lays out only in view (section 4.6). With
    /// a reader, rows are also built only in view, by index, from the records in `&S`.
    fn build_virtual(&self, n: &Node, b: &Build<'_>) -> El {
        let r = &n.rec;
        let row_h = r
            .props
            .get("rowHeight")
            .and_then(|v| v.as_f64())
            .map(|v| v as f32)
            .filter(|h| *h > 0.0)
            .unwrap_or(32.0);
        let outer = col().w_full().grow(1.0).scroll(ScrollSpec {
            stick_bottom: r.style.stick_bottom == Some(true),
        });
        let outer = apply_style(outer, &r.style, b.kit);
        let rows = col()
            .key(format!("{}/rows", n.key))
            .w_full()
            .growth(GrowthSpec::default());
        let Some(reader) = self.reader else {
            return outer.child(rows.virtualize(row_h).children(self.children(n, b)));
        };
        let parent = r.id;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        r.children.hash(&mut h);
        let (kit, edits) = (b.kit.clone(), b.edits.clone());
        let rows = rows
            .virtual_rows(
                r.children.len(),
                row_h,
                move |s: &S, i| {
                    let v = reader(s);
                    match v.child(parent, i) {
                        Some(c) => Cow::Borrowed(&*c.key),
                        None => Cow::Owned(format!("missing{i}")),
                    }
                },
                move |s: &S, i| {
                    let v = reader(s);
                    let b = Build {
                        kit: &kit,
                        edits: edits.clone(),
                    };
                    match v.child(parent, i) {
                        Some(c) => v.build(c.rec.id, &b),
                        None => col(),
                    }
                },
            )
            .virtual_rows_version(h.finish());
        outer.child(rows)
    }

    /// Child `i` of node `parent`.
    fn child(&self, parent: NodeId, i: usize) -> Option<&Node> {
        let id = self.nodes.get(&parent)?.rec.children.get(i)?;
        self.nodes.get(id)
    }

    /// Builds registered node `n`. A registration with an overlay builds twice: in the tree
    /// (`layer` is `None`, its overlay discarded and its children skipped) and for the window's
    /// layer (`Some`, its element discarded).
    fn build_registered(
        &self,
        n: &Node,
        name: &str,
        b: &Build<'_>,
        layer: Option<&mut Vec<El>>,
    ) -> El {
        let kit = b.kit;
        let r = &n.rec;
        let Some(reg) = self.registry.get(name) else {
            let detail = match self.unknown_hint {
                Some(hint) => format!("{name}: {hint}"),
                None => name.to_owned(),
            };
            return error_card("Unknown view", &detail, kit);
        };
        let children = if reg.is_container() && (!reg.is_overlay() || layer.is_some()) {
            self.children(n, b)
        } else {
            Vec::new()
        };
        let cx = NodeCx {
            node: r.id,
            key: n.key.clone(),
            on: n.on.clone(),
            sender: self.events.clone(),
            kit,
            edit: self.inputs.get(&r.id).map(|i| &i.edit),
            local: self.locals.get(&r.id),
            lens: self.lens,
        };
        let mut scratch = Vec::new();
        let in_layer = layer.is_some();
        let layer = layer.unwrap_or(&mut scratch);
        match reg.build(&r.props, &cx, children, layer) {
            Ok(_) if in_layer => col(),
            // A registration that keyed its root keeps that key; otherwise the node's
            // key goes on it, for springs, focus, accessibility and tests.
            Ok(el) if el.key_ref().is_some() => apply_style(el, &r.style, kit),
            Ok(el) => apply_style(el.key(n.key.to_string()), &r.style, kit),
            Err(e) => {
                eprintln!("effect-rune: props for {name} (node {}): {e}", r.id);
                error_card(&format!("Bad props for {name}"), &e, kit)
            }
        }
    }

    /// Sends `name` on node `id` as a handler would, holding the frame. For handlers an app
    /// attaches itself, and for tests.
    pub fn send(&self, id: NodeId, name: &str, payload: serde_json::Value, tx: &mut Tx) {
        let listens = self
            .nodes
            .get(&id)
            .is_some_and(|n| n.on.iter().any(|e| e == name));
        if let (true, Some(events)) = (listens, &self.events) {
            events.send(id, name, payload);
            tx.hold_frame(HOLD_FRAME);
        }
    }
}

/// Commands: shortcuts and the menu bar (section 4.8).
impl<S: 'static> EffectView<S> {
    /// Installs the menu bar: `set` gets the native items whenever the declared menus change
    /// (and an empty list when the tree goes away). The runner passes `AppHandle::set_menu`.
    pub fn with_menu_bar(mut self, set: impl Fn(Vec<MenuItem<S>>) + 'static) -> Self {
        self.set_menu_bar(set);
        self
    }

    /// [`with_menu_bar`](Self::with_menu_bar) on a view already built; installs the current
    /// menus at once if there are any.
    pub fn set_menu_bar(&mut self, set: impl Fn(Vec<MenuItem<S>>) + 'static) {
        let set: MenuBarSink<S> = Rc::new(set);
        if !self.menus.is_empty() {
            set(self.menu_items());
        }
        self.menu_bar = Some(set);
    }

    /// The menus the tree declares, in tree order.
    pub fn menus(&self) -> &[MenuSpec] {
        &self.menus
    }

    /// The window's key handler: the first mounted window shortcut or menu item whose keys `ev`
    /// is fires (`fire`, or `select`), and the key is taken. Editing roles are left to the
    /// focused field. Call it from `AppSpec::on_key`; Rune calls it after the focused element.
    pub fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        self.key_for(None, ev, tx)
    }

    /// The key preview of node `parent`, focus being inside it: its `focusWithin` shortcuts.
    fn on_key_within(&mut self, parent: NodeId, ev: &KeyEvent, tx: &mut Tx) -> bool {
        self.key_for(Some(parent), ev, tx)
    }

    fn key_for(&mut self, scope: Option<NodeId>, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let hit = self.bindings.iter().find(|b| {
            b.scope == scope
                && (b.repeat || !tx.key_repeat())
                && !b.role.is_some_and(MenuRole::edits)
                && b.keys.matches_tx(ev, tx)
        });
        let Some(hit) = hit else { return false };
        let (node, event) = (hit.node, hit.event);
        if event == "select" {
            self.pick_node(node, tx)
        } else {
            self.fire(node, event, tx)
        }
    }

    /// Picks the menu item whose id (its Rune key) is `id`, as a click on it would: for
    /// headless tests and app-drawn menus. False when there is no such enabled item.
    pub fn pick_menu_item(&mut self, id: &str, tx: &mut Tx) -> bool {
        let node = self
            .nodes
            .iter()
            .find(|(_, n)| &*n.key == id && n.rec.kind == Kind::MenuItem)
            .map(|(id, _)| *id);
        node.is_some_and(|node| self.pick_node(node, tx))
    }

    fn pick_node(&mut self, node: NodeId, tx: &mut Tx) -> bool {
        if !self.pickable.contains(&node) {
            return false;
        }
        let role = self
            .nodes
            .get(&node)
            .and_then(|n| serde_json::from_value::<MenuItemProps>(n.rec.props.clone()).ok())
            .and_then(|p| p.role);
        if let Some(role) = role {
            role.run(tx);
        }
        self.fire(node, "select", tx) || role.is_some()
    }

    fn fire(&mut self, node: NodeId, event: &str, tx: &mut Tx) -> bool {
        let listens = self
            .nodes
            .get(&node)
            .is_some_and(|n| n.on.iter().any(|e| e == event));
        if listens {
            self.send(node, event, serde_json::Value::Null, tx);
        }
        listens
    }

    /// Rebuilds the bindings and menus from the tree, and the menu bar when they changed.
    fn refresh_commands(&mut self) {
        let mut out = Commands::default();
        if !self.commands.is_empty() {
            self.collect(ROOT, ROOT, &mut out);
        }
        self.bindings = out.bindings;
        self.pickable = out.pickable;
        if self.menus != out.menus {
            self.menus = out.menus;
            if let Some(set) = self.menu_bar.clone() {
                set(self.menu_items());
            }
        }
    }

    fn props<T: serde::de::DeserializeOwned + Default>(n: &Node) -> T {
        if n.rec.props.is_null() {
            return T::default();
        }
        serde_json::from_value(n.rec.props.clone()).unwrap_or_else(|e| {
            eprintln!(
                "effect-rune: props for {:?} (node {}): {e}",
                n.rec.kind, n.rec.id
            );
            T::default()
        })
    }

    fn collect(&self, id: NodeId, parent: NodeId, out: &mut Commands) {
        let Some(n) = self.nodes.get(&id) else { return };
        match n.rec.kind {
            Kind::Shortcut => {
                let p: ShortcutProps = Self::props(n);
                if p.disabled == Some(true) {
                    return;
                }
                match keybind(&p.keys, p.platforms.as_ref()) {
                    Ok(keys) => out.bindings.push(Binding {
                        node: id,
                        keys,
                        scope: match p.scope.unwrap_or_default() {
                            ShortcutScope::Window => None,
                            ShortcutScope::FocusWithin => Some(parent),
                        },
                        repeat: p.repeat == Some(true),
                        event: "fire",
                        role: None,
                    }),
                    Err(e) => eprintln!("effect-rune: shortcut (node {id}): {e}"),
                }
            }
            Kind::Menu => {
                let p: MenuProps = Self::props(n);
                let entries = self.menu_entries(n, p.disabled != Some(true), out);
                out.menus.push(MenuSpec {
                    title: p.title,
                    app: p.app == Some(true),
                    entries,
                });
            }
            // An item outside any menu still answers its keys.
            Kind::MenuItem => {
                self.menu_entry(n, true, out);
            }
            _ => {
                for &c in &n.rec.children {
                    self.collect(c, id, out);
                }
            }
        }
    }

    fn menu_entries(&self, menu: &Node, enabled: bool, out: &mut Commands) -> Vec<MenuEntry> {
        menu.rec
            .children
            .iter()
            .filter_map(|c| self.nodes.get(c))
            .filter_map(|n| self.menu_entry(n, enabled, out))
            .collect()
    }

    fn menu_entry(&self, n: &Node, enabled: bool, out: &mut Commands) -> Option<MenuEntry> {
        match n.rec.kind {
            Kind::MenuSeparator => Some(MenuEntry::Separator),
            Kind::Menu => {
                let p: MenuProps = Self::props(n);
                let enabled = enabled && p.disabled != Some(true);
                Some(MenuEntry::Submenu {
                    entries: self.menu_entries(n, enabled, out),
                    title: p.title,
                    enabled,
                })
            }
            Kind::MenuItem => {
                let p: MenuItemProps = Self::props(n);
                let enabled = enabled && p.disabled != Some(true);
                let keys = match (&p.keys, p.role) {
                    (Some(k), _) => keybind(k, p.platforms.as_ref())
                        .map_err(|e| eprintln!("effect-rune: menu item (node {}): {e}", n.rec.id))
                        .ok(),
                    (None, Some(role)) => Some(role.keybind()),
                    (None, None) => None,
                };
                let id = n.rec.id;
                if enabled {
                    out.pickable.insert(id);
                    if let Some(keys) = keys.clone().filter(|k| !k.chords().is_empty()) {
                        out.bindings.push(Binding {
                            node: id,
                            keys,
                            scope: None,
                            repeat: false,
                            event: "select",
                            role: p.role,
                        });
                    }
                }
                Some(MenuEntry::Item {
                    id: n.key.to_string(),
                    node: id,
                    label: p.label(),
                    keys,
                    enabled,
                    checked: p.checked == Some(true),
                    role: p.role,
                })
            }
            // Anything else inside a menu is not a menu entry.
            _ => None,
        }
    }

    /// The menus as Rune items for `AppHandle::set_menu`. On macOS the roles AppKit's standard
    /// menus already have (Edit, Window, Quit) are left to them.
    pub fn menu_items(&self) -> Vec<MenuItem<S>> {
        let mac = cfg!(target_os = "macos");
        let lens = self.lens;
        let mut items = Vec::new();
        for m in &self.menus {
            if !m.app && m.title.trim().is_empty() {
                continue;
            }
            for e in &m.entries {
                let Some(item) = native_entry(e, mac, lens) else {
                    continue;
                };
                items.push(if m.app {
                    item
                } else {
                    item.menu(m.title.clone())
                });
            }
        }
        items
    }
}

#[derive(Default)]
struct Commands {
    bindings: Vec<Binding>,
    pickable: HashSet<NodeId>,
    menus: Vec<MenuSpec>,
}

fn native_entry<S: 'static>(
    e: &MenuEntry,
    mac: bool,
    lens: fn(&mut S) -> &mut EffectView<S>,
) -> Option<MenuItem<S>> {
    match e {
        MenuEntry::Separator => Some(MenuItem::separator()),
        MenuEntry::Submenu {
            title,
            enabled,
            entries,
        } => {
            let children: Vec<_> = entries
                .iter()
                .filter_map(|e| native_entry(e, mac, lens))
                .collect();
            (!children.is_empty() && !title.trim().is_empty())
                .then(|| MenuItem::submenu(title.clone(), children).enabled(*enabled))
        }
        MenuEntry::Item {
            node,
            label,
            keys,
            enabled,
            checked,
            role,
            ..
        } => {
            if (mac && role.is_some_and(MenuRole::native_on_mac)) || label.trim().is_empty() {
                return None;
            }
            let node = *node;
            let mut item = MenuItem::with_action(label.clone(), move |s: &mut S, tx: &mut Tx| {
                lens(s).pick_node(node, tx);
            })
            // Unique, unlike JS keys, which only siblings must not share.
            .id(format!("effect-rune:{node}"))
            .enabled(*enabled)
            .checked(*checked);
            if let Some(sc) = keys
                .as_ref()
                .and_then(|k| k.chords().first().map(ToString::to_string))
                .and_then(|spec| spec.parse::<Shortcut>().ok())
            {
                item = item.key_equivalent(sc);
            }
            // The window (focused field first, then `on_key`) hears the keys before the menu,
            // as on every other platform. Editing roles go to the menu first, as AppKit's do.
            if !role.is_some_and(MenuRole::edits) {
                item = item.keys_first();
            }
            Some(item)
        }
    }
}

/// What `build` passes down: the Kit, and each node's share of its text inputs' state.
struct Build<'a> {
    kit: &'a Kit,
    edits: Rc<HashMap<NodeId, u64>>,
}

/// Takes JS's `value` for a text input if it answers the latest edit (`rev` at least the
/// input's); otherwise a newer `change` is on its way and JS will answer that one (section
/// 4.3). A taken value that differs from the text (JS rejected or reformatted the edit)
/// replaces it, keeping the selection clamped into the new text (a caret at the end stays at
/// the end). Mid-composition the text stays
/// the input method's; the `change` that ends composition is answered again.
fn reconcile(input: &mut Input, value: &str, rev: u32) {
    if rev < input.rev {
        return;
    }
    input.rev = rev;
    if input.edit.text == value || input.edit.is_composing() {
        return;
    }
    let (anchor, focus) = (input.edit.anchor, input.edit.focus);
    // A caret at the end stays at the end (where `replace_text` puts it).
    let at_end = anchor == focus && focus == input.edit.text.len();
    input.edit.replace_text(value);
    if !at_end {
        input.edit.set_selection(anchor, focus);
    }
}

/// The card a failure renders in place of what it broke: a title in the danger color and the
/// message (and stack) in mono, selectable so it can be copied. The surface shows one when the
/// script fails; nodes show one for bad props or an unknown view; `kit.errorCard` shows one from
/// JS (a component's fallback).
pub fn error_card(title: &str, detail: &str, kit: &Kit) -> El {
    col()
        .padding(12.0)
        .gap(6.0)
        .radius(kit.radius.lg)
        .fill(kit.c.danger.bg)
        .border(1.0, kit.c.danger.border)
        .child(
            text(title.to_owned())
                .font(kit.ty.ui_medium)
                .color(kit.c.danger.fg),
        )
        .child(
            text(detail.to_owned())
                .font(kit.ty.mono)
                .color(kit.c.text_base)
                .selectable(true)
                .wrap(),
        )
}

/// The box around `rects` (`[x, y, w, h]` each), or `None` when there are none.
fn bounds(rects: &[[f32; 4]]) -> Option<[f32; 4]> {
    let first = rects.first()?;
    let (mut x0, mut y0) = (first[0], first[1]);
    let (mut x1, mut y1) = (first[0] + first[2], first[1] + first[3]);
    for r in &rects[1..] {
        x0 = x0.min(r[0]);
        y0 = y0.min(r[1]);
        x1 = x1.max(r[0] + r[2]);
        y1 = y1.max(r[1] + r[3]);
    }
    Some([x0, y0, x1 - x0, y1 - y0])
}
