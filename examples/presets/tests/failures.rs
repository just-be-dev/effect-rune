//! Failure isolation (fixtures/failures.ts): a failing child shows its fallback and the root
//! keeps working; a typed Command failure is a message; an unknown registration shows an error
//! card in its own place; a root defect shows the root's error card.

use effect_rune::{EffectView, Registry};
use effect_rune_js::Script;
use effect_rune_js::testing::Harness;
use rune::{Cx, El};

struct State {
    fx: EffectView<State>,
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

fn start() -> Harness<State> {
    let script = Script::bytes("failures.js", include_bytes!(env!("FAILURES_BUNDLE")));
    let state = State {
        fx: EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx),
    };
    Harness::start(script, state, view, |s| &mut s.fx)
}

#[test]
fn an_unknown_registration_fails_alone() {
    let h = start();
    assert!(h.shows("NotRegistered"), "{:?}", h.texts());
    assert!(h.has_text("Count: 0"), "{:?}", h.texts());
    assert!(h.has_text("Fail child"), "{:?}", h.texts());
}

#[test]
fn a_child_defect_shows_its_fallback_and_the_root_keeps_working() {
    let mut h = start();
    h.press("crash-child");
    h.until("the child's fallback", |h| h.has_text("Child unavailable"));
    assert!(!h.has_text("Fail child"));
    h.press("count");
    h.until("the root to count", |h| h.has_text("Count: 1"));
}

#[test]
fn a_typed_failure_is_a_message() {
    let mut h = start();
    h.press("save");
    h.until("the notice", |h| {
        h.text_of("notice") == "Save failed: offline"
    });
}

#[test]
fn a_root_defect_shows_the_root_error_card() {
    let mut h = start();
    h.press("crash-root");
    h.until("the root's error card", |h| h.has_text("Failures failed"));
    assert!(h.shows("root command failed"), "{:?}", h.texts());
    assert!(!h.has_text("Count: 0"));
}
