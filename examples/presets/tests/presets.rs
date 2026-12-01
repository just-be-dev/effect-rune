//! The presets app headless: its own registrations render, their typed events round-trip, and a
//! child's Subscription stops when the child is hidden.

use effect_rune_js::testing::Harness;
use presets::{State, view};

fn start() -> Harness<State> {
    Harness::start(presets::script(), State::new(), view, |s| &mut s.fx)
}

#[test]
fn the_app_registrations_render() {
    let h = start();
    for t in [
        "Presets",
        "Preview",
        "Comfortable card",
        "Compact",
        "Spacious",
    ] {
        assert!(h.has_text(t), "no {t:?} in {:?}", h.texts());
    }
    assert!(h.rt.find("preview").is_some());
}

#[test]
fn picking_a_preset_round_trips_its_typed_event() {
    let mut h = start();
    h.press("segment2");
    h.until("the spacious preview", |h| {
        h.text_of("preview-title") == "Spacious card"
    });
    h.press("segment0");
    h.until("the compact preview", |h| {
        h.text_of("preview-title") == "Compact card"
    });
}

#[test]
fn hiding_the_live_child_stops_its_subscription() {
    let mut h = start();
    h.press("live");
    h.until("a few ticks", |h| {
        h.text_of("ticks")
            .strip_prefix("tick ")
            .and_then(|n| n.parse::<u32>().ok())
            .is_some_and(|n| n >= 2)
    });
    h.press("live");
    h.until_logged("live: stopped");
    h.until("the child gone", |h| h.rt.find("ticks").is_none());
}
