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
pub const PROTOCOL_VERSION: u32 = 7;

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

/// JS → UI thread, one per `effect/ui` flush (and one empty reply per input event that changed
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
    /// Focus and scroll requests, carried out through `Tx` after the commit is applied.
    #[serde(default)]
    pub requests: Vec<Request>,
}

/// Something a commit asks Rune to do once it is applied (section 4.1): `Tx::focus`,
/// `Tx::blur`, `Tx::scroll_into_view`, `Tx::scroll_center`, `Tx::scroll_to_bottom`. Nodes are
/// addressed by id; the host turns them into their Rune keys. A request for a node the host does
/// not have is dropped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "_tag")]
#[ts(export)]
pub enum Request {
    /// Focuses the node (a text field's editor, or its first focusable descendant), with the
    /// focus ring when `ring`.
    Focus { node: NodeId, ring: bool },
    /// Drops keyboard focus.
    Blur,
    /// Scrolls the nearest viewports just far enough to show the node.
    ScrollIntoView { node: NodeId },
    /// Scrolls the node to the vertical centre of its viewport.
    ScrollCenter { node: NodeId },
    /// Scrolls the node's viewport (the node itself, or the one containing it) to its end.
    ScrollToBottom { node: NodeId },
    /// Scrolls highlight `id` of an `h.text` or `kit.markdown` into view (to the vertical centre
    /// of its viewport when `center`): find next.
    ScrollToHighlight {
        node: NodeId,
        id: String,
        center: bool,
    },
    /// Clears the window's text selection in read-only text (a comment was added on it).
    ClearSelection,
    /// Selects `anchor..focus` in a text input (a caret when they are equal). Offsets are UTF-16
    /// code units, as JS strings count them (section 4.5).
    SetSelection {
        node: NodeId,
        anchor: u32,
        focus: u32,
    },
    /// Replaces `from..to` (UTF-16 code units; the selection when absent) in a text input with
    /// `text` and puts the caret after it, as one undoable edit: an @-mention completing. The
    /// input then sends `change` and `selection` as typing would.
    InsertText {
        node: NodeId,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        from: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        to: Option<u32>,
    },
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
    /// A scrolling column that builds only the rows in view (section 4.6). Its `props` carry
    /// `rowHeight`, the estimated row height in points (default 32).
    VirtualList,
    /// A view from the [`Registry`](crate::Registry), Kit controls included.
    Registered {
        name: String,
    },
    /// A keyboard shortcut (section 4.8): draws nothing; sends `fire` when its keys are pressed.
    /// `props` are [`ShortcutProps`](crate::commands::ShortcutProps).
    Shortcut,
    /// A menu in the menu bar, or a submenu inside another `Menu`: draws nothing. `props` are
    /// [`MenuProps`](crate::commands::MenuProps); its children are its items.
    Menu,
    /// A menu item: sends `select` when picked or its keys are pressed. `props` are
    /// [`MenuItemProps`](crate::commands::MenuItemProps).
    MenuItem,
    /// A separator line between menu items.
    MenuSeparator,
    /// A surface anchored to an element or a text input's caret, above the window while it is
    /// mounted (section 4.5). Built in the window's overlay layer, not in place. `props` are
    /// [`PopoverProps`](crate::popover::PopoverProps).
    Popover,
}

impl Kind {
    /// The kinds that declare commands (shortcuts and menus) and draw nothing.
    pub fn is_command(&self) -> bool {
        matches!(
            self,
            Kind::Shortcut | Kind::Menu | Kind::MenuItem | Kind::MenuSeparator
        )
    }
}

/// One node's full state. Applying it replaces whatever the host had for `id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct NodeRecord {
    pub id: NodeId,
    pub kind: Kind,
    /// The `effect/ui` key, when the author set one. Becomes the Rune element key.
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
    /// For controlled inputs: the latest input revision JS had seen from this node when it
    /// wrote the record (section 4.3). A record whose `rev` is behind the UI thread's does not
    /// overwrite what the user typed since. 0 for nodes that never sent one.
    #[serde(default)]
    pub rev: u32,
    /// Properties bound to JS-driven `Live` values: the JS thread sets them between frames with
    /// no commit (section 4.7).
    #[serde(default)]
    pub live: Vec<LiveBinding>,
}

