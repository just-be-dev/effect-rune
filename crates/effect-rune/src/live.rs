//! `Live` values the JS thread drives (docs/DESIGN.md section 4.7).
//!
//! The script sets a `Live` by name (`RuneLive.set`), straight from the `effect-js` thread and
//! between frames: no commit, no `update`, no view rerun. Rune's `Live` is thread-safe and wakes
//! the window itself; the next frame samples it. A record binds a node's property to the same
//! name (`NodeRecord::live`), and the [`EffectView`](crate::EffectView) binds the `Live` it finds
//! in the shared [`Lives`] table with `El::live_*`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use rune::{El, Live};

use crate::motion::spring;
use crate::protocol::{LiveBinding, LiveProp};

/// One `Live` value, by what it holds.
#[derive(Clone)]
pub enum LiveSlot {
    /// Opacity, scale, rotation, blur.
    Number(Live<f32>),
    /// An offset `[x, y]` in points.
    Point(Live<[f32; 2]>),
}

impl LiveSlot {
    pub fn kind(&self) -> &'static str {
        match self {
            LiveSlot::Number(_) => "number",
            LiveSlot::Point(_) => "point",
        }
    }

    /// The slot a binding of `prop` makes when the script has not set its name yet: the
    /// property's resting value.
    fn resting(prop: LiveProp) -> LiveSlot {
        match prop {
            LiveProp::Opacity | LiveProp::Scale => LiveSlot::Number(Live::new(1.0)),
            LiveProp::Rotation | LiveProp::Blur => LiveSlot::Number(Live::new(0.0)),
            LiveProp::Offset => LiveSlot::Point(Live::new([0.0, 0.0])),
        }
    }
}

/// The `Live` values of one runtime by name, shared by its JS thread (which sets them) and its
/// view (which binds them). `Clone + Send + Sync`.
#[derive(Clone, Default)]
pub struct Lives(Arc<Mutex<HashMap<String, LiveSlot>>>);

impl Lives {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the number `name`, making it if needed. `Err` when `name` holds a point.
    pub fn set_number(&self, name: &str, v: f32) -> Result<(), String> {
        let mut t = self.lock();
        match t.get(name) {
            Some(LiveSlot::Number(l)) => {
                l.set(v);
                Ok(())
            }
            Some(other) => Err(mismatch(name, other, "number")),
            None => {
                t.insert(name.to_owned(), LiveSlot::Number(Live::new(v)));
                Ok(())
            }
        }
    }

    /// Sets the point `name`, making it if needed. `Err` when `name` holds a number.
    pub fn set_point(&self, name: &str, v: [f32; 2]) -> Result<(), String> {
        let mut t = self.lock();
        match t.get(name) {
            Some(LiveSlot::Point(l)) => {
                l.set(v);
                Ok(())
            }
            Some(other) => Err(mismatch(name, other, "point")),
            None => {
                t.insert(name.to_owned(), LiveSlot::Point(Live::new(v)));
                Ok(())
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<LiveSlot> {
        self.lock().get(name).cloned()
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, LiveSlot>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Binds each of `bindings` on `el`, making the names not set yet at their resting value. A
    /// binding whose name holds the wrong kind for its property is logged and left out.
    pub(crate) fn bind(&self, mut el: El, bindings: &[LiveBinding]) -> El {
        if bindings.is_empty() {
            return el;
        }
        let mut table = self.lock();
        for b in bindings {
            let slot = table
                .entry(b.live.clone())
                .or_insert_with(|| LiveSlot::resting(b.prop));
            let smooth = b.smooth.and_then(|s| spring(s.duration, s.bounce));
            macro_rules! bound {
                ($live:expr) => {
                    match smooth {
                        Some(s) => $live.smooth(s),
                        None => $live.into(),
                    }
                };
            }
            el = match (b.prop, &*slot) {
                (LiveProp::Opacity, LiveSlot::Number(l)) => el.live_opacity(bound!(l)),
                (LiveProp::Scale, LiveSlot::Number(l)) => el.live_scale(bound!(l)),
                (LiveProp::Rotation, LiveSlot::Number(l)) => el.live_rotation(bound!(l)),
                (LiveProp::Blur, LiveSlot::Number(l)) => el.live_blur(bound!(l)),
                (LiveProp::Offset, LiveSlot::Point(l)) => el.live_offset(bound!(l)),
                (prop, slot) => {
                    eprintln!(
                        "effect-rune: Live {:?} holds a {}, which {prop:?} does not take",
                        b.live,
                        slot.kind()
                    );
                    el
                }
            };
        }
        el
    }
}

impl std::fmt::Debug for LiveSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LiveSlot::Number(l) => write!(f, "Number({})", l.get()),
            LiveSlot::Point(l) => write!(f, "Point({:?})", l.get()),
        }
    }
}

fn mismatch(name: &str, slot: &LiveSlot, wanted: &str) -> String {
    format!("Live {name:?} holds a {}, not a {wanted}", slot.kind())
}

impl std::fmt::Debug for Lives {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Lives({})", self.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_their_kind() {
        let lives = Lives::new();
        lives.set_number("progress", 0.5).unwrap();
        lives.set_point("shake", [2.0, 0.0]).unwrap();
        assert!(lives.set_point("progress", [0.0, 0.0]).is_err());
        assert!(lives.set_number("shake", 1.0).is_err());
        match lives.get("progress") {
            Some(LiveSlot::Number(l)) => assert_eq!(l.get(), 0.5),
            other => panic!("{other:?}"),
        }
    }
}
