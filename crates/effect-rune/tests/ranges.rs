//! Text ranges in read-only text (docs/DESIGN.md section 4.9) against a headless Rune runtime:
//! selection events from `h.text` and `kit.markdown` in UTF-16 offsets, highlights and find
//! matches, presses on highlights, popovers hanging from the selection or a highlight, and the
//! scroll and clear requests. The test plays the JS side, as tests/text_area.rs does.

use std::sync::{Arc, Mutex};

use effect_rune::protocol::{Commit, Kind, Motion, NodeRecord, ROOT, Request, Style};
use effect_rune::{EffectView, Event, EventSender, Outbound, Registry};
use rune::runtime::ElementInfo;
use rune::{Cx, El, Env, Runtime};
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

fn keyed(r: NodeRecord, key: &str, props: Value, on: &[&str]) -> NodeRecord {
    NodeRecord {
        key: Some(key.into()),
        props,
        on: on.iter().map(|s| s.to_string()).collect(),
        ..r
    }
}

fn commit(seq: u64, upsert: Vec<NodeRecord>) -> Commit {
    Commit {
        seq,
        upsert,
        drop: vec![],
        motion: Motion::Instant,
        replies_to: None,
        requests: vec![],
    }
}

fn apply(rt: &mut Runtime<State>, c: Commit) {
    rt.update(move |s, tx| s.fx.receive(Outbound::Commit(c), tx));
    for _ in 0..3 {
        rt.frame(0.016);
    }
}

fn mounted(size: (f32, f32), upsert: Vec<NodeRecord>) -> (Runtime<State>, Sent) {
    let sent: Sent = Arc::default();
    let sink = sent.clone();
    let mut fx = EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx);
    fx.connect(EventSender::new(move |e| sink.lock().unwrap().push(e)));
    let mut rt = Runtime::new(State { fx }, view, size, Env::new(false, 1.0));
    apply(&mut rt, commit(1, upsert));
    (rt, sent)
}

fn named(sent: &Sent, name: &str) -> Vec<Value> {
    sent.lock()
        .unwrap()
        .iter()
        .filter(|e| e.name == name)
        .map(|e| e.payload.clone())
        .collect()
}

fn el(rt: &Runtime<State>, f: impl Fn(&ElementInfo) -> bool) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|e| f(e))
}

fn rect(rt: &Runtime<State>, key: &str) -> Option<[f32; 4]> {
    el(rt, |e| e.key.as_deref() == Some(key)).map(|e| e.visible)
}

fn mark(rt: &Runtime<State>, key: &str) -> Option<ElementInfo> {
    el(rt, |e| e.role == "mark" && e.key.as_deref() == Some(key))
}

/// Drags from `from` to `to` (window points) and releases.
fn drag(rt: &mut Runtime<State>, from: (f32, f32), to: (f32, f32)) {
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(0.016);
    for i in 1..=4 {
        let t = i as f32 / 4.0;
        rt.pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        rt.frame(0.016);
    }
    rt.pointer_up(to.0, to.1);
    for _ in 0..3 {
        rt.frame(0.016);
    }
}

fn click(rt: &mut Runtime<State>, x: f32, y: f32) {
    drag(rt, (x, y), (x, y));
}

fn center(r: [f32; 4]) -> (f32, f32) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

const TEXT: u32 = 1;
const OTHER: u32 = 2;
const MD: u32 = 3;
const POP: u32 = 4;
const POP_TEXT: u32 = 5;

/// "😀 " is three UTF-16 units: offsets past it differ from bytes (five) and chars (two).
const QUOTE: &str = "😀 The quick brown fox jumps over the lazy dog";

fn text_node(props: Value) -> NodeRecord {
    NodeRecord {
        text: Some(QUOTE.into()),
        ..keyed(
            rec(TEXT, Kind::Text, vec![]),
            "quote",
            props,
            &["selection", "highlightPress"],
        )
    }
}

#[test]
fn a_selectable_text_sends_its_selection_in_utf16() {
    let other = NodeRecord {
        text: Some("Elsewhere".into()),
        ..keyed(rec(OTHER, Kind::Text, vec![]), "other", Value::Null, &[])
    };
    let (mut rt, sent) = mounted(
        (480.0, 200.0),
        vec![
            rec(ROOT, Kind::Root, vec![TEXT, OTHER]),
            text_node(json!({ "selectable": true })),
            other,
        ],
    );
    let [x, y, _, h] = rect(&rt, "quote").expect("the text is drawn");
    // From the left edge across "😀 The" and a bit.
    drag(&mut rt, (x + 1.0, y + h / 2.0), (x + 60.0, y + h / 2.0));
    let sel = named(&sent, "selection");
    let last = sel.last().expect("a selection event");
    let (start, end) = (
        last["start"].as_u64().unwrap(),
        last["end"].as_u64().unwrap(),
    );
    let text = last["text"].as_str().unwrap();
    let utf16: Vec<u16> = QUOTE.encode_utf16().collect();
    assert_eq!(start, 0);
    assert_eq!(
        String::from_utf16(&utf16[start as usize..end as usize]).unwrap(),
        text,
        "offsets index the JS string"
    );
    assert!(text.starts_with("😀 The"), "{text:?}");
    assert_eq!(last["backward"], false);
    let r = last["rect"].as_array().unwrap();
    assert!(
        r[2].as_f64().unwrap() > 0.0,
        "a rect to hang a popover from"
    );
    assert_eq!(sel.len(), 1, "sent once, on release");

    // A click elsewhere clears it.
    let [ox, oy, ow, oh] = rect(&rt, "other").unwrap();
    click(&mut rt, ox + ow + 40.0, oy + oh + 40.0);
    let sel = named(&sent, "selection");
    assert_eq!(sel.last(), Some(&Value::Null), "{sel:?}");
}

