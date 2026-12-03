//! State a node keeps on the Rust side because Rune edits it between commits: whether a select's
//! listbox is open, and a split view's pane widths (docs/DESIGN.md section 4.8).

use std::cell::Cell;

use rune_kit::PaneState;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Which pane of a `kit.splitView`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "PaneName")]
pub enum PaneSide {
    Sidebar,
    Inspector,
}

/// A pane's width and whether it shows, as JS gives them (`kit.splitView`'s `sidebar` and
/// `inspector` props). JS's values apply when they change; until then the user's drags and
/// toggles stand, and the `resize` event tells JS about them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct PaneProps {
    /// Points. 248 when absent (a sidebar) or 280 (an inspector).
    pub width: Option<f32>,
    /// Shown (the default) or collapsed.
    pub open: Option<bool>,
    /// The narrowest the pane drags to (160 by default). Dragging below half of it collapses.
    pub min: Option<f32>,
    /// The widest the pane drags to (480 by default).
    pub max: Option<f32>,
}

/// What `kit.splitView`'s `resize` event carries: a pane's width and openness once the user's
/// drag or toggle settled. Send it back as the pane's props to persist the layout.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "PaneChange")]
pub struct PaneChange {
    pub pane: PaneSide,
    pub width: f32,
    pub open: bool,
}

pub(crate) struct PaneSlot {
    pub state: PaneState,
    seen: PaneProps,
    /// The last (width, open) JS knows: what it set, or what a `resize` reported.
    reported: Cell<(f32, bool)>,
}

impl PaneSlot {
    fn new(side: PaneSide, p: &PaneProps) -> Self {
        let default = match side {
            PaneSide::Sidebar => 248.0,
            PaneSide::Inspector => 280.0,
        };
        let mut state = PaneState::new(p.width.unwrap_or(default));
        if p.min.is_some() || p.max.is_some() {
            state = state.range(
                p.min.unwrap_or(PaneState::MIN),
                p.max.unwrap_or(PaneState::MAX),
            );
        }
        if p.open == Some(false) {
            state = state.collapsed();
        }
        PaneSlot {
            reported: Cell::new((state.width(), state.is_open())),
            state,
            seen: *p,
        }
    }

    /// Takes the fields of `p` that JS changed since it last set them.
    fn reconcile(&mut self, p: &PaneProps) {
        if *p == self.seen {
            return;
        }
        if (p.min, p.max) != (self.seen.min, self.seen.max) {
            self.state = self.state.range(
                p.min.unwrap_or(PaneState::MIN),
                p.max.unwrap_or(PaneState::MAX),
            );
        }
        if p.width != self.seen.width
            && let Some(w) = p.width
        {
            self.state.set_width(w);
        }
        if p.open != self.seen.open
            && let Some(open) = p.open
        {
            self.state.set_open(open);
        }
        self.seen = *p;
        self.reported
            .set((self.state.width(), self.state.is_open()));
    }

    /// The change to tell JS about, once: not while the edge is being dragged.
    pub(crate) fn unreported(&self) -> Option<(f32, bool)> {
        let now = (self.state.width(), self.state.is_open());
        (!self.state.is_resizing() && now != self.reported.get()).then(|| {
            self.reported.set(now);
            now
        })
    }
}

/// A node's Rust-side state.
#[derive(Default)]
pub(crate) struct Local {
    pub open: bool,
    pub sidebar: Option<PaneSlot>,
    pub inspector: Option<PaneSlot>,
}

impl Local {
    pub(crate) fn pane(&self, side: PaneSide) -> Option<&PaneSlot> {
        match side {
            PaneSide::Sidebar => self.sidebar.as_ref(),
            PaneSide::Inspector => self.inspector.as_ref(),
        }
    }

    pub(crate) fn pane_mut(&mut self, side: PaneSide) -> Option<&mut PaneSlot> {
        match side {
            PaneSide::Sidebar => self.sidebar.as_mut(),
            PaneSide::Inspector => self.inspector.as_mut(),
        }
    }

    /// Follows a `kit.splitView` record's `sidebar` and `inspector` props.
    pub(crate) fn apply_panes(&mut self, props: &serde_json::Value) {
        for (side, slot) in [
            (PaneSide::Sidebar, &mut self.sidebar),
            (PaneSide::Inspector, &mut self.inspector),
        ] {
            let name = match side {
                PaneSide::Sidebar => "sidebar",
                PaneSide::Inspector => "inspector",
            };
            let p = props
                .get(name)
                .and_then(|v| serde_json::from_value::<PaneProps>(v.clone()).ok());
            match (p, slot.as_mut()) {
                (None, _) => *slot = None,
                (Some(p), None) => *slot = Some(PaneSlot::new(side, &p)),
                (Some(p), Some(slot)) => slot.reconcile(&p),
            }
        }
    }

    /// A stamp of everything the view draws from this state, summed into the memo versions of
    /// the node's ancestors (Rune changes it between commits).
    pub(crate) fn stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.open.hash(&mut h);
        for slot in [&self.sidebar, &self.inspector] {
            match slot {
                Some(s) => format!("{:?}", s.state).hash(&mut h),
                None => 0u8.hash(&mut h),
            }
        }
        h.finish()
    }
}
