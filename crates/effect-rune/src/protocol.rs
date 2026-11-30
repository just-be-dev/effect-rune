//! The wire types between the `effect-js` thread and the UI thread (docs/DESIGN.md section 3).
//!
//! Defined once here; `cargo test` regenerates the TypeScript copies in
//! `packages/effect-rune/src/protocol/` through `ts-rs` (see `.cargo/config.toml`), so the
//! adapter and this crate cannot drift. Values cross as owned Rust data: the JS thread converts
//! the adapter's plain objects with `rquickjs-serde`, never through JSON text.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Bumped on any change to these types. A host that receives a [`Hello`] with another version
/// renders an error card naming both instead of applying commits it may misread.
pub const PROTOCOL_VERSION: u32 = 1;

/// A node allocated by the adapter. `0` is the surface's root.
pub type NodeId = u32;
/// An input event, numbered by the UI thread.
pub type EventId = u32;

/// The root node every surface starts with.
pub const ROOT: NodeId = 0;

/// JS → UI thread, once at startup before any commit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Hello {
    pub protocol: u32,
    /// The adapter's package version, for the error card.
    pub adapter: String,
}

/// JS → UI thread, one per `@effect/ui` flush (and one empty reply per input event that changed
/// nothing, so a held frame is released at once).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Commit {
    pub seq: u64,
    /// New or changed nodes, as full records.
    pub upsert: Vec<NodeRecord>,
    /// Nodes no longer in the tree; a dropped subtree is listed in full.
    pub drop: Vec<NodeId>,
    /// How Rune animates this commit.
    #[serde(default)]
    pub motion: Motion,
    /// The input event that caused this commit, if any.
    #[serde(default)]
    pub replies_to: Option<EventId>,
}

/// What a node is.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(tag = "_tag")]
#[ts(export)]
pub enum Kind {
    /// The surface's root: lays its children out as a column filling the window.
    Root,
    Row,
    Col,
    /// Stacks its children on top of each other.
    Box,
    /// A text run: a text node's own `text`, or an element whose text children are joined.
    Text,
    Spacer,
    /// A view from the [`Registry`](crate::Registry), Kit controls included.
    Registered {
        name: String,
    },
}

/// One node's full state. Applying it replaces whatever the host had for `id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct NodeRecord {
    pub id: NodeId,
    pub kind: Kind,
    /// The `@effect/ui` key, when the author set one. Becomes the Rune element key.
    #[serde(default)]
    pub key: Option<String>,
    /// Text nodes only.
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub style: Style,
    /// Props for registered kinds, decoded by the registration on the UI thread.
    #[serde(default)]
    #[ts(type = "unknown")]
    pub props: serde_json::Value,
    /// The events JS listens to on this node (`"press"`, `"change"`, …).
    #[serde(default)]
    pub on: Vec<String>,
    #[serde(default)]
    pub children: Vec<NodeId>,
}

/// UI thread → JS.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Event {
    pub id: EventId,
    pub node: NodeId,
    /// `"press"`, `"change"`, or a registration's event name.
    pub name: String,
    #[ts(type = "unknown")]
    pub payload: serde_json::Value,
    /// Input revision, for controlled values (section 4.3; always 0 until M2's text fields).
    pub rev: u32,
}

/// How Rune animates a commit (section 4.7).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "_tag")]
#[ts(export)]
pub enum Motion {
    /// What Rune does for the input that caused it.
    #[default]
    Default,
    Instant,
    Animated,
}

/// A size along one axis: points, `"full"`, or a percentage such as `"40%"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum Size {
    Points(f32),
    Relative(String),
}

/// Cross-axis alignment of a container's children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

/// Main-axis distribution of a container's children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Justify {
    Start,
    Center,
    End,
    Between,
    Around,
    Evenly,
}

/// Text weight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
    Bold,
}

/// Typed layout and paint props, named as rune-luau's `@rune/ui` names them (section 4.4).
///
/// M1 carries the subset below; M2 completes the table. Colors are Kit palette tokens
/// (`"text"`, `"muted"`, `"accent"`, `"card"`, …) or `"#rrggbb"` / `"#rrggbbaa"`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Style {
    pub w: Option<Size>,
    pub h: Option<Size>,
    pub min_w: Option<f32>,
    pub max_w: Option<f32>,
    pub min_h: Option<f32>,
    pub max_h: Option<f32>,
    pub grow: Option<f32>,
    pub pad: Option<f32>,
    pub px: Option<f32>,
    pub py: Option<f32>,
    pub pt: Option<f32>,
    pub pr: Option<f32>,
    pub pb: Option<f32>,
    pub pl: Option<f32>,
    pub gap: Option<f32>,
    pub align: Option<Align>,
    pub justify: Option<Justify>,
    pub wrap: Option<bool>,
    pub fill: Option<String>,
    pub radius: Option<f32>,
    pub opacity: Option<f32>,
    pub press_scale: Option<f32>,
    /// Accessibility label.
    pub label: Option<String>,
    // Text
    pub size: Option<f32>,
    pub weight: Option<Weight>,
    pub color: Option<String>,
    pub lines: Option<u32>,
}
