//! [`LiveStore`] (experimental): snapshots a script keeps in the host, so they outlive the
//! script. docs/DESIGN.md section 8.
//!
//! The QuickJS runtime is disposable: a restart (a new bundle, a change that cannot hot swap)
//! drops it with everything it held. A `LiveStore` belongs to whoever starts runtimes (the
//! runner keeps one for the life of the window) and is handed to each one through
//! [`Options::store`](crate::Options::store), so the next runtime reads what the last one wrote.
//!
//! Slots are JSON text by key. The script reads and writes them synchronously
//! (`__rune.store`), because a component's `init` is synchronous; `LiveStore.persist` in
//! `@just-be/effect-rune` is the TS side.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// JSON snapshots by key, shared by every runtime it is handed to. Cheap to clone.
#[derive(Clone, Default)]
pub struct LiveStore {
    slots: Arc<Mutex<BTreeMap<String, String>>>,
}

impl LiveStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn slots(&self) -> MutexGuard<'_, BTreeMap<String, String>> {
        // A panic while holding the lock leaves the map whole: every write is one insert.
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The JSON text under `key`.
    pub fn get(&self, key: &str) -> Option<String> {
        self.slots().get(key).cloned()
    }

    /// The value under `key`, parsed. `None` when there is none or it is not JSON.
    pub fn get_json(&self, key: &str) -> Option<serde_json::Value> {
        serde_json::from_str(&self.get(key)?).ok()
    }

    /// Replaces the JSON text under `key`.
    pub fn set(&self, key: impl Into<String>, json: impl Into<String>) {
        self.slots().insert(key.into(), json.into());
    }

    pub fn remove(&self, key: &str) -> Option<String> {
        self.slots().remove(key)
    }

    /// Every key, sorted.
    pub fn keys(&self) -> Vec<String> {
        self.slots().keys().cloned().collect()
    }

    /// Forgets every slot.
    pub fn clear(&self) {
        self.slots().clear();
    }
}

impl std::fmt::Debug for LiveStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveStore")
            .field("keys", &self.keys())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_slots() {
        let a = LiveStore::new();
        let b = a.clone();
        a.set("counter", r#"{"count":3}"#);
        assert_eq!(b.get("counter").as_deref(), Some(r#"{"count":3}"#));
        assert_eq!(
            b.get_json("counter"),
            Some(serde_json::json!({ "count": 3 }))
        );
        assert_eq!(b.keys(), vec!["counter".to_owned()]);
        assert_eq!(b.remove("counter").as_deref(), Some(r#"{"count":3}"#));
        assert_eq!(a.get("counter"), None);
    }

    #[test]
    fn get_json_ignores_text_that_is_not_json() {
        let s = LiveStore::new();
        s.set("bad", "{");
        assert_eq!(s.get_json("bad"), None);
        assert_eq!(s.get("bad").as_deref(), Some("{"));
    }
}