#[test]
fn text_highlights_paint_and_report_presses() {
    let props = json!({
        "highlights": [
            { "start": 7, "end": 12, "id": "c1", "tone": "info" },
            { "start": 23, "end": 28, "id": "c2", "current": true },
        ]
    });
    let (mut rt, sent) = mounted(
        (480.0, 200.0),
        vec![rec(ROOT, Kind::Root, vec![TEXT]), text_node(props)],
    );
    let c1 = mark(&rt, "quote~c1").expect("highlight c1 is drawn");
    assert_eq!(c1.text.as_deref(), Some("quick"), "UTF-16 7..12");
    let c2 = mark(&rt, "quote~c2").expect("highlight c2 is drawn");
    assert_eq!(c2.text.as_deref(), Some("jumps"));

    let (x, y) = center(c2.visible);
    click(&mut rt, x, y);
    assert_eq!(named(&sent, "highlightPress"), vec![json!({ "id": "c2" })]);
    // Between highlights: nothing.
    let (x, y) = center(rect(&rt, "quote").unwrap());
    click(&mut rt, x - 200.0, y);
    assert_eq!(named(&sent, "highlightPress").len(), 1);
}

const DOC: &str = "# Notes\n\nThe **quick** fox and the quick dog.\n\n- a quick list\n";

fn md_node(props: Value) -> NodeRecord {
    let mut p = json!({ "source": DOC });
    p.as_object_mut()
        .unwrap()
        .extend(props.as_object().unwrap().clone());
    keyed(
        rec(
            MD,
            Kind::Registered {
                name: "kit.markdown".into(),
            },
            vec![],
        ),
        "doc",
        p,
        &["selection", "highlightPress", "find"],
    )
}

fn utf16_of(s: &str, sub: &str) -> (u32, u32) {
    let at = s.find(sub).unwrap();
    let start = s[..at].encode_utf16().count() as u32;
    (start, start + sub.encode_utf16().count() as u32)
}

#[test]
fn markdown_finds_highlights_and_reports_presses() {
    let (c_start, c_end) = utf16_of(DOC, "fox and");
    let props = json!({
        "find": { "query": "QUICK", "current": 1 },
        "highlights": [{ "start": c_start, "end": c_end, "id": "note-1", "tone": "info" }],
    });
    let (mut rt, sent) = mounted(
        (480.0, 320.0),
        vec![rec(ROOT, Kind::Root, vec![MD]), md_node(props)],
    );
    assert_eq!(
        named(&sent, "find"),
        vec![json!({ "query": "QUICK", "count": 3 })]
    );
    for i in 0..3 {
        let m = mark(&rt, &format!("doc~find-{i}")).expect("each match is drawn");
        assert_eq!(m.text.as_deref(), Some("quick"));
    }
    let note = mark(&rt, "doc~note-1").expect("the note is drawn");
    assert_eq!(note.text.as_deref(), Some("fox and"));

    let (x, y) = center(note.visible);
    click(&mut rt, x, y);
    let (x, y) = center(mark(&rt, "doc~find-2").unwrap().visible);
    click(&mut rt, x, y);
    assert_eq!(
        named(&sent, "highlightPress"),
        vec![json!({ "id": "note-1" }), json!({ "id": "find-2" })]
    );

    // The same find again sends nothing; a new query its count.
    let props = json!({ "find": { "query": "dog" } });
    apply(&mut rt, commit(2, vec![md_node(props)]));
    assert_eq!(
        named(&sent, "find").last(),
        Some(&json!({ "query": "dog", "count": 1 }))
    );
    assert!(mark(&rt, "doc~find-1").is_none());
}

