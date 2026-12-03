//! The rich-text demo end to end: the real bundle on the real `effect-js` thread, a headless Rune
//! runtime, links activated from the keyboard and routed by the `effect/ui` model.

use effect_rune_js::testing::Harness;
use markdown::{State, view};
use rune::Key;

fn start() -> Harness<State> {
    Harness::start_with(
        markdown::script(),
        markdown::options(),
        State::new(),
        view,
        |s| &mut s.fx,
        (960.0, 720.0),
    )
}

/// Every text, joined, without the bidi isolates and thin spaces Markdown wraps inline code in.
fn plain(h: &Harness<State>) -> String {
    h.texts()
        .join(" ")
        .chars()
        .filter(|c| !matches!(c, '\u{2066}'..='\u{2069}' | '\u{202f}'))
        .collect()
}

/// Tabs `n` times, then presses Enter on what has focus.
fn activate_tab_stop(h: &mut Harness<State>, n: usize) {
    for _ in 0..n {
        h.key(Key::Tab);
    }
    h.key(Key::Enter);
}

#[test]
fn the_guide_renders_markdown_code_and_an_inline_diagram() {
    let h = start();
    let all = plain(&h);
    for t in ["Rich text in effect-rune", "Code", "Tables and lists"] {
        assert!(all.contains(t), "{t:?} missing: {all}");
    }
    assert!(
        h.rt.find("guide/copy0").is_some(),
        "no copy button on the first code block"
    );
    assert!(
        h.rt.find("guide/copy1").is_some(),
        "no copy button on the second code block"
    );
    assert!(
        all.contains("EffectView"),
        "the mermaid fence did not draw: {all}"
    );
}

#[test]
fn an_app_link_routes_in_the_model() {
    let mut h = start();
    // Four nav buttons, then the guide's first link: [diagrams](app:diagrams).
    activate_tab_stop(&mut h, 5);
    h.until("the diagrams page", |h| {
        h.text_of("status") == "Went to Diagrams"
    });
    assert!(h.rt.find("diagram").is_some());
}

#[test]
fn a_web_link_asks_before_opening() {
    let mut h = start();
    // diagrams, images, thread, then [Effect's site](https://effect.website).
    activate_tab_stop(&mut h, 8);
    h.until("the confirm bar", |h| h.rt.find("confirm").is_some());
    assert_eq!(
        h.text_of("confirm-text"),
        "Open “Effect's site” https://effect.website?"
    );
    h.press("confirm-cancel");
    h.until("the bar gone", |h| h.rt.find("confirm").is_none());
}

#[test]
fn copying_a_code_block_reports_its_language() {
    let mut h = start();
    h.press("guide/copy0");
    h.until("the copy status", |h| h.text_of("status") == "Copied ts");
}

#[test]
fn a_broken_diagram_reports_a_typed_error() {
    let mut h = start();
    h.press("nav-diagrams");
    h.until("the diagram", |h| h.rt.find("diagram-broken").is_some());
    h.press("diagram-broken");
    h.until("the error", |h| h.rt.find("diagram-error").is_some());
    assert!(
        h.text_of("diagram-error").starts_with("unsupported:"),
        "{}",
        h.text_of("diagram-error")
    );
    assert!(
        h.texts().iter().any(|t| t.starts_with("kanban")),
        "the source shows under the error: {:?}",
        h.texts()
    );
}

#[test]
fn images_load_from_bytes_and_a_missing_one_shows_its_alt() {
    let mut h = start();
    h.press("nav-images");
    h.until("the bytes image", |h| {
        h.texts()
            .iter()
            .any(|t| t.starts_with("bytes loaded (120×80)"))
    });
    h.until("the missing image", |h| {
        h.texts().iter().any(|t| t.starts_with("missing failed:"))
    });
    assert!(h.has_text("A missing picture"), "{:?}", h.texts());
}

#[test]
fn the_thread_mounts_only_the_rows_in_view() {
    let mut h = start();
    h.press("nav-thread");
    h.until("the thread", |h| h.rt.find("msg-0").is_some());
    let mounted = h.keys().iter().filter(|k| k.starts_with("msg-md-")).count();
    assert!((3..60).contains(&mounted), "{mounted} rows mounted of 500");
    h.wheel("thread", -4000.0);
    h.until("later rows", |h| {
        h.keys().iter().any(|k| {
            k.strip_prefix("msg-md-")
                .and_then(|k| k.split(' ').next())
                .and_then(|i| i.parse::<u32>().ok())
                .is_some_and(|i| i > 30)
        })
    });
}
