//! A headless harness for an app's whole stack: the real bundle on the real `effect-js` thread, a
//! headless Rune runtime, real pointer and key input, and the element tree read back. Enable the
//! `testing` feature in `[dev-dependencies]`.
//!
//! A headless runtime has no `AppHandle` event loop, so the harness is the transport: the
//! runtime's sink posts into a channel, and [`pump`](Harness::pump) applies what arrived with
//! `Runtime::update`, as `AppHandle::update` would on the UI thread.
//!
//! ```ignore
//! let mut h = Harness::start(counter::script(), State::new(), view, |s| &mut s.fx);
//! h.press("increment");
//! h.until("count 1", |h| h.text_of("count") == "1");
//! ```

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use effect_rune::{EffectView, Outbound, Status};
use rune::{Chord, ChordKey, ChordMod, Cx, El, ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

use crate::{EffectRuntime, Level, Options, Script};

/// How long [`Harness::until`] waits before failing.
pub const TIMEOUT: Duration = Duration::from_secs(5);

pub struct Harness<S: 'static> {
    pub rt: Runtime<S>,
    rx: mpsc::Receiver<Outbound>,
    js: Option<EffectRuntime>,
    lens: fn(&mut S) -> &mut EffectView<S>,
    logs: Arc<Mutex<Vec<(Level, String)>>>,
    /// `media::epoch` at the last pump: pictures that landed since rebuild the view.
    media: u64,
}

