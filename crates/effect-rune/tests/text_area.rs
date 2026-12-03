//! `kit.textArea` and `h.popover` (docs/DESIGN.md section 4.5) against a headless Rune runtime:
//! newlines and ⌘↩, the selection in UTF-16, selection and insertion requests, image, file and
//! text pastes, file drops, and a popover hanging from the caret that takes the arrow keys.
//! The test plays the JS side, as tests/inputs.rs does.

use std::sync::{Arc, Mutex};

use effect_rune::protocol::{Commit, Kind, Motion, NodeRecord, ROOT, Request, Style};
use effect_rune::{EffectView, Event, EventSender, Outbound, Registry};
use rune::runtime::ElementInfo;
use rune::{ClipboardContent, ClipboardImage, Cx, El, Env, Key, KeyEvent, Mods, Runtime};
use serde_json::{Value, json};

struct State {
    fx: EffectView<State>,
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

type Sent = Arc<Mutex<Vec<Event>>>;

fn rec(id: u32, kind: Kind, children: Vec<u32>) -> NodeRecord {
    NodeRecord {
        id,
        kind,
        key: None,
        text: None,
        style: Style::default(),
        props: Value::Null,
        on: vec![],
        children,
        rev: 0,
        live: vec![],
    }
}

const AREA: u32 = 1;
const POP: u32 = 2;
const POP_TEXT: u32 = 3;

const EVENTS: [&str; 7] = [
    "change",
    "selection",
    "submit",
    "focus",
    "blur",
    "paste",
    "drop",
];

fn area(props: Value, rev: u32) -> NodeRecord {
    NodeRecord {
        key: Some("composer".into()),
        props,
        on: EVENTS.iter().map(|e| e.to_string()).collect(),
        rev,
        ..rec(
            AREA,
            Kind::Registered {
                name: "kit.textArea".into(),
            },
            vec![],
        )
    }
}

fn commit(seq: u64, upsert: Vec<NodeRecord>) -> Commit {
    Commit {
        seq,
        upsert,
        drop: vec![],
        motion: Motion::Default,
        replies_to: None,
        requests: vec![],
    }
}

fn apply(rt: &mut Runtime<State>, c: Commit) {
    rt.update(move |s, tx| s.fx.receive(Outbound::Commit(c), tx));
    rt.frame(0.016);
}

/// A root holding a focused text area with `props`, `extra` nodes after it.
fn mounted(props: Value, extra: Vec<NodeRecord>) -> (Runtime<State>, Sent) {
    let sent: Sent = Arc::default();
    let sink = sent.clone();
    let mut fx = EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx);
    fx.connect(EventSender::new(move |e| sink.lock().unwrap().push(e)));
    let mut rt = Runtime::new(State { fx }, view, (420.0, 320.0), Env::new(true, 1.0));
    rt.on_key = Some(|s, ev, tx| s.fx.on_key(ev, tx));
    let mut children = vec![AREA];
    children.extend(extra.iter().map(|r| r.id).filter(|&id| id != POP_TEXT));
    let mut upsert = vec![rec(ROOT, Kind::Root, children), area(props, 0)];
    upsert.extend(extra);
    let mut c = commit(1, upsert);
    c.requests.push(Request::Focus {
        node: AREA,
        ring: false,
    });
    apply(&mut rt, c);
    rt.frame(0.016);
    assert!(rt.has_focus(), "the focus request reached the text area");
    (rt, sent)
}

fn shown(rt: &Runtime<State>) -> String {
    rt.state.fx.input(AREA).unwrap().0.text.clone()
}

fn typed(rt: &mut Runtime<State>, s: &str) {
    for ch in s.chars() {
        rt.key(KeyEvent::from(Key::Text(ch.to_string())));
        rt.frame(0.016);
    }
}

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.016);
}

fn cmd() -> Mods {
    Mods {
        cmd: true,
        ..Mods::default()
    }
}

/// The payloads of the `name` events sent so far.
fn sent_of(sent: &Sent, name: &str) -> Vec<Value> {
    sent.lock()
        .unwrap()
        .iter()
        .filter(|e| e.name == name)
        .map(|e| e.payload.clone())
        .collect()
}

fn find(rt: &Runtime<State>, key: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
}

