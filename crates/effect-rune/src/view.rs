//! [`EffectView`]: the node records one surface shows, applied from commits and built into
//! `El`s with one `rune::memo` per node.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use rune::{Cx, El, GrowthSpec, ScrollSpec, TextEdit, Tx, col, memo, row, spacer, text};
use rune_kit::{Kit, PaneState};

use crate::events::EventSender;
use crate::live::Lives;
use crate::local::{Local, PaneSide};
use crate::motion::{apply_motion, spring};
use crate::protocol::{
    Commit, EventId, Hello, Kind, Motion, NodeId, NodeRecord, PROTOCOL_VERSION, ROOT, Request,
};
use crate::registry::{NodeCx, Registry};
use crate::style::{apply_style, apply_text};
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
}

struct Node {
    rec: NodeRecord,
    /// Bumped when this node or anything below it changes; the node's memo version.
    version: u64,
    key: Arc<str>,
    on: Arc<[String]>,
}

/// One surface's Effect UI, held in the app's state. See docs/DESIGN.md section 4.1.
pub struct EffectView<S> {
    nodes: HashMap<NodeId, Node>,
    parents: HashMap<NodeId, NodeId>,
    inputs: HashMap<NodeId, Input>,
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
    theme: fn(bool) -> Kit,
    surface: u32,
    /// Shown under an unknown registration's name in its error card.
    unknown_hint: Option<&'static str>,
    status: Status,
    /// Bumped on every apply; node versions are stamps of it.
    stamp: u64,
    last_seq: u64,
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
            locals: HashMap::new(),
            detached: PaneState::new(PaneState::MIN),
            events: None,
            lives: Lives::new(),
            typing: HashSet::new(),
            registry: Rc::new(registry),
            lens,
            reader: None,
            theme: Kit::neutral,
            surface: 0,
            unknown_hint: None,
            status: Status::Waiting,
            stamp: 0,
            last_seq: 0,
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
    pub fn with_theme(mut self, theme: fn(bool) -> Kit) -> Self {
        self.theme = theme;
        self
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
        self.locals.clear();
        self.typing.clear();
        self.events = None;
        self.lives = Lives::new();
        self.status = Status::Waiting;
        self.stamp += 1;
        self.last_seq = 0;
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

        for id in &c.drop {
            self.nodes.remove(id);
            self.parents.remove(id);
            self.inputs.remove(id);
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
    fn request(&self, r: &Request, tx: &mut Tx) {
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
        }
    }

    /// Builds the surface. Call it from the app's view function.
    ///
    /// The host's safe-area insets ([`Runtime::set_safe_area`](rune::Runtime::set_safe_area): the
    /// iOS notch and home indicator) pad the surface, with the page color running under them to
    /// the screen edges. Desktop windows have none.
    pub fn view(&self, cx: &mut Cx<S>) -> El {
        let kit = (self.theme)(cx.system_dark());
        let root = self.build_root(&kit);
        let [t, r, b, l] = cx.safe_area();
        if t == 0.0 && r == 0.0 && b == 0.0 && l == 0.0 {
            return root;
        }
        col()
            .w_full()
            .h_full()
            .fill(kit.c.page)
            .pt(t)
            .pr(r)
            .pb(b)
            .pl(l)
            .children([root])
    }

    /// [`view`](Self::view) with a given `Kit`, for tests and apps that theme per window.
    pub fn build_root(&self, kit: &Kit) -> El {
        match &self.status {
            Status::Failed(msg) => error_card("The Effect script failed", msg, kit),
            _ if self.nodes.contains_key(&ROOT) => {
                let b = Build {
                    kit,
                    edits: Rc::new(self.edit_versions()),
                };
                let base = self.build(ROOT, &b);
                rune_kit::root(base, self.overlays(&b))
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
        let version = (n.version, self.events.is_some(), edits);
        // The memo id is the subtree root's Rune key; memos nest, so ids are scoped by parent.
        memo(n.key.to_string(), version, || self.build_node(n, b))
    }

    fn children(&self, n: &Node, b: &Build<'_>) -> Vec<El> {
        n.rec.children.iter().map(|&c| self.build(c, b)).collect()
    }

    fn build_node(&self, n: &Node, b: &Build<'_>) -> El {
        let r = &n.rec;
        let el = self.build_kind(n, b);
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
                apply_style(apply_text(text(content), &r.style, kit), &r.style, kit)
            }
            Kind::Registered { name } => self.build_registered(n, name, b, None),
        }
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
