//! The whole stack without a window: the real bundle on the real `effect-js` thread, a headless
//! Rune runtime, pointer presses on Kit controls, and the element tree read back.
//!
//! A headless runtime has no `AppHandle` event loop, so the test is the transport: the runtime's
//! sink posts into a channel, and `pump` applies what arrived with `Runtime::update`, as
//! `AppHandle::update` would on the UI thread.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use counter::{State, view};
use effect_rune::{Outbound, Status};
use effect_rune_js::{EffectRuntime, Options};
use rune::{Env, Runtime};

struct Harness {
    rt: Runtime<State>,
    rx: mpsc::Receiver<Outbound>,
    js: Option<EffectRuntime>,
}

impl Harness {
    fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let js = EffectRuntime::start(counter::script(), Options::default(), move |m| {
            let _ = tx.send(m);
        });
        let mut state = State::new();
        state.fx.connect(js.events());
        let rt = Runtime::new(state, view, (520.0, 420.0), Env::new(true, 1.0));
        let mut h = Harness {
            rt,
            rx,
            js: Some(js),
        };
        h.until("the first commit", |h| {
            *h.rt.state.fx.status() == Status::Running
        });
        h
    }

    /// Applies everything the JS thread has sent, then lays out a frame.
    fn pump(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            self.rt.update(move |s, tx| s.fx.receive(m, tx));
        }
        self.rt.frame(0.016);
    }

    /// Pumps until `done`, failing after a few seconds.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.pump();
            if done(self) {
                return;
            }
            if let Status::Failed(e) = self.rt.state.fx.status() {
                panic!("the script failed while waiting for {what}: {e}");
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; texts: {:?}",
                self.texts()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn texts(&self) -> Vec<String> {
        self.rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.text)
            .collect()
    }

    /// The text the element keyed `key` shows: its own, or its descendants' joined.
    fn text_of(&self, key: &str) -> String {
        let all = self.rt.elements();
        let Some(el) = all
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        else {
            return String::new();
        };
        if let Some(t) = &el.text {
            return t.clone();
        }
        let prefix = format!("{}/", el.path);
        all.iter()
            .filter(|e| !e.exiting && e.path.starts_with(&prefix))
            .filter_map(|e| e.text.clone())
            .collect()
    }

    fn count(&self) -> String {
        self.text_of("count")
    }

    fn has_text(&self, t: &str) -> bool {
        self.texts().iter().any(|x| x == t)
    }

    fn press(&mut self, key: &str) {
        let (x, y) = self
            .rt
            .find(key)
            .unwrap_or_else(|| panic!("no element {key:?}; texts: {:?}", self.texts()));
        self.rt.pointer_down(x, y);
        self.rt.frame(0.016);
        self.rt.pointer_up(x, y);
        self.rt.frame(0.016);
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(js) = self.js.take() {
            js.shutdown();
        }
    }
}

#[test]
fn the_bundle_mounts_and_shows_the_counter() {
    let h = Harness::start();
    assert_eq!(h.count(), "0", "{:?}", h.texts());
    assert!(h.has_text("Native Effect counter"), "{:?}", h.texts());
    assert!(h.has_text("+1"), "{:?}", h.texts());
    for key in ["count", "increment", "later", "reset", "down", "step"] {
        assert!(h.rt.find(key).is_some(), "no element {key:?}");
    }
}

#[test]
fn pressing_the_button_increments_the_count() {
    let mut h = Harness::start();
    h.press("increment");
    h.until("count 1", |h| h.count() == "1");
    h.press("increment");
    h.until("count 2", |h| h.count() == "2");
    h.press("reset");
    h.until("count 0", |h| h.count() == "0");
}

#[test]
fn the_toggle_round_trips_through_the_model() {
    let mut h = Harness::start();
    h.press("down");
    h.until("the button to count down", |h| h.has_text("−1"));
    h.press("increment");
    h.until("count -1", |h| h.count() == "-1");
}

#[test]
fn a_command_timer_fires_on_the_js_thread() {
    let mut h = Harness::start();
    let pressed = Instant::now();
    h.press("later");
    h.until("the waiting label", |h| h.has_text("Waiting…"));
    assert_eq!(h.count(), "0", "the sleep has not fired yet");
    h.until("count 1 after the sleep", |h| h.count() == "1");
    assert!(
        pressed.elapsed() >= Duration::from_millis(900),
        "fired early: {:?}",
        pressed.elapsed()
    );
    h.until("the label back", |h| h.has_text("Add in 1s"));
}
