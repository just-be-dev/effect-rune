//! The composer headless, through the real `effect-js` thread: newlines and ⌘↩, @-mention
//! completion in a caret popover driven by the keyboard, and image and file pastes.

use std::time::Duration;

use composer::{State, view};
use effect_rune_js::testing::Harness;
use rune::{ClipboardContent, ClipboardImage, Key};

fn start() -> Harness<State> {
    let mut h = Harness::start_with(
        composer::script(),
        effect_rune_js::Options::default(),
        State::new(),
        view,
        |s| &mut s.fx,
        (520.0, 560.0),
    );
    h.until("the composer", |h| h.element("composer").is_some());
    h.press("composer");
    h.pump();
    assert!(h.focus_within("composer"));
    h
}

fn settled(h: &mut Harness<State>, want: &str) {
    h.until(&format!("composer = {want:?}"), |h| {
        h.field("composer").as_deref() == Some(want)
    });
    h.settle(Duration::from_millis(80));
    assert_eq!(h.field("composer").as_deref(), Some(want), "it stayed");
}

#[test]
fn return_is_a_newline_and_cmd_return_sends() {
    let mut h = start();
    h.type_text("first line");
    h.key(Key::Enter);
    h.type_text("second");
    settled(&mut h, "first line\nsecond");
    h.chord("mod+enter");
    settled(&mut h, "");
    h.until("the message", |h| h.has_text("first line\nsecond"));
    // Sent once: the composer's ⌘↩ took the key before the Send menu item's.
    assert!(h.element("msg-1").is_none());
}

#[test]
fn at_opens_a_caret_popover_that_completes_with_the_keyboard() {
    let mut h = start();
    h.type_text("hi @");
    h.until("the popover", |h| h.element("mentions").is_some());
    h.settle(Duration::from_millis(50));
    let caret =
        h.rt.elements()
            .into_iter()
            .find_map(|e| e.caret)
            .expect("the caret");
    let pop = h.rect_of("mentions").unwrap();
    assert!(
        (pop[0] - caret[0]).abs() < 1.0,
        "at the caret: {pop:?} {caret:?}"
    );
    assert!(
        pop[1] + pop[3] <= caret[1] + 0.5,
        "above its line: {pop:?} {caret:?}"
    );

    h.type_text("a");
    h.until("a and al…", |h| {
        h.element("mention-ada").is_some() && h.element("mention-barbara").is_none()
    });
    // ↓ to "alan", ↩ inserts it: the field never sees the Return.
    h.key(Key::Down);
    h.pump();
    h.settle(Duration::from_millis(50));
    h.key(Key::Enter);
    settled(&mut h, "hi @alan ");
    h.until("closed", |h| h.element("mentions").is_none());
    // Typing goes on after the inserted name.
    h.type_text("and @g");
    h.until("open again", |h| h.element("mention-grace").is_some());
    h.key(Key::Escape);
    h.until("closed by Esc", |h| h.element("mentions").is_none());
    h.key(Key::Enter);
    settled(&mut h, "hi @alan and @g\n");
}

/// A 2 x 1 PNG's signature and IHDR: enough for `ClipboardImage::from_png`.
fn png() -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
    b.extend(13u32.to_be_bytes());
    b.extend(b"IHDR");
    b.extend(2u32.to_be_bytes());
    b.extend(1u32.to_be_bytes());
    b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

#[test]
fn pasted_images_and_files_become_attachments() {
    let mut h = start();
    let image = ClipboardImage::from_png(png()).unwrap();
    h.rt.paste_content(ClipboardContent::new("").with_image(image));
    h.rt.paste_content(ClipboardContent::new("").with_files(["/tmp/report.pdf".into()]));
    h.until("two attachments", |h| h.element("att-1").is_some());
    assert!(h.has_text("🖼 Image 2×1 (1 KB) ✕"), "{:?}", h.texts());
    assert!(h.has_text("📎 report.pdf ✕"), "{:?}", h.texts());
    assert_eq!(h.field("composer").as_deref(), Some(""), "nothing typed");
    h.rt.paste("words");
    settled(&mut h, "words");
    h.chord("mod+enter");
    h.until("sent with them", |h| h.has_text("📎 report.pdf"));
    assert!(h.element("att-0").is_none(), "attachments cleared");
}
