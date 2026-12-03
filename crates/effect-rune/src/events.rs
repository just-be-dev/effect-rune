//! Input going back to JS: [`EventSender`] (one per runtime) and [`Emit`] (one per node).

use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rune::Tx;
use serde::Serialize;

use crate::HOLD_FRAME;
use crate::protocol::{Event, EventId, NodeId};

/// Queues [`Event`]s for the JS thread. `Clone + Send`; sending never blocks.
#[derive(Clone)]
pub struct EventSender {
    send: Arc<dyn Fn(Event) + Send + Sync>,
    next: Arc<AtomicU32>,
}

impl EventSender {
    /// A sender that hands each event to `send` (the runtime's inbox, or a test's `Vec`).
    pub fn new(send: impl Fn(Event) + Send + Sync + 'static) -> Self {
        EventSender {
            send: Arc::new(send),
            next: Arc::new(AtomicU32::new(1)),
        }
    }

    /// Numbers and sends one event; returns its id.
    pub fn send(&self, node: NodeId, name: &str, payload: serde_json::Value) -> EventId {
        self.send_rev(node, name, payload, 0)
    }

    /// [`send`](Self::send) for an edit of a controlled input, carrying its revision.
    pub fn send_rev(
        &self,
        node: NodeId,
        name: &str,
        payload: serde_json::Value,
        rev: u32,
    ) -> EventId {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        (self.send)(Event {
            id,
            node,
            name: name.to_owned(),
            payload,
            rev,
        });
        id
    }
}

impl std::fmt::Debug for EventSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EventSender")
    }
}

/// A node's way to send its events to JS, given to a [`Registration`](crate::Registration)'s
/// builder. `Clone + Send`. Events JS does not listen to (no `.on(name, ..)` on the node) are
/// dropped here, without waking the JS thread or holding a frame.
pub struct Emit<E = ()> {
    node: NodeId,
    key: Arc<str>,
    on: Arc<[String]>,
    sender: Option<EventSender>,
    _event: PhantomData<fn(E)>,
}

impl<E> Clone for Emit<E> {
    fn clone(&self) -> Self {
        Emit {
            node: self.node,
            key: self.key.clone(),
            on: self.on.clone(),
            sender: self.sender.clone(),
            _event: PhantomData,
        }
    }
}

impl<E: Serialize> Emit<E> {
    pub(crate) fn new(
        node: NodeId,
        key: Arc<str>,
        on: Arc<[String]>,
        sender: Option<EventSender>,
    ) -> Self {
        Emit {
            node,
            key,
            on,
            sender,
            _event: PhantomData,
        }
    }

    /// The node's Rune key: the author's key, else `fx{surface}:{id}`. Controls that need a
    /// key of their own (Kit's slider) take this one.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The same node's `Emit` for events of another payload type, for a view that sends
    /// several kinds (`kit.textArea`'s unit `submit` and its `paste`).
    pub fn cast<F: Serialize>(&self) -> Emit<F> {
        Emit::new(
            self.node,
            self.key.clone(),
            self.on.clone(),
            self.sender.clone(),
        )
    }

    /// Whether JS listens to `name` on this node.
    pub fn listens(&self, name: &str) -> bool {
        self.sender.is_some() && self.on.iter().any(|n| n == name)
    }

    /// Sends `ev` as the registration's `"event"`.
    pub fn send(&self, ev: E) {
        self.send_as("event", ev);
    }

    /// Sends `ev` under `name` (`"press"`, `"change"`, …).
    pub fn send_as(&self, name: &str, ev: E) -> Option<EventId> {
        if !self.listens(name) {
            return None;
        }
        let payload = match serde_json::to_value(ev) {
            Ok(v) => v,
            Err(e) => {
                eprintln!(
                    "effect-rune: event {name} on node {} did not serialize: {e}",
                    self.node
                );
                return None;
            }
        };
        self.sender
            .as_ref()
            .map(|s| s.send(self.node, name, payload))
    }

    /// [`send_as`](Self::send_as) from a handler, holding the next frame (`Tx::hold_frame`) so
    /// the press and the JS reply paint together. Built-in controls use this.
    pub fn send_tx(&self, name: &str, ev: E, tx: &mut Tx) {
        if self.send_as(name, ev).is_some() {
            tx.hold_frame(HOLD_FRAME);
        }
    }
}
