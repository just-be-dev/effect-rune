//! Hosts an effect-rune app in a native iOS view (M6).
//!
//! Rune has no iOS window host: an iOS app embeds Rune with [`rune::embed::LayerHost`], which draws
//! a `Runtime` onto a `CAMetalLayer` the app owns and steps one frame each time the app asks (from
//! a `CADisplayLink`). This crate puts an effect-rune app on top of it:
//!
//! - [`Embedded`] owns the `LayerHost`, the `effect-js` thread running the bundle, and the channel
//!   between them. The script's commits are posted from the JS thread and applied at the start of
//!   the next frame on the main thread, as `AppHandle::update` does on desktop.
//! - [`IosApp`] is what an app crate describes: its `AppSpec`, its bundle, and where its
//!   `EffectView` lives in the state.
//! - [`export!`] writes the one per-app C symbol (`effect_rune_app_new`); the rest of the C ABI is
//!   in [`ffi`] and declared in `include/effect_rune.h`. `swift/EffectRuneView.swift` is the UIKit
//!   view that calls it: display link, touches, resize, safe area, appearance, accessibility.
//!
//! An app crate builds as a `staticlib` for `aarch64-apple-ios` / `aarch64-apple-ios-sim` and is
//! linked into the Xcode app with the header and the Swift view (see `examples/counter-ios`). The
//! crate is empty on other platforms; on macOS it builds and its tests run on a window-less layer.
#![cfg(target_vendor = "apple")]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use effect_rune::{EffectView, Outbound, Status};
use effect_rune_js::{EffectRuntime, Options, Script};
use rune::embed::{EmbedFrame, LayerHost};
use rune::{AppSpec, TouchPhase, Waker};

pub mod ffi;

/// An effect-rune app as an iOS host starts it.
pub struct IosApp<S: 'static> {
    /// The view, and `size` as the viewport until the view is laid out (`init` is not called:
    /// `state` is the initial state).
    pub spec: AppSpec<S>,
    pub state: S,
    pub script: Script,
    pub options: Options,
    pub lens: fn(&mut S) -> &mut EffectView<S>,
}

/// One effect-rune app drawn on a `CAMetalLayer`: Rune's [`LayerHost`] plus the `effect-js`
/// thread. Everything here runs on the main thread except the script.
pub struct Embedded<S: 'static> {
    host: LayerHost<S>,
    /// Each message with when the `effect-js` thread sent it.
    rx: mpsc::Receiver<(Instant, Outbound)>,
    js: Option<EffectRuntime>,
    lens: fn(&mut S) -> &mut EffectView<S>,
    started: Instant,
    first_commit: Option<Duration>,
    first_frame: Option<Duration>,
}