#[test]
fn a_markdown_selection_is_a_source_range() {
    let (mut rt, sent) = mounted(
        (480.0, 320.0),
        vec![rec(ROOT, Kind::Root, vec![MD]), md_node(json!({}))],
    );
    // From the start of "The" in the paragraph (block 1) into the list item.
    let para = el(&rt, |e| {
        e.text
            .as_deref()
            .is_some_and(|t| t.starts_with("The quick"))
    })
    .expect("the paragraph");
    let item = el(&rt, |e| e.text.as_deref() == Some("a quick list")).expect("the list item");
    let from = (
        para.visible[0] + 1.0,
        para.visible[1] + para.visible[3] / 2.0,
    );
    let to = (
        item.visible[0] + 12.0,
        item.visible[1] + item.visible[3] / 2.0,
    );
    drag(&mut rt, from, to);
    let sel = named(&sent, "selection");
    let last = sel.last().expect("a selection event");
    let (start, end) = (
        last["start"].as_u64().unwrap(),
        last["end"].as_u64().unwrap(),
    );
    assert_eq!(start as u32, utf16_of(DOC, "The **").0, "{last}");
    let source = &DOC[start as usize..end as usize];
    assert!(source.starts_with("The **quick**"), "{source:?}");
    assert!(
        source.contains("- a"),
        "the range runs into the list: {source:?}"
    );
    let text = last["text"].as_str().unwrap();
    assert!(text.starts_with("The quick fox"), "drawn text: {text:?}");
    assert!(text.contains('\n'), "blocks join with newlines: {text:?}");
}

#[test]
fn popovers_hang_from_the_selection_and_from_a_highlight() {
    let (c_start, c_end) = utf16_of(DOC, "dog");
    let props = json!({ "highlights": [{ "start": c_start, "end": c_end, "id": "n" }] });
    let pop = |props: Value| keyed(rec(POP, Kind::Popover, vec![POP_TEXT]), "pop", props, &[]);
    let pop_text = NodeRecord {
        text: Some("Comment".into()),
        ..rec(POP_TEXT, Kind::Text, vec![])
    };
    let (mut rt, _) = mounted(
        (480.0, 320.0),
        vec![
            rec(ROOT, Kind::Root, vec![MD, POP]),
            md_node(props),
            pop(json!({ "anchor": "doc", "highlight": "n", "placement": "bottomStart", "gap": 0 })),
            pop_text,
        ],
    );
    let note = mark(&rt, "doc~n").unwrap().visible;
    let at = rect(&rt, "pop").expect("the popover is open");
    assert!(
        (at[0] - note[0]).abs() < 2.0 && (at[1] - (note[1] + note[3])).abs() < 2.0,
        "hangs under the highlight: {at:?} vs {note:?}"
    );

    apply(
        &mut rt,
        commit(
            2,
            vec![pop(
                json!({ "anchor": "doc", "selection": true, "placement": "topStart", "gap": 0 }),
            )],
        ),
    );
    let item = el(&rt, |e| e.text.as_deref() == Some("a quick list")).unwrap();
    let y = item.visible[1] + item.visible[3] / 2.0;
    drag(
        &mut rt,
        (item.visible[0] + 30.0, y),
        (item.visible[0] + 60.0, y),
    );
    assert!(rt.selection().is_some(), "something is selected");
    let at = rect(&rt, "pop").unwrap();
    let x = item.visible[0] + 30.0;
    assert!(
        (at[0] - x).abs() < 8.0 && (at[1] + at[3] - item.visible[1]).abs() < 4.0,
        "sits on the selection, not the document: {at:?} vs {item:?}"
    );
}

#[test]
fn requests_scroll_to_a_highlight_and_clear_the_selection() {
    let long: String = (0..60)
        .map(|i| format!("Paragraph {i}{}\n\n", if i == 50 { " needle" } else { "" }))
        .collect();
    let md = |src: &str| {
        keyed(
            rec(
                MD,
                Kind::Registered {
                    name: "kit.markdown".into(),
                },
                vec![],
            ),
            "doc",
            json!({ "source": src, "find": { "query": "needle" } }),
            &["selection"],
        )
    };
    let scroller = NodeRecord {
        style: serde_json::from_value(json!({ "scroll": "y", "h": 200, "w": "full" })).unwrap(),
        ..keyed(
            rec(OTHER, Kind::Col, vec![MD]),
            "scroller",
            Value::Null,
            &[],
        )
    };
    let (mut rt, sent) = mounted(
        (480.0, 240.0),
        vec![rec(ROOT, Kind::Root, vec![OTHER]), scroller, md(&long)],
    );
    let before = mark(&rt, "doc~find-0").unwrap();
    assert!(
        before.visible[3] <= 0.0 || before.visible[1] > 240.0,
        "starts out of view: {before:?}"
    );
    let mut c = commit(2, vec![]);
    c.requests.push(Request::ScrollToHighlight {
        node: MD,
        id: "find-0".into(),
        center: true,
    });
    apply(&mut rt, c);
    for _ in 0..60 {
        rt.frame(0.016);
    }
    let after = mark(&rt, "doc~find-0").unwrap();
    assert!(
        after.visible[3] > 0.0 && after.visible[1] > 0.0 && after.visible[1] < 200.0,
        "scrolled into view: {after:?}"
    );

    // Select a word, then clear it from JS: the element hears `null`.
    let (x, y) = center(after.visible);
    drag(&mut rt, (x - 60.0, y), (x, y));
    assert!(
        named(&sent, "selection")
            .last()
            .is_some_and(|s| !s.is_null())
    );
    let mut c = commit(3, vec![]);
    c.requests.push(Request::ClearSelection);
    apply(&mut rt, c);
    assert!(rt.selection().is_none());
    assert_eq!(named(&sent, "selection").last(), Some(&Value::Null));
}