#[test]
fn enter_types_a_newline_and_cmd_enter_submits() {
    let (mut rt, sent) = mounted(json!({ "value": "" }), vec![]);
    typed(&mut rt, "hi");
    press(&mut rt, Key::Enter, Mods::default());
    typed(&mut rt, "there");
    assert_eq!(shown(&rt), "hi\nthere");
    assert!(sent_of(&sent, "submit").is_empty(), "Enter is a newline");
    press(&mut rt, Key::Enter, cmd());
    assert_eq!(sent_of(&sent, "submit").len(), 1, "⌘↩ submits");
    assert_eq!(shown(&rt), "hi\nthere", "without typing a newline");
    let last = sent_of(&sent, "change").pop().unwrap();
    assert_eq!(last, json!("hi\nthere"));
}

#[test]
fn submit_keys_replace_cmd_enter() {
    let (mut rt, sent) = mounted(json!({ "value": "", "submitKeys": "enter" }), vec![]);
    typed(&mut rt, "a");
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(sent_of(&sent, "submit").len(), 1, "Enter submits");
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    press(&mut rt, Key::Enter, shift);
    assert_eq!(shown(&rt), "a\n", "⇧↩ is still a newline");
    assert_eq!(sent_of(&sent, "submit").len(), 1);
}

#[test]
fn selection_is_sent_in_utf16_units() {
    let (mut rt, sent) = mounted(json!({ "value": "" }), vec![]);
    typed(&mut rt, "hé😀");
    let last = sent_of(&sent, "selection").pop().unwrap();
    // h, é: one unit each; 😀: two (a surrogate pair). 7 UTF-8 bytes.
    assert_eq!(last, json!({ "anchor": 4, "focus": 4 }));
    press(&mut rt, Key::Left, Mods::default());
    assert_eq!(
        sent_of(&sent, "selection").pop().unwrap(),
        json!({ "anchor": 2, "focus": 2 }),
        "a step over the emoji is two units"
    );
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    press(&mut rt, Key::Left, shift);
    assert_eq!(
        sent_of(&sent, "selection").pop().unwrap(),
        json!({ "anchor": 2, "focus": 1 })
    );
}

#[test]
fn requests_set_the_selection_and_insert_at_it() {
    let (mut rt, sent) = mounted(json!({ "value": "" }), vec![]);
    typed(&mut rt, "😀 hi @al");
    let rev = rt.state.fx.input(AREA).unwrap().1;
    // The Model completes the mention: replace "@al" (UTF-16 6..9) with "@alice ".
    let mut c = commit(2, vec![area(json!({ "value": "😀 hi @al" }), rev)]);
    c.requests.push(Request::InsertText {
        node: AREA,
        text: "@alice ".into(),
        from: Some(6),
        to: None,
    });
    apply(&mut rt, c);
    assert_eq!(shown(&rt), "😀 hi @alice ");
    assert_eq!(
        sent_of(&sent, "change").pop().unwrap(),
        json!("😀 hi @alice "),
        "an insertion is an edit JS hears"
    );
    assert_eq!(
        sent_of(&sent, "selection").pop().unwrap(),
        json!({ "anchor": 13, "focus": 13 }),
        "the caret after the insertion"
    );
    typed(&mut rt, "x");
    assert_eq!(shown(&rt), "😀 hi @alice x", "typing goes on after it");

    let mut c = commit(3, vec![]);
    c.requests.push(Request::SetSelection {
        node: AREA,
        anchor: 0,
        focus: 2,
    });
    apply(&mut rt, c);
    let edit = rt.state.fx.input(AREA).unwrap().0;
    assert_eq!((edit.anchor, edit.focus), (0, 4), "the emoji's four bytes");
    assert_eq!(
        sent_of(&sent, "selection").pop().unwrap(),
        json!({ "anchor": 0, "focus": 2 })
    );
    typed(&mut rt, "🙂");
    assert!(shown(&rt).starts_with("🙂 hi"), "{}", shown(&rt));
}

/// A 2 x 1 PNG's signature and IHDR: enough for `ClipboardImage::from_png`.
fn png() -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
    b.extend(13u32.to_be_bytes());
    b.extend(b"IHDR");
    b.extend(2u32.to_be_bytes());
    b.extend(1u32.to_be_bytes());
    b.extend([8, 6, 0, 0, 0]);
    b.extend([0, 0, 0, 0]);
    b
}