/// One property of a node bound to a `Live` value, by the value's name. A name the script has
/// not set yet starts at the property's resting value (opacity and scale 1, the rest 0).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct LiveBinding {
    pub prop: LiveProp,
    pub live: String,
    /// Eases each new value in on this spring (`Live::smooth`) instead of landing it.
    #[serde(default)]
    pub smooth: Option<SpringSpec>,
}

/// What a `Live` value drives. `opacity`, `scale`, `rotation` (radians) and `blur` (sigma in
/// points) take a number; `offset` a point, `[x, y]` in points. All are paint-only: they move
/// what is drawn, not the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LiveProp {
    Opacity,
    Scale,
    Rotation,
    Blur,
    Offset,
}

/// A spring: settles in about `duration` seconds; `bounce` in (-1, 1), 0 for none.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SpringSpec {
    pub duration: f32,
    pub bounce: f32,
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
    /// Input revision, for controlled values (section 4.3): a text field bumps it per edit;
    /// 0 for events that carry no value to reconcile.
    pub rev: u32,
}

/// How Rune animates a commit (section 4.7). `effect/ui`'s `$.viewTransition(types)` picks
/// one for its flush: `["instant"]` is `Instant`, `["spring:<secs>[:<bounce>]"]` is `Spring`,
/// anything else `Animated`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "_tag")]
#[ts(export)]
pub enum Motion {
    /// What Rune does for the input that caused it: a reply to a press, a toggle or a
    /// registration's event animates (`Tx::animated`), as a Rune handler's own commit would; a
    /// reply to typing, and a commit no input caused (a timer, a host function's reply), lands
    /// at once.
    #[default]
    Default,
    /// Lands at once (`Tx::instant`).
    Instant,
    /// Animates even when no input caused it (`Tx::animated`): enter/exit transitions, layout
    /// springs, matched flights.
    Animated,
    /// `Animated` on this spring (`Tx::motion`).
    Spring { duration: f32, bounce: f32 },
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

/// A corner radius: points, or a Kit radius token.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum Radius {
    Points(f32),
    Token(RadiusToken),
}

/// `Kit::radius` by name; `full` rounds the shorter side completely.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum RadiusToken {
    Xs,
    Sm,
    Md,
    Lg,
    Xl,
    Full,
}

/// `Kit::elevation` by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Elevation {
    Raised,
    Floating,
    Overlay,
    Md,
}

/// `Kit::ty` by name: the text style a text element starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Font {
    Ui,
    UiMedium,
    UiCompact,
    Small,
    SmallMedium,
    Body,
    BodyMedium,
    Mono,
}

/// Horizontal alignment of text inside its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum TextAlign {
    Start,
    Center,
    End,
}

/// How a text element breaks lines (`wrap` on text). Text wraps at its container's width by
/// default; `lines` clamps the wrapped text with an ellipsis, `truncate` makes it one cut line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum TextWrap {
    /// Break at spaces; a word wider than the line overflows. The default.
    Word,
    /// Break at spaces, and inside a word that alone is wider than the line (long URLs, paths,
    /// hashes), as CSS `overflow-wrap: anywhere`.
    Anywhere,
    /// One line; it breaks only at explicit newlines and may overflow.
    None,
}

/// The `wrap` prop. On a container: `true` wraps a row's children onto further lines. On text:
/// a [`TextWrap`], or a boolean (`true` is `"word"`, `false` is `"none"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum Wrap {
    Flag(bool),
    Text(TextWrap),
}

/// A Kit palette token: the short names (`bg`, `card`, `text`, `muted`, ...) and every `Palette`
/// field. This enum is the source of the TypeScript `ColorToken` union and of the decoder
/// (`style::resolve_color`), whose exhaustive match keeps the two from drifting. Untyped JS may
/// also use snake_case spellings and `background` / `surface`, which resolve at runtime only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ColorToken {
    Bg,
    Card,
    Text,
    Muted,
    Faint,
    Accent,
    Border,
    Danger,
    Warning,
    Success,
    Page,
    BgBase,
    BgDeep,
    Layer01,
    Layer02,
    Layer03,
    Layer04,
    BgInverse,
    BgContrast,
    BgAccent,
    TextBase,
    TextMuted,
    TextFaint,
    TextInverse,
    TextContrast,
    TextAccent,
    TextStrong,
    IconBase,
    IconMuted,
    IconAccent,
    BorderMuted,
    BorderBase,
    BorderStrong,
    BorderWeak,
    SurfaceBase,
    SurfaceWeak,
    SurfaceRaised,
    SurfaceFloat,
    Hover,
    Pressed,
    Scrim,
    White,
    Black,
}