impl<S: 'static> Harness<S> {
    /// Starts `script` for the view `lens` finds in `state`, in a 520×420 window, and waits for
    /// the first commit.
    pub fn start(
        script: Script,
        state: S,
        view: fn(&S, &mut Cx<S>) -> El,
        lens: fn(&mut S) -> &mut EffectView<S>,
    ) -> Self {
        Self::start_with(
            script,
            Options::default(),
            state,
            view,
            lens,
            (520.0, 420.0),
        )
    }

    /// [`start`](Self::start) with options and a window size. `options.log` still gets every
    /// `console` line; [`logs`](Self::logs) keeps a copy.
    pub fn start_with(
        script: Script,
        options: Options,
        mut state: S,
        view: fn(&S, &mut Cx<S>) -> El,
        lens: fn(&mut S) -> &mut EffectView<S>,
        size: (f32, f32),
    ) -> Self {
        let logs: Arc<Mutex<Vec<(Level, String)>>> = Arc::default();
        let (js, rx) = spawn(script, options, &logs);
        lens(&mut state).connect(js.events());
        lens(&mut state).connect_lives(js.lives());
        let rt = Runtime::new(state, view, size, Env::new(true, 1.0));
        let mut h = Harness {
            rt,
            rx,
            js: Some(js),
            lens,
            logs,
            media: effect_rune::media::epoch(),
        };
        h.until("the first commit", |h| *h.status() == Status::Running);
        h
    }

    pub fn status(&mut self) -> &Status {
        (self.lens)(&mut self.rt.state).status()
    }

    /// The `seq` of the last commit applied.
    pub fn last_seq(&mut self) -> u64 {
        (self.lens)(&mut self.rt.state).last_seq()
    }

    /// Every element's key and path, for finding what to press in a test being written.
    pub fn keys(&self) -> Vec<String> {
        self.rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key.map(|k| format!("{k} @ {}", e.path)))
            .collect()
    }

    /// Applies everything the JS thread has sent, rebuilds for pictures that landed (what the
    /// app's media waker does), then lays out a frame.
    pub fn pump(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            let lens = self.lens;
            self.rt.update(move |s, tx| lens(s).receive(m, tx));
        }
        let epoch = effect_rune::media::epoch();
        if epoch != self.media {
            self.media = epoch;
            self.rt.update(|_, _| {});
        }
        self.rt.frame(0.016);
    }

    /// Pumps until `done`, failing after [`TIMEOUT`] or when the script fails.
    pub fn until(&mut self, what: &str, done: impl Fn(&mut Self) -> bool) {
        self.until_within(what, TIMEOUT, done);
    }

    /// [`Harness::until`] with its own deadline, for waits on slow outside work (a type
    /// check, a bundle) that a loaded machine can stretch past [`TIMEOUT`].
    pub fn until_within(
        &mut self,
        what: &str,
        timeout: Duration,
        done: impl Fn(&mut Self) -> bool,
    ) {
        let deadline = Instant::now() + timeout;
        loop {
            self.pump();
            if done(self) {
                return;
            }
            if let Status::Failed(e) = self.status() {
                panic!("the script failed while waiting for {what}: {e}");
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; texts: {:?}; logs: {:?}",
                self.texts(),
                self.logs()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Pumps for `d`, for asserting that something does not happen.
    pub fn settle(&mut self, d: Duration) {
        let end = Instant::now() + d;
        while Instant::now() < end {
            self.pump();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Lays out `n` frames `dt` seconds apart without pumping: animations advance, replies wait.
    pub fn frames(&mut self, n: usize, dt: f64) {
        for _ in 0..n {
            self.rt.frame(dt);
        }
    }

    /// The element keyed `key` (not one leaving), with its painted opacity, scale, blur, rect.
    pub fn element(&self, key: &str) -> Option<ElementInfo> {
        self.rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
    }

    /// Whether an element keyed `key` is still drawn while it leaves (an exit transition).
    pub fn exiting(&self, key: &str) -> bool {
        self.rt
            .elements()
            .iter()
            .any(|e| e.exiting && e.key.as_deref() == Some(key))
    }

    /// Scrolls the wheel by `dy` points (negative scrolls down) over the element keyed `key`.
    pub fn wheel(&mut self, key: &str, dy: f32) {
        let (x, y) = self
            .rt
            .find(key)
            .unwrap_or_else(|| panic!("no element {key:?}; texts: {:?}", self.texts()));
        self.rt.set_wheel_glide(false);
        self.rt.wheel(x, y, dy);
        self.rt.frame(0.016);
    }

    /// Every text shown, in tree order.
    pub fn texts(&self) -> Vec<String> {
        self.rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.text)
            .collect()
    }

    pub fn has_text(&self, t: &str) -> bool {
        self.texts().iter().any(|x| x == t)
    }

    /// Whether some text shown contains `t`.
    pub fn shows(&self, t: &str) -> bool {
        self.texts().iter().any(|x| x.contains(t))
    }

    /// The text the element keyed `key` shows: its own, or its descendants' joined.
    pub fn text_of(&self, key: &str) -> String {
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

    /// Whether the element keyed `key`, or one inside it, has keyboard focus.
    pub fn focus_within(&self, key: &str) -> bool {
        let all = self.rt.elements();
        let Some(el) = all
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        else {
            return false;
        };
        let prefix = format!("{}/", el.path);
        all.iter()
            .any(|e| e.focused && (e.path == el.path || e.path.starts_with(&prefix)))
    }

    /// The window rect `[x, y, w, h]` of the element keyed `key`.
    pub fn rect_of(&self, key: &str) -> Option<[f32; 4]> {
        self.rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    }

    /// Presses and releases the pointer on the element keyed `key`.
    pub fn press(&mut self, key: &str) {
        let (x, y) = self
            .rt
            .find(key)
            .unwrap_or_else(|| panic!("no element {key:?}; texts: {:?}", self.texts()));
        self.rt.pointer_down(x, y);
        self.rt.frame(0.016);
        self.rt.pointer_up(x, y);
        self.rt.frame(0.016);
    }

    /// Types `text` into whatever has focus, one key per character, a frame apart, without
    /// pumping: replies from JS wait, so they arrive late and in a batch.
    pub fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.rt.key(KeyEvent::from(Key::Text(ch.to_string())));
            self.rt.frame(0.016);
        }
    }

    pub fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent::from(key));
        self.rt.frame(0.016);
    }

    /// Presses the chord `spec` ("mod+shift+f", "f5", "escape") as this platform's keyboard
    /// reports it: `mod` is ⌘ on macOS and Ctrl elsewhere.
    pub fn chord(&mut self, spec: &str) {
        let ev = chord_event(spec);
        self.rt.key(ev);
        self.rt.frame(0.016);
    }

    /// The text a text input node holds, by the node's key.
    pub fn field(&mut self, key: &str) -> Option<String> {
        let view = (self.lens)(&mut self.rt.state);
        let id = view.node_by_key(key)?;
        view.input(id).map(|(e, _)| e.text.clone())
    }

    /// Every `console` line so far.
    pub fn logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .unwrap()
            .iter()
            .map(|(_, m)| m.clone())
            .collect()
    }

    /// Pumps until a `console` line equal to `line` was logged.
    pub fn until_logged(&mut self, line: &str) {
        self.until(&format!("the log line {line:?}"), |h| {
            h.logs().iter().any(|l| l == line)
        });
    }

    /// Hot reloads `app` into the running script ([`Reloader::hot`](crate::Reloader::hot)) and
    /// pumps what it committed.
    pub fn reload(&mut self, app: Script) -> Result<bool, String> {
        let r = self.js.as_ref().expect("running").reloader().hot(app);
        self.pump();
        r
    }

    /// The running script's reloader, for code under test that reloads it from another thread.
    pub fn reloader(&self) -> crate::Reloader {
        self.js.as_ref().expect("running").reloader()
    }

    /// Restarts the script as a runner does when a change cannot hot swap: shuts the running one
    /// down, forgets the tree (`EffectView::reset`), starts `script` with `options` and waits
    /// for its first commit. What the old script committed meanwhile is dropped. State carries
    /// over only through `options.store`.
    pub fn restart(&mut self, script: Script, options: Options) {
        if let Some(js) = self.js.take() {
            js.shutdown();
        }
        let (js, rx) = spawn(script, options, &self.logs);
        self.rx = rx;
        let lens = self.lens;
        let (events, lives) = (js.events(), js.lives());
        self.rt.update(move |s, _| {
            let view = lens(s);
            view.reset();
            view.connect(events);
            view.connect_lives(lives);
        });
        self.js = Some(js);
        self.until("the first commit after the restart", |h| {
            *h.status() == Status::Running
        });
    }

    /// Closes the script's scope as the app's quit does, waits for its finalizers, and joins the
    /// thread. What the finalizers logged is in [`logs`](Self::logs) after this returns.
    pub fn shutdown(&mut self) {
        if let Some(js) = self.js.take() {
            js.shutdown();
        }
        self.pump();
    }
}

