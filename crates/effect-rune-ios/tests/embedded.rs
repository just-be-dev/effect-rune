//! The iOS host's path on macOS: the counter on a `LayerHost` over a window-less `CAMetalLayer`,
//! touches in, commits applied in `frame`, the keyed elements read back as the Swift shell reads
//! them. Skips (with a note) when the machine has no Metal device.
#![cfg(target_os = "macos")]
#![allow(unsafe_code)]

use std::ffi::{c_char, c_void};
use std::sync::Arc;
use std::time::{Duration, Instant};

use counter::State;
use effect_rune_ios::{Embedded, IosApp};
use effect_rune_js::Options;
use rune::{AppSpec, TouchPhase};

type Id = *mut c_void;

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_msgSend();
}

/// A new `CAMetalLayer`, in no window (leaked: it must outlive the host).
fn layer() -> Id {
    // SAFETY: `+[CAMetalLayer new]` takes no arguments and returns a retained layer.
    unsafe {
        let new: unsafe extern "C" fn(Id, Id) -> Id =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        new(
            objc_getClass(c"CAMetalLayer".as_ptr()),
            sel_registerName(c"new".as_ptr()),
        )
    }
}

fn app() -> IosApp<State> {
    IosApp {
        spec: AppSpec::new("counter", (390.0, 844.0), State::new, counter::view),
        state: State::new(),
        script: counter::script(),
        options: Options::default(),
        lens: |s| &mut s.fx,
    }
}

fn elements(e: &Embedded<State>) -> Vec<serde_json::Value> {
    serde_json::from_str(&e.elements_json()).unwrap()
}

fn text_of(e: &Embedded<State>, key: &str) -> Option<String> {
    elements(e)
        .into_iter()
        .find(|v| v["key"] == key)
        .and_then(|v| v["text"].as_str().map(str::to_owned))
}

fn center_of(e: &Embedded<State>, key: &str) -> (f32, f32) {
    let v = elements(e)
        .into_iter()
        .find(|v| v["key"] == key)
        .unwrap_or_else(|| panic!("no {key:?} in {}", e.elements_json()));
    let r: Vec<f32> = serde_json::from_value(v["rect"].clone()).unwrap();
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

fn frames_until(e: &mut Embedded<State>, what: &str, done: impl Fn(&Embedded<State>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(e) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {}",
            e.elements_json()
        );
        e.frame();
        std::thread::sleep(Duration::from_millis(4));
    }
}

#[test]
fn a_tap_on_the_layer_host_increments_the_count() {
    let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let w = woken.clone();
    let wake: rune::Waker = Arc::new(move || {
        w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    // SAFETY: a leaked layer, used only on this thread.
    let attached = unsafe { Embedded::attach(layer(), app(), (390.0, 844.0), 2.0, true, wake) };
    let mut e = match attached {
        Ok(e) => e,
        Err(err) => {
            eprintln!("skipped: no Metal surface on this machine ({err})");
            return;
        }
    };
    frames_until(&mut e, "the first commit", |e| {
        text_of(e, "count").as_deref() == Some("0")
    });
    assert!(
        woken.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "the commit did not wake the host"
    );
    let (commit, _) = e.startup();
    assert!(commit.is_some(), "startup not recorded");
    assert_eq!(text_of(&e, "increment").as_deref(), Some("+1"));

    let (x, y) = center_of(&e, "increment");
    e.touch(1, TouchPhase::Started, x, y, 0.0);
    e.frame();
    e.touch(1, TouchPhase::Ended, x, y, 0.05);
    frames_until(&mut e, "count 1", |e| {
        text_of(e, "count").as_deref() == Some("1")
    });
    e.shutdown();
}
