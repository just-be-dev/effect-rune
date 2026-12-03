//! The app shell headless, through the real `effect-js` thread: rows in a virtual list, row
//! selection, and the settings sheet (open from a button, Escape closes, secure field). The
//! controls' own events are covered in `crates/effect-rune/tests/breadth.rs`.

use app_shell::{State, view};
use effect_rune_js::testing::Harness;
use rune::Key;

fn start() -> Harness<State> {
    let mut h = Harness::start_with(
        app_shell::script(),
        effect_rune_js::Options::default(),
        State::new(),
        view,
        |s| &mut s.fx,
        (980.0, 640.0),
    );
    h.until("the first rows", |h| h.shows("Thread 1"));
    h
}

#[test]
fn rows_show_their_parts_and_only_the_rows_in_view_are_built() {
    let h = start();
    for t in ["Thread 1", "effect-rune", "1m", "Details", "Overview"] {
        assert!(h.shows(t), "{t:?} in {:?}", h.texts());
    }
    assert!(h.element("thread-0").is_some());
    assert!(h.element("thread-300").is_none(), "far rows are not built");
}

#[test]
fn selecting_a_row_changes_the_main_pane() {
    let mut h = start();
    assert!(h.shows("Thread 1 belongs to effect-rune."));
    h.press("thread-1");
    h.until("thread 2 selected", |h| {
        h.shows("Thread 2 belongs to helm.")
    });
}

#[test]
fn the_settings_sheet_opens_from_a_button_and_escape_closes_it() {
    let mut h = start();
    assert!(!h.shows("Appearance and your API token."));
    h.press("settings");
    h.until("the sheet", |h| h.shows("Appearance and your API token."));
    assert!(h.shows("API token") && h.shows("System"), "{:?}", h.texts());
    h.key(Key::Escape);
    h.until("the sheet closed", |h| {
        !h.shows("Appearance and your API token.")
    });
}

#[test]
fn the_password_field_in_the_sheet_keeps_its_text_masked_and_in_the_model() {
    let mut h = start();
    h.press("settings");
    h.until("the sheet", |h| h.shows("Appearance and your API token."));
    h.press("token");
    h.pump();
    h.type_text("s3cret");
    h.until("the model has it", |h| {
        h.field("token").as_deref() == Some("s3cret")
    });
    assert!(!h.texts().iter().any(|t| t.contains("s3cret")), "masked");
}