impl<S: 'static> Drop for Harness<S> {
    fn drop(&mut self) {
        if let Some(js) = self.js.take() {
            js.shutdown();
        }
    }
}

/// Starts `script` with a channel as its transport, keeping a copy of its `console` lines in
/// `logs` besides `options.log`.
fn spawn(
    script: Script,
    mut options: Options,
    logs: &Arc<Mutex<Vec<(Level, String)>>>,
) -> (EffectRuntime, mpsc::Receiver<Outbound>) {
    let (keep, next) = (logs.clone(), options.log.clone());
    options.log = Arc::new(move |level, msg| {
        keep.lock().unwrap().push((level, msg.to_owned()));
        next(level, msg);
    });
    let (tx, rx) = mpsc::channel();
    let js = EffectRuntime::start(script, options, move |m| {
        let _ = tx.send(m);
    });
    (js, rx)
}

/// The `KeyEvent` this platform's keyboard sends for the chord `spec`: a character with ⌘/Ctrl,
/// ⌥ or Super held arrives as `Key::Command`, a shifted one as its uppercase `Key::Text`.
pub fn chord_event(spec: &str) -> KeyEvent {
    let chord = Chord::parse(spec).unwrap_or_else(|e| panic!("chord {spec:?}: {e}"));
    let mac = cfg!(target_os = "macos");
    let (primary, ctrl, super_) = (
        chord.has(ChordMod::Primary),
        chord.has(ChordMod::Ctrl),
        chord.has(ChordMod::Super),
    );
    let mods = Mods {
        shift: chord.has(ChordMod::Shift),
        alt: chord.has(ChordMod::Alt),
        cmd: primary || if mac { super_ } else { ctrl },
        ctrl: ctrl || (!mac && primary),
        logo: super_ || (mac && primary),
    };
    let key = match chord.key() {
        ChordKey::Char(c) if mods.cmd || mods.ctrl || mods.alt || mods.logo => Key::Command(c),
        ChordKey::Char(c) if mods.shift => Key::Text(c.to_uppercase().collect()),
        ChordKey::Char(c) => Key::Text(c.to_string()),
        ChordKey::Enter => Key::Enter,
        ChordKey::Tab => Key::Tab,
        ChordKey::Escape => Key::Escape,
        ChordKey::Backspace => Key::Backspace,
        ChordKey::Delete => Key::Delete,
        ChordKey::Insert => Key::Insert,
        ChordKey::Home => Key::Home,
        ChordKey::End => Key::End,
        ChordKey::PageUp => Key::PageUp,
        ChordKey::PageDown => Key::PageDown,
        ChordKey::Left => Key::Left,
        ChordKey::Right => Key::Right,
        ChordKey::Up => Key::Up,
        ChordKey::Down => Key::Down,
        ChordKey::Function(n) => Key::Function(n),
        other => panic!("chord {spec:?}: no test key for {other:?}"),
    };
    KeyEvent { key, mods }
}

#[cfg(test)]
mod tests {
    use rune::Keybind;

    use super::chord_event;

    #[test]
    fn chord_events_match_their_chords() {
        for spec in [
            "mod+f",
            "mod+shift+f",
            "mod+alt+m",
            "mod+r",
            "f5",
            "escape",
            "shift+tab",
            "ctrl+tab",
        ] {
            assert!(Keybind::new(spec).matches(&chord_event(spec)), "{spec}");
        }
        assert!(!Keybind::new("mod+f").matches(&chord_event("mod+shift+f")));
    }
}