#[test]
fn image_and_file_pastes_are_events_and_text_pastes_edit() {
    let (mut rt, sent) = mounted(json!({ "value": "" }), vec![]);
    let image = ClipboardImage::from_png(png()).expect("a valid PNG header");
    rt.paste_content(ClipboardContent::new("").with_image(image));
    rt.frame(0.016);
    let pastes = sent_of(&sent, "paste");
    assert_eq!(pastes.len(), 1);
    let p = &pastes[0];
    assert_eq!(
        (p["image"]["width"].clone(), p["image"]["height"].clone()),
        (json!(2), json!(1))
    );
    let b64 = p["image"]["png"].as_str().unwrap();
    assert!(b64.starts_with("iVBORw0KGgo"), "base64 PNG: {b64}");
    assert_eq!(p["files"], json!([]));
    assert_eq!(shown(&rt), "", "an image paste types nothing");

    rt.paste_content(ClipboardContent::new("notes.txt").with_files(["/tmp/notes.txt".into()]));
    rt.frame(0.016);
    let p = sent_of(&sent, "paste").pop().unwrap();
    assert_eq!(p, json!({ "files": ["/tmp/notes.txt"] }));

    rt.paste("plain text");
    rt.frame(0.016);
    assert_eq!(
        sent_of(&sent, "paste").len(),
        2,
        "a text paste is no `paste` event"
    );
    assert_eq!(shown(&rt), "plain text");
    assert_eq!(sent_of(&sent, "change").pop().unwrap(), json!("plain text"));
}

#[test]
fn files_dropped_on_it_are_an_event() {
    let (mut rt, sent) = mounted(json!({ "value": "" }), vec![]);
    let r = find(&rt, "composer").expect("the text area").rect;
    rt.drop_files(
        vec!["/tmp/a.png".into()],
        Some((r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)),
    );
    rt.frame(0.016);
    assert_eq!(
        sent_of(&sent, "drop"),
        vec![json!({ "files": ["/tmp/a.png"] })]
    );
}

#[test]
fn it_grows_with_its_text_up_to_max_rows() {
    let (mut rt, _) = mounted(json!({ "value": "", "rows": 1, "maxRows": 4 }), vec![]);
    let h = |rt: &Runtime<State>| find(rt, "composer").unwrap().rect[3];
    let one = h(&rt);
    typed(&mut rt, "a");
    press(&mut rt, Key::Enter, Mods::default());
    typed(&mut rt, "b");
    for _ in 0..30 {
        rt.frame(0.016);
    }
    let two = h(&rt);
    assert!(two > one + 8.0, "a second line grows it: {one} -> {two}");
    for _ in 0..6 {
        press(&mut rt, Key::Enter, Mods::default());
    }
    for _ in 0..30 {
        rt.frame(0.016);
    }
    let capped = h(&rt);
    assert!(
        capped < one * 4.0 + 16.0,
        "four lines at most: {one} -> {capped}"
    );
}

fn popover(props: Value, on: &[&str]) -> Vec<NodeRecord> {
    vec![
        NodeRecord {
            key: Some("mentions".into()),
            props,
            on: on.iter().map(|e| e.to_string()).collect(),
            ..rec(POP, Kind::Popover, vec![POP_TEXT])
        },
        NodeRecord {
            text: Some("alice".into()),
            ..rec(POP_TEXT, Kind::Text, vec![])
        },
    ]
}

/// The focused field's caret, as Rune reports it.
fn caret(rt: &Runtime<State>) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find_map(|e| e.caret)
        .expect("a focused field reports its caret")
}

#[test]
fn a_caret_popover_hangs_under_the_caret_and_follows_it() {
    let (mut rt, _) = mounted(
        json!({ "value": "" }),
        popover(
            json!({ "anchor": "composer", "caret": true, "gap": 4 }),
            &[],
        ),
    );
    typed(&mut rt, "hello @");
    rt.frame(0.016);
    let c = caret(&rt);
    let p = find(&rt, "mentions").expect("the popover is drawn").target;
    assert!(
        (p[0] - c[0]).abs() < 0.5,
        "starts at the caret: {p:?} {c:?}"
    );
    assert!(
        (p[1] - (c[1] + c[3] + 4.0)).abs() < 0.5,
        "under its line: {p:?} {c:?}"
    );
    assert!(rt.state.fx.input(AREA).is_some());

    typed(&mut rt, "al");
    rt.frame(0.016);
    let c2 = caret(&rt);
    let p2 = find(&rt, "mentions").unwrap().target;
    assert!(
        c2[0] > c[0] && (p2[0] - c2[0]).abs() < 0.5,
        "follows the caret: {p2:?} {c2:?}"
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("alice")),
        "its children are its content"
    );
}

