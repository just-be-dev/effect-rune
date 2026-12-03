//! Render `effect/ui` components as Rune elements.
//!
//! The JS side (the `@just-be/effect-rune` adapter, run by `effect-rune-js` on its own thread)
//! sends [`Commit`]s of full node records. An [`EffectView`] in the app's state applies them on
//! the UI thread and builds `El`s from them in the view function, one `rune::memo` per node, so a
//! commit that changes one label rebuilds one path. Input goes back as [`Event`]s through an
//! [`EventSender`].
//!
//! This crate does not depend on QuickJS: anything that produces [`Outbound`] messages and
//! consumes [`Event`]s can drive an `EffectView`, which keeps it testable with a fake transport.

pub mod commands;
mod events;
pub mod kit;
mod live;
mod local;
pub mod media;
pub mod motion;
pub mod popover;
pub mod protocol;
pub mod ranges;
mod registry;
pub mod rich;
mod style;
pub mod utf16;
mod view;

pub use events::{Emit, EventSender};
pub use live::{LiveSlot, Lives};
pub use local::{PaneChange, PaneProps, PaneSide};
pub use protocol::{
    Commit, Event, EventId, Hello, Kind, LiveBinding, LiveProp, Motion, NodeId, NodeRecord,
    PROTOCOL_VERSION, Request, SpringSpec,
};
pub use registry::{Ctx, NodeState, Registration, Registry, TextState};
pub use style::{apply_style, resolve_color};
pub use view::{EffectView, MenuEntry, MenuSpec, Status, error_card};

/// What the JS side sends the UI thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Outbound {
    /// The handshake, before any commit.
    Hello(Hello),
    Commit(Commit),
    /// The script threw on start or the runtime died: the surface shows an error card.
    Failed(String),
}

/// How long an input handler holds the next frame for the JS reply (`Tx::hold_frame`). Rune
/// releases the hold as soon as the reply's `update` lands, so this is only the worst case.
pub const HOLD_FRAME: std::time::Duration = std::time::Duration::from_millis(32);