/// A color prop's TypeScript type: a [`ColorToken`] or a hex color (`#rgb`, `#rrggbb`,
/// `#rrggbbaa`). On the wire it is a plain string, so a token the Rust side does not know is a
/// warning at runtime, not a decode failure (`style::resolve_color`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum ColorProp {
    Token(ColorToken),
    Hex(#[ts(type = "`#${string}`")] String),
}

/// Which axes a container scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Scroll {
    Y,
    X,
    Xy,
}

/// The pointer cursor over an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Cursor {
    Default,
    Pointer,
    Text,
    Grab,
    Grabbing,
    NotAllowed,
    Move,
}

/// Typed layout and paint props, named as rune-luau's `@rune/ui` names them (section 4.4).
///
/// Colors are a [`ColorToken`] (`"text"`, `"muted"`, `"accent"`, `"card"`, any `Palette`
/// field name) or `"#rrggbb"` / `"#rrggbbaa"`; radii, shadows and fonts take Kit tokens too, so
/// a theme restyles a TS UI with no TS change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Style {
    // Size
    pub w: Option<Size>,
    pub h: Option<Size>,
    pub min_w: Option<f32>,
    pub max_w: Option<f32>,
    pub min_h: Option<f32>,
    pub max_h: Option<f32>,
    pub grow: Option<f32>,
    /// Lets the element shrink below its content size along the parent's main axis.
    pub shrink: Option<bool>,
    /// Width over height.
    pub aspect: Option<f32>,
    // Spacing and layout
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
    /// Container: `true` wraps a row's children onto further lines. Text: `"word"` (the default),
    /// `"anywhere"` or `"none"`.
    pub wrap: Option<Wrap>,
    /// Makes a container a scroll viewport along these axes.
    pub scroll: Option<Scroll>,
    /// With `scroll`: keep following the end as content grows (a log, a chat).
    pub stick_bottom: Option<bool>,
    // Paint
    #[ts(as = "Option<ColorProp>")]
    pub fill: Option<String>,
    pub radius: Option<Radius>,
    /// Border width in points; the color is `borderColor`, else Kit's `border_base`.
    pub border: Option<f32>,
    #[ts(as = "Option<ColorProp>")]
    pub border_color: Option<String>,
    pub shadow: Option<Elevation>,
    pub opacity: Option<f32>,
    /// Clips children to the element's (rounded) box.
    pub clip: Option<bool>,
    pub press_scale: Option<f32>,
    pub cursor: Option<Cursor>,
    // Accessibility
    /// Accessibility label.
    pub label: Option<String>,
    /// ARIA-style role (`"button"`, `"heading"`, `"list"`, `"status"`, …).
    pub role: Option<String>,
    /// Hover help (a tooltip).
    pub help: Option<String>,
    // Text
    pub font: Option<Font>,
    pub size: Option<f32>,
    pub weight: Option<Weight>,
    #[ts(as = "Option<ColorProp>")]
    pub color: Option<String>,
    /// Clamps wrapped text to this many lines, ending the last with an ellipsis.
    pub lines: Option<u32>,
    pub text_align: Option<TextAlign>,
    /// One line, cut with an ellipsis (turns wrapping off).
    pub truncate: Option<bool>,
    /// Lets the user select and copy the text.
    pub selectable: Option<bool>,
    // Motion (section 4.7), with rune-luau's strings
    /// How the node arrives: `"fade"`, `"scale:0.9"`, `"slide-up:24"`, `"blur"`,
    /// `"spring:<secs>[:<bounce>]"`, combined with spaces; `"none"` alone shows it at once.
    pub enter: Option<String>,
    /// How the node leaves, in the same words as `enter`.
    pub exit: Option<String>,
    /// Layout motion. An animated commit already springs every node to its new frame; `true`
    /// also springs the horizontal layout of a row's contents (`El::animate_layout`), `false`
    /// lands this node's frame at once (`El::frame_motion(Anim::INSTANT)`).
    pub layout: Option<bool>,
    /// Shared-element motion: when a node with this id leaves in the same commit another one
    /// with it mounts, the new one flies from where the old one was (`El::matched`).
    pub matched: Option<String>,
}