#[test]
fn a_popover_near_the_bottom_flips_above_its_anchor() {
    let (mut rt, _) = mounted(
        json!({ "value": "" }),
        popover(
            json!({ "anchor": "composer", "placement": "bottomStart" }),
            &[],
        ),
    );
    // A spacer pushes the text area to the bottom of the window.
    let root = rec(ROOT, Kind::Root, vec![9, AREA, POP]);
    apply(&mut rt, commit(2, vec![root, rec(9, Kind::Spacer, vec![])]));
    for _ in 0..90 {
        rt.frame(0.016);
    }
    let a = find(&rt, "composer").unwrap().rect;
    let p = find(&rt, "mentions").unwrap().target;
    assert!(a[1] + a[3] > 300.0, "at the bottom: {a:?}");
    assert!(p[1] + p[3] <= a[1] + 0.5, "above the anchor: {p:?} {a:?}");
}

#[test]
fn an_open_popover_takes_the_arrow_keys_from_the_field() {
    let (mut rt, sent) = mounted(
        json!({ "value": "" }),
        popover(json!({ "anchor": "composer", "caret": true }), &["key"]),
    );
    typed(&mut rt, "hi @a");
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Up, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    press(&mut rt, Key::Tab, Mods::default());
    press(&mut rt, Key::Escape, Mods::default());
    assert_eq!(
        sent_of(&sent, "key"),
        vec![
            json!("down"),
            json!("up"),
            json!("enter"),
            json!("tab"),
            json!("escape")
        ]
    );
    assert_eq!(shown(&rt), "hi @a", "the field saw none of them");
    assert!(rt.has_focus(), "Tab did not move focus");
    typed(&mut rt, "l");
    assert_eq!(shown(&rt), "hi @al", "letters still type");
    press(&mut rt, Key::Enter, cmd());
    assert_eq!(sent_of(&sent, "submit").len(), 1, "⌘↩ still submits");

    // Closed (dropped), Enter is a newline again.
    let mut c = commit(2, vec![rec(ROOT, Kind::Root, vec![AREA])]);
    c.drop = vec![POP, POP_TEXT];
    apply(&mut rt, c);
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(shown(&rt), "hi @al\n");
    assert_eq!(sent_of(&sent, "key").len(), 5);
}

#[test]
fn a_popover_without_focus_in_its_anchor_leaves_keys_alone() {
    let (mut rt, sent) = mounted(
        json!({ "value": "" }),
        popover(json!({ "anchor": "elsewhere" }), &["key"]),
    );
    press(&mut rt, Key::Enter, Mods::default());
    assert!(sent_of(&sent, "key").is_empty());
    assert_eq!(shown(&rt), "\n");
}

#[test]
fn its_cmd_enter_wins_over_a_window_shortcut_only_while_focused() {
    const SC: u32 = 7;
    let shortcut = NodeRecord {
        props: json!({ "keys": "mod+enter" }),
        on: vec!["fire".into()],
        ..rec(SC, Kind::Shortcut, vec![])
    };
    let (mut rt, sent) = mounted(json!({ "value": "" }), vec![shortcut]);
    press(&mut rt, Key::Enter, cmd());
    assert_eq!(sent_of(&sent, "submit").len(), 1);
    assert!(
        sent_of(&sent, "fire").is_empty(),
        "the focused editor took ⌘↩"
    );
    let mut c = commit(2, vec![]);
    c.requests.push(Request::Blur);
    apply(&mut rt, c);
    press(&mut rt, Key::Enter, cmd());
    assert_eq!(
        sent_of(&sent, "fire").len(),
        1,
        "without focus the shortcut fires"
    );
    assert_eq!(sent_of(&sent, "submit").len(), 1);
}

#[test]
fn focus_and_blur_are_events() {
    let (mut rt, sent) = mounted(json!({ "value": "" }), vec![]);
    let mut c = commit(2, vec![]);
    c.requests.push(Request::Blur);
    apply(&mut rt, c);
    let names: Vec<String> = sent
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.name == "focus" || e.name == "blur")
        .map(|e| e.name.clone())
        .collect();
    assert_eq!(names, ["focus", "blur"]);
}
