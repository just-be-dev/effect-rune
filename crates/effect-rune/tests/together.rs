//! The 0.3.0 features side by side: text wrapping defaults in the rich text and Kit breadth
//! controls, and the overlay layer shared by overlay registrations (`kit.sheet`) and
//! `h.popover`.

use std::sync::{Arc, Mutex};

use effect_rune::protocol::{Commit, Kind, Motion, NodeRecord, ROOT, Size, Style};
use effect_rune::{EffectView, Event, EventSender, Outbound, Registry};
use rune::{Cx, El, Env, Runtime};
use serde_json::{Value, json};

struct State {
    fx: EffectView<State>,
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

fn runtime() -> Runtime<State> {
    let sent: Arc<Mutex<Vec<Event>>> = Arc::default();
    let mut fx = EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx);
    fx.connect(EventSender::new(move |e| sent.lock().unwrap().push(e)));
    Runtime::new(State { fx }, view, (420.0, 480.0), Env::new(true, 1.0))
}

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

fn keyed(r: NodeRecord, key: &str, props: Value) -> NodeRecord {
    NodeRecord {
        key: Some(key.into()),
        props,
        ..r
    }
}

fn kit(id: u32, name: &str, key: &str, props: Value, children: Vec<u32>) -> NodeRecord {
    keyed(
        rec(id, Kind::Registered { name: name.into() }, children),
        key,
        props,
    )
}

fn text(id: u32, s: &str) -> NodeRecord {
    NodeRecord {
        text: Some(s.into()),
        ..rec(id, Kind::Text, vec![])
    }
}

fn mount(nodes: Vec<NodeRecord>) -> Runtime<State> {
    let mut rt = runtime();
    let c = Commit {
        seq: 1,
        upsert: nodes,
        drop: vec![],
        motion: Motion::Default,
        replies_to: None,
        requests: vec![],
    };
    rt.update(move |s, tx| s.fx.receive(Outbound::Commit(c), tx));
    for _ in 0..3 {
        rt.frame(0.016);
    }
    rt
}

/// A root holding a 160-wide column of `children` (ids from 2).
fn narrow(children: Vec<NodeRecord>) -> Vec<NodeRecord> {
    let mut col = rec(1, Kind::Col, children.iter().map(|c| c.id).collect());
    col.style.w = Some(Size::Points(160.0));
    let mut all = vec![rec(ROOT, Kind::Root, vec![1]), col];
    all.extend(children);
    all
}

const PROSE: &str = "the quick brown fox jumps over the lazy dog and keeps on running far away";

fn height_of(rt: &Runtime<State>, f: impl Fn(&rune::ElementInfo) -> bool) -> f32 {
    rt.elements()
        .iter()
        .filter(|e| f(e))
        .map(|e| e.rect[3])
        .fold(0.0, f32::max)
}

fn line_height(rt: &Runtime<State>) -> f32 {
    height_of(rt, |e| e.text.as_deref() == Some("short"))
}

#[test]
fn selectable_highlighted_text_still_wraps() {
    let mut t = keyed(
        text(3, PROSE),
        "prose",
        json!({ "selectable": true, "highlights": [{ "start": 4, "end": 9, "id": "h" }] }),
    );
    t.on = vec!["selection".into()];
    let rt = mount(narrow(vec![text(2, "short"), t]));
    let one = line_height(&rt);
    let h = height_of(&rt, |e| e.text.as_deref() == Some(PROSE));
    assert!(one > 0.0 && h >= one * 3.0, "{h} vs one line {one}");
}

#[test]
fn markdown_wraps_in_a_narrow_column() {
    let rt = mount(narrow(vec![
        text(2, "short"),
        kit(
            3,
            "kit.markdown",
            "md",
            json!({ "source": PROSE, "color": "textMuted", "linkColor": "accent" }),
            vec![],
        ),
    ]));
    let one = line_height(&rt);
    let h = height_of(&rt, |e| e.key.as_deref() == Some("md"));
    assert!(one > 0.0 && h >= one * 3.0, "{h} vs one line {one}");
}

#[test]
fn a_text_area_wraps_its_value() {
    let one_line = mount(narrow(vec![kit(
        2,
        "kit.textArea",
        "ta",
        json!({ "value": "x", "rows": 1, "maxRows": 10 }),
        vec![],
    )]));
    let long = mount(narrow(vec![kit(
        2,
        "kit.textArea",
        "ta",
        json!({ "value": PROSE, "rows": 1, "maxRows": 10 }),
        vec![],
    )]));
    let key = |e: &rune::ElementInfo| e.key.as_deref() == Some("ta");
    let (a, b) = (height_of(&one_line, key), height_of(&long, key));
    assert!(a > 0.0 && b > a * 1.5, "one line {a}, wrapped {b}");
}

#[test]
fn a_list_row_keeps_its_label_on_one_line() {
    let short = mount(narrow(vec![kit(
        2,
        "kit.listRow",
        "row",
        json!({ "label": "short" }),
        vec![],
    )]));
    let long = mount(narrow(vec![kit(
        2,
        "kit.listRow",
        "row",
        json!({ "label": PROSE }),
        vec![],
    )]));
    let key = |e: &rune::ElementInfo| e.key.as_deref() == Some("row");
    let (a, b) = (height_of(&short, key), height_of(&long, key));
    assert!(a > 0.0 && (a - b).abs() < 0.5, "short {a}, long {b}");
}

#[test]
fn a_sheet_and_a_popover_share_one_overlay_layer() {
    let rt = mount(vec![
        rec(ROOT, Kind::Root, vec![1, 2, 4]),
        keyed(text(1, "anchor"), "anchor", Value::Null),
        kit(
            2,
            "kit.sheet",
            "sheet",
            json!({ "open": true, "title": "Settings" }),
            vec![3],
        ),
        text(3, "sheet body"),
        keyed(
            rec(4, Kind::Popover, vec![5]),
            "pop",
            json!({ "anchor": "anchor" }),
        ),
        text(5, "popover body"),
    ]);
    let els = rt.elements();
    let texts: Vec<_> = els.iter().filter_map(|e| e.text.as_deref()).collect();
    assert!(texts.contains(&"sheet body"), "{texts:?}");
    assert!(texts.contains(&"popover body"), "{texts:?}");
    let roots = els
        .iter()
        .filter(|e| e.key.as_deref() == Some("kit-root"))
        .count();
    assert_eq!(roots, 1, "one overlay root");
}
