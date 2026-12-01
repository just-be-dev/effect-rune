//! The whole stack without a window: the real bundle on the real `effect-js` thread, a headless
//! Rune runtime, pointer presses on Kit controls, and the element tree read back
//! (`effect_rune_js::testing::Harness`).

use std::time::{Duration, Instant};

use counter::{State, view};
use effect_rune_js::testing::Harness;

fn start() -> Harness<State> {
    Harness::start(counter::script(), State::new(), view, |s| &mut s.fx)
}

fn count(h: &Harness<State>) -> String {
    h.text_of("count")
}

#[test]
fn the_bundle_mounts_and_shows_the_counter() {
    let h = start();
    assert_eq!(count(&h), "0", "{:?}", h.texts());
    assert!(h.has_text("Native Effect counter"), "{:?}", h.texts());
    assert!(h.has_text("+1"), "{:?}", h.texts());
    for key in ["count", "increment", "later", "reset", "down", "step"] {
        assert!(h.rt.find(key).is_some(), "no element {key:?}");
    }
}

#[test]
fn pressing_the_button_increments_the_count() {
    let mut h = start();
    h.press("increment");
    h.until("count 1", |h| count(h) == "1");
    h.press("increment");
    h.until("count 2", |h| count(h) == "2");
    h.press("reset");
    h.until("count 0", |h| count(h) == "0");
}

#[test]
fn the_toggle_round_trips_through_the_model() {
    let mut h = start();
    h.press("down");
    h.until("the button to count down", |h| h.has_text("−1"));
    h.press("increment");
    h.until("count -1", |h| count(h) == "-1");
}

#[test]
fn a_command_timer_fires_on_the_js_thread() {
    let mut h = start();
    let pressed = Instant::now();
    h.press("later");
    h.until("the waiting label", |h| h.has_text("Waiting…"));
    assert_eq!(count(&h), "0", "the sleep has not fired yet");
    h.until("count 1 after the sleep", |h| count(h) == "1");
    assert!(
        pressed.elapsed() >= Duration::from_millis(900),
        "fired early: {:?}",
        pressed.elapsed()
    );
    h.until("the label back", |h| h.has_text("Add in 1s"));
}
