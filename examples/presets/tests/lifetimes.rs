//! Scoped lifetimes across the thread boundary (fixtures/lifetime.ts): a child's resources are
//! acquired in order and released in reverse when the child goes, async finalizers finish, and
//! closing the app releases what is left, the root's last, before shutdown returns.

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
    let script = Script::bytes("lifetime.js", include_bytes!(env!("LIFETIME_BUNDLE")));
    let state = State {
        fx: EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx),
    };
    Harness::start(script, state, view, |s| &mut s.fx)
}

/// The acquire/release lines, in the order they were logged.
fn trace(h: &Harness<State>) -> Vec<String> {
    h.logs()
        .into_iter()
        .filter(|l| l.starts_with("acquire ") || l.starts_with("release "))
        .collect()
}

fn pos(t: &[String], line: &str) -> usize {
    t.iter()
        .position(|l| l == line)
        .unwrap_or_else(|| panic!("no {line:?} in {t:?}"))
}

#[test]
fn resources_are_acquired_in_order_at_mount() {
    let mut h = start();
    h.until_logged("acquire 1.b");
    let t = trace(&h);
    assert!(
        pos(&t, "acquire root.a") < pos(&t, "acquire root.b"),
        "{t:?}"
    );
    assert!(pos(&t, "acquire 1.a") < pos(&t, "acquire 1.b"), "{t:?}");
    assert!(!t.iter().any(|l| l.starts_with("release")), "{t:?}");
}

#[test]
fn replacing_a_child_releases_its_resources_in_reverse() {
    let mut h = start();
    h.until_logged("acquire 1.b");
    h.press("replace");
    h.until_logged("release 1.a");
    h.until_logged("acquire 2.b");
    let t = trace(&h);
    assert!(pos(&t, "release 1.b") < pos(&t, "release 1.a"), "{t:?}");
    assert!(h.has_text("holder 2"), "{:?}", h.texts());
    assert!(!h.has_text("holder 1"), "{:?}", h.texts());
    // The root's resources are untouched.
    assert!(!t.iter().any(|l| l.starts_with("release root")), "{t:?}");
}

#[test]
fn hiding_a_child_releases_it_and_keeps_the_root() {
    let mut h = start();
    h.until_logged("acquire 1.b");
    h.press("hide");
    h.until_logged("release 1.a");
    h.until("the holder gone", |h| !h.shows("holder"));
    assert!(!trace(&h).iter().any(|l| l.starts_with("release root")));
}

#[test]
fn shutdown_waits_for_async_finalizers() {
    let mut h = start();
    h.until_logged("acquire 1.b");
    h.press("replace");
    h.until_logged("acquire 2.b");
    h.shutdown();
    // Everything acquired was released by the time shutdown returned, each scope in reverse.
    let t = trace(&h);
    for name in ["1", "2", "root"] {
        let (a, b) = (format!("{name}.a"), format!("{name}.b"));
        assert!(
            pos(&t, &format!("release {b}")) < pos(&t, &format!("release {a}")),
            "{t:?}"
        );
        assert!(pos(&t, &format!("acquire {b}")) < pos(&t, &format!("release {b}")));
    }
    let acquired = t.iter().filter(|l| l.starts_with("acquire")).count();
    let released = t.iter().filter(|l| l.starts_with("release")).count();
    assert_eq!(acquired, released, "{t:?}");
}
