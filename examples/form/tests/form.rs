//! The form headless, through the real `effect-js` thread: controlled text fields under fast
//! typing and late replies (docs/DESIGN.md section 4.3), a value the Model rewrites, validation,
//! and focus and scroll requests.

use std::time::Duration;

use effect_rune_js::testing::Harness;
use form::{State, view};
use rune::Key;

fn start() -> Harness<State> {
    effect_rune_js::testing::Harness::start_with(
        form::script(),
        effect_rune_js::Options::default(),
        State::new(),
        view,
        |s| &mut s.fx,
        (560.0, 640.0),
    )
}

/// Focuses `key`'s field with a pointer press.
fn focus(h: &mut Harness<State>, key: &str) {
    h.press(key);
    h.pump();
    assert!(h.focus_within(key), "pressing {key:?} focused it");
}

/// What the field shows, and once JS caught up, still shows.
fn settled(h: &mut Harness<State>, key: &str, want: &str) {
    h.until(&format!("{key} = {want:?}"), |h| {
        h.field(key).as_deref() == Some(want)
    });
    h.settle(Duration::from_millis(100));
    assert_eq!(h.field(key).as_deref(), Some(want), "it stayed");
}

#[test]
fn fast_typing_with_late_replies_loses_nothing() {
    let mut h = start();
    focus(&mut h, "name");
    // No pumping while typing: every reply arrives after the last key, in one batch.
    h.type_text("Ada Lovelace");
    assert_eq!(h.field("name").as_deref(), Some("Ada Lovelace"));
    settled(&mut h, "name", "Ada Lovelace");
}

#[test]
fn a_slow_model_never_reorders_or_drops_characters() {
    let mut h = start();
    h.press("slow");
    h.settle(Duration::from_millis(50));
    focus(&mut h, "name");
    let text = "the quick brown fox";
    // Pump between keys: replies to older revisions land while newer edits are in flight. What
    // the field shows must always be what was typed so far.
    for (i, ch) in text.char_indices() {
        h.key(Key::Text(ch.to_string()));
        h.pump();
        let shown = h.field("name").unwrap_or_default();
        let typed = &text[..i + ch.len_utf8()];
        assert_eq!(shown, typed, "after key {i}");
    }
    settled(&mut h, "name", text);
}

#[test]
fn the_model_can_rewrite_what_was_typed() {
    let mut h = start();
    focus(&mut h, "code");
    h.type_text("ab c1");
    h.pump();
    h.type_text("23");
    settled(&mut h, "code", "ABC123");
    // Typing continues after the rewritten text.
    h.type_text("x");
    settled(&mut h, "code", "ABC123X");
}

#[test]
fn an_invalid_submit_focuses_the_first_bad_field() {
    let mut h = start();
    h.press("submit");
    h.until("the name field focused", |h| h.focus_within("name"));
    assert!(h.shows("Enter a name"), "{:?}", h.texts());
    h.type_text("Ada");
    h.key(Key::Enter);
    h.until("the email field focused", |h| h.focus_within("email"));
    assert!(!h.shows("Enter a name"), "{:?}", h.texts());
    assert!(h.shows("Enter an email"), "{:?}", h.texts());
}

#[test]
fn valid_submits_append_to_the_log_and_scroll_it_to_the_bottom() {
    let mut h = start();
    for i in 0..6 {
        focus(&mut h, "name");
        h.type_text(&format!("User {i}"));
        focus(&mut h, "email");
        h.type_text(&format!("u{i}@example.com"));
        focus(&mut h, "code");
        h.type_text(&format!("abcde{i}"));
        h.key(Key::Enter);
        h.until("the entry", |h| h.rt.find(&format!("entry-{i}")).is_some());
        settled(&mut h, "name", "");
    }
    assert!(h.has_text("Saved (6)"), "{:?}", h.texts());
    h.until("the last entry scrolled into the log's viewport", |h| {
        let (Some(log), Some(last)) = (h.rect_of("log"), h.rect_of("entry-5")) else {
            return false;
        };
        last[1] >= log[1] && last[1] + last[3] <= log[1] + log[3] + 0.5
    });
    let first = h.rect_of("entry-0").unwrap();
    let log = h.rect_of("log").unwrap();
    assert!(
        first[1] < log[1],
        "the first entry scrolled out: {first:?} {log:?}"
    );
}