impl<S: 'static> Embedded<S> {
    /// Attaches `app` to `layer`, starts its script and returns at once: the first commit arrives
    /// in a later [`frame`](Self::frame). `wake` is called (from any thread) when a frame is
    /// needed: the script committed, or a Rune timer fired.
    ///
    /// # Safety
    /// `layer` is a valid `CAMetalLayer *` that outlives this value, and this is called on the
    /// main thread (as every other method is).
    #[allow(unsafe_code)]
    pub unsafe fn attach(
        layer: *mut std::ffi::c_void,
        app: IosApp<S>,
        viewport: (f32, f32),
        scale: f32,
        dark: bool,
        wake: Waker,
    ) -> Result<Self, String> {
        let IosApp {
            spec,
            mut state,
            script,
            options,
            lens,
        } = app;
        let started = Instant::now();
        let (tx, rx) = mpsc::channel();
        let w = wake.clone();
        let js = EffectRuntime::start(script, options, move |m| {
            // A closed channel means the host is gone; nothing is left to draw.
            if tx.send((Instant::now(), m)).is_ok() {
                w();
            }
        });
        lens(&mut state).connect(js.events());
        lens(&mut state).connect_lives(js.lives());
        // SAFETY: the caller upholds `attach`'s contract, which is `from_core_animation_layer`'s.
        let host = unsafe {
            LayerHost::from_core_animation_layer(layer, &spec, state, viewport, scale, dark, wake)
        }?;
        Ok(Embedded {
            host,
            rx,
            js: Some(js),
            lens,
            started,
            first_commit: None,
            first_frame: None,
        })
    }

    /// Applies what the script sent, then steps and presents one frame.
    pub fn frame(&mut self) -> EmbedFrame {
        self.pump();
        let f = self.host.frame();
        if f.drew && self.first_frame.is_none() && self.first_commit.is_some() {
            self.first_frame = Some(self.started.elapsed());
        }
        f
    }

    /// Applies everything the `effect-js` thread has sent; true when something arrived.
    pub fn pump(&mut self) -> bool {
        let mut any = false;
        while let Ok((sent, m)) = self.rx.try_recv() {
            any = true;
            let lens = self.lens;
            self.host
                .runtime_mut()
                .update(move |s, tx| lens(s).receive(m, tx));
            if self.first_commit.is_none() && *self.status() == Status::Running {
                self.first_commit = Some(sent - self.started);
            }
        }
        any
    }

    pub fn status(&mut self) -> &Status {
        (self.lens)(&mut self.host.runtime_mut().state).status()
    }

    /// One touch, in view points; `time` in seconds on any steady clock (`UITouch.timestamp`).
    pub fn touch(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32, time: f64) {
        self.host.runtime_mut().touch(id, phase, x, y, time);
    }

    pub fn resize(&mut self, viewport: (f32, f32), scale: f32) {
        self.host.resize(viewport, scale);
    }

    /// `[top, right, bottom, left]` in points.
    pub fn set_safe_area(&mut self, insets: [f32; 4]) {
        self.host.runtime_mut().set_safe_area(insets);
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.host.runtime_mut().set_system_dark(dark);
    }

    /// Stops drawing while the app is in the background (Metal refuses drawables there).
    pub fn detach_surface(&mut self) {
        self.host.detach_surface();
    }

    pub fn runtime(&self) -> &rune::Runtime<S> {
        self.host.runtime()
    }

    /// From [`attach`](Self::attach) to the script's first commit (when the `effect-js` thread
    /// sent it), and to the first frame drawn with it (which waits for the next display-link
    /// tick).
    pub fn startup(&self) -> (Option<Duration>, Option<Duration>) {
        (self.first_commit, self.first_frame)
    }

    /// The keyed elements on screen, for the shell's accessibility elements (VoiceOver, UI tests):
    /// a JSON array of `{key, role, label, text, rect: [x, y, w, h]}` in view points. A keyed
    /// element without text of its own gets its descendants' text joined.
    pub fn elements_json(&self) -> String {
        let all = self.host.runtime().elements();
        let live: Vec<_> = all.iter().filter(|e| !e.exiting).collect();
        let out: Vec<_> = live
            .iter()
            .filter_map(|e| {
                let key = e.key.as_deref()?;
                let text = e.text.clone().unwrap_or_else(|| {
                    let prefix = format!("{}/", e.path);
                    live.iter()
                        .filter(|d| d.path.starts_with(&prefix))
                        .filter_map(|d| d.text.as_deref())
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                Some(serde_json::json!({
                    "key": key,
                    "role": e.role,
                    "label": e.label,
                    "text": text,
                    "rect": e.rect,
                }))
            })
            .collect();
        serde_json::Value::Array(out).to_string()
    }

    /// Closes the script's scope (its finalizers run) and joins the `effect-js` thread.
    pub fn shutdown(&mut self) {
        if let Some(js) = self.js.take() {
            js.shutdown();
        }
        self.pump();
    }
}

impl<S: 'static> Drop for Embedded<S> {
    fn drop(&mut self) {
        self.shutdown();
    }
}
