//! [`EffectView`]: the node records one surface shows, applied from commits and built into
//! `El`s with one `rune::memo` per node.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Cx, El, Tx, col, memo, row, spacer, text};
use rune_kit::Kit;

use crate::events::EventSender;
use crate::protocol::{Commit, Hello, Kind, Motion, NodeId, NodeRecord, PROTOCOL_VERSION, ROOT};
use crate::registry::{NodeCx, Registry};
use crate::style::{apply_style, text_color, text_font};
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
    events: Option<EventSender>,
    registry: Rc<Registry<S>>,
    theme: fn(bool) -> Kit,
    surface: u32,
    status: Status,
    /// Bumped on every apply; node versions are stamps of it.
    stamp: u64,
    last_seq: u64,
}

impl<S: 'static> EffectView<S> {
    /// An empty view building registered kinds from `registry`, themed with `Kit::neutral`.
    pub fn new(registry: Registry<S>) -> Self {
        EffectView {
            nodes: HashMap::new(),
            parents: HashMap::new(),
            events: None,
            registry: Rc::new(registry),
            theme: Kit::neutral,
            surface: 0,
            status: Status::Waiting,
            stamp: 0,
            last_seq: 0,
        }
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
    /// nodes and their ancestors, and sets the commit's motion on `tx`.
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

        match c.motion {
            Motion::Default => {}
            Motion::Instant => tx.instant(),
            Motion::Animated => tx.animated(),
        }
    }

    /// Builds the surface. Call it from the app's view function.
    pub fn view(&self, cx: &mut Cx<S>) -> El {
        let kit = (self.theme)(cx.system_dark());
        self.build_root(&kit)
    }

    /// [`view`](Self::view) with a given `Kit`, for tests and apps that theme per window.
    pub fn build_root(&self, kit: &Kit) -> El {
        match &self.status {
            Status::Failed(msg) => error_card("The Effect script failed", msg, kit),
            _ if self.nodes.contains_key(&ROOT) => self.build(ROOT, kit),
            _ => col().w_full().h_full(),
        }
    }

    fn build(&self, id: NodeId, kit: &Kit) -> El {
        let Some(n) = self.nodes.get(&id) else {
            return error_card("Missing node", &format!("node {id} was never sent"), kit);
        };
        // A registration picks its own root key (a labelled Kit slider keys its root
        // `{key}-field`), which a memo would replace, so registered nodes build each time their
        // parent does. They are leaves or cheap wrappers; their children still memo below.
        if matches!(n.rec.kind, Kind::Registered { .. }) {
            return self.build_node(n, kit);
        }
        let version = (n.version, self.events.is_some());
        // The memo id is the subtree root's Rune key; memos nest, so ids are scoped by parent.
        memo(n.key.to_string(), version, || self.build_node(n, kit))
    }

    fn children(&self, n: &Node, kit: &Kit) -> Vec<El> {
        n.rec.children.iter().map(|&c| self.build(c, kit)).collect()
    }

    fn build_node(&self, n: &Node, kit: &Kit) -> El {
        let r = &n.rec;
        match &r.kind {
            Kind::Root => apply_style(col().w_full().h_full().fill(kit.c.page), &r.style, kit)
                .children(self.children(n, kit)),
            Kind::Row => apply_style(row(), &r.style, kit).children(self.children(n, kit)),
            Kind::Col => apply_style(col(), &r.style, kit).children(self.children(n, kit)),
            Kind::Box => apply_style(rune::el(), &r.style, kit).children(self.children(n, kit)),
            Kind::Spacer => apply_style(spacer(), &r.style, kit),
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
                let t = text(content)
                    .font(text_font(&r.style, kit))
                    .color(text_color(&r.style, kit));
                let t = match r.style.lines {
                    Some(l) => t.max_lines(l as usize),
                    None => t,
                };
                apply_style(t, &r.style, kit)
            }
            Kind::Registered { name } => self.build_registered(n, name, kit),
        }
    }

    fn build_registered(&self, n: &Node, name: &str, kit: &Kit) -> El {
        let r = &n.rec;
        let Some(reg) = self.registry.get(name) else {
            return error_card("Unknown view", name, kit);
        };
        let children = if reg.is_container() {
            self.children(n, kit)
        } else {
            Vec::new()
        };
        let cx = NodeCx {
            node: r.id,
            key: n.key.clone(),
            on: n.on.clone(),
            sender: self.events.clone(),
            kit,
        };
        match reg.build(&r.props, &cx, children) {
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

fn error_card(title: &str, detail: &str, kit: &Kit) -> El {
    col()
        .padding(12.0)
        .gap(6.0)
        .radius(8.0)
        .fill(kit.c.layer_01)
        .child(
            text(title.to_owned())
                .font(kit.ty.ui_medium)
                .color(kit.c.danger.fg),
        )
        .child(
            text(detail.to_owned())
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .wrap(),
        )
}
