//! The rich-text demo end to end: the real bundle on the real `effect-js` thread, a headless Rune
//! runtime, links activated from the keyboard and routed by the `effect/ui` model.

use effect_rune_js::testing::Harness;
use markdown::{State, view};
use rune::Key;
use rune::runtime::ElementInfo;

fn start() -> Harness<State> {
    let mut h = Harness::start_with(
        markdown::script(),
        markdown::options(),
        State::new(),
        view,
        |s| &mut s.fx,
        (960.0, 720.0),
    );
    h.rt.on_key = Some(|s, ev, tx| s.fx.on_key(ev, tx));
    h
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
    // Five nav buttons, then the guide's first link: [diagrams](app:diagrams).
    activate_tab_stop(&mut h, 6);
    h.until("the diagrams page", |h| {
        h.text_of("status") == "Went to Diagrams"
    });
    assert!(h.rt.find("diagram").is_some());
}

#[test]
fn a_web_link_asks_before_opening() {
    let mut h = start();
    // diagrams, images, thread, then [Effect's site](https://effect.website).
    activate_tab_stop(&mut h, 9);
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

fn mark(h: &Harness<State>, key: &str) -> Option<ElementInfo> {
    h.rt.elements()
        .into_iter()
        .find(|e| e.role == "mark" && e.key.as_deref() == Some(key))
}

/// Drags the pointer from `a` to `b` across a few frames and releases.
fn drag(h: &mut Harness<State>, a: (f32, f32), b: (f32, f32)) {
    h.rt.pointer_move(a.0, a.1);
    h.rt.pointer_down(a.0, a.1);
    h.frames(1, 0.016);
    for i in 1..=4 {
        let t = i as f32 / 4.0;
        h.rt.pointer_move(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        h.frames(1, 0.016);
    }
    h.rt.pointer_up(b.0, b.1);
    h.frames(1, 0.016);
}

#[test]
fn a_selection_becomes_a_comment_with_its_thread() {
    let mut h = start();
    h.press("nav-notes");
    h.until("the notes page", |h| h.rt.find("notes-doc").is_some());
    let para =
        h.rt.elements()
            .into_iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|t| t.starts_with("A comment is a range"))
            })
            .expect("the second paragraph");
    let y = para.visible[1] + 8.0;
    drag(
        &mut h,
        (para.visible[0] + 1.0, y),
        (para.visible[0] + 70.0, y),
    );
    h.until("the Comment button", |h| h.rt.find("comment").is_some());
    let pop = h.rect_of("comment-pop").expect("the popover");
    assert!(
        (pop[1] + pop[3] - para.visible[1]).abs() < 12.0,
        "the button sits on the selection: {pop:?} vs {:?}",
        para.visible
    );
    h.press("comment");
    h.until("the note", |h| mark(h, "notes-doc~note-1").is_some());
    let note = mark(&h, "notes-doc~note-1").unwrap();
    assert!(
        note.text.as_deref().is_some_and(|t| t.starts_with("A com")),
        "{note:?}"
    );
    h.until("its thread", |h| {
        h.text_of("note-text").starts_with("On “A com")
    });
    assert!(h.rt.find("comment").is_none(), "the selection was cleared");

    h.press("note-close");
    h.until("the thread closed", |h| h.rt.find("note-pop").is_none());
    let (x, y) = (
        note.visible[0] + 10.0,
        note.visible[1] + note.visible[3] / 2.0,
    );
    h.rt.pointer_down(x, y);
    h.frames(1, 0.016);
    h.rt.pointer_up(x, y);
    h.until("the thread again", |h| h.rt.find("note-pop").is_some());
}

#[test]
fn find_counts_matches_and_goes_to_the_next() {
    let mut h = start();
    h.chord("mod+f");
    h.until("the find bar", |h| h.rt.find("find-field").is_some());
    h.until("the field focused", |h| h.focus_within("find-bar"));
    h.type_text("filler");
    h.until("the count", |h| h.text_of("find-count") == "1 of 12");
    assert!(mark(&h, "notes-doc~find-11").is_some());
    h.key(Key::Enter);
    h.until("the next match", |h| h.text_of("find-count") == "2 of 12");
    h.chord("escape");
    h.until("the bar gone", |h| h.rt.find("find-bar").is_none());
    assert!(mark(&h, "notes-doc~find-0").is_none());
}
