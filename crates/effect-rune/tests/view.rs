//! `EffectView::apply` and `view` against a headless Rune runtime, with a fake transport: the
//! test plays the JS side, sending commits and collecting events.

use std::sync::{Arc, Mutex};

use effect_rune::protocol::{Commit, Hello, Kind, Motion, NodeRecord, ROOT, Style, TextWrap, Wrap};
use effect_rune::{EffectView, Event, EventSender, Outbound, PROTOCOL_VERSION, Registry, Status};
use rune::{Cx, El, Env, Runtime};
use serde_json::json;

struct State {
    fx: EffectView<State>,
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

fn rec(id: u32, kind: Kind, children: Vec<u32>) -> NodeRecord {
    NodeRecord {
        id,
        kind,
        key: None,
        text: None,
        style: Style::default(),
        props: serde_json::Value::Null,
        on: vec![],
        children,
        rev: 0,
        live: vec![],
    }
}

fn text(id: u32, s: &str) -> NodeRecord {
    NodeRecord {
        text: Some(s.into()),
        ..rec(id, Kind::Text, vec![])
    }
}

fn button(id: u32, label: &str) -> NodeRecord {
    NodeRecord {
        key: Some("inc".into()),
        props: json!({ "label": label }),
        on: vec!["press".into()],
        ..rec(
            id,
            Kind::Registered {
                name: "kit.button".into(),
            },
            vec![],
        )
    }
}

fn commit(seq: u64, upsert: Vec<NodeRecord>, drop: Vec<u32>) -> Commit {
    Commit {
        seq,
        upsert,
        drop,
        motion: Motion::Default,
        replies_to: None,
        requests: vec![],
    }
}

type Sent = Arc<Mutex<Vec<Event>>>;

fn runtime() -> (Runtime<State>, Sent) {
    let sent: Sent = Arc::default();
    let sink = sent.clone();
    let mut fx = EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx);
    fx.connect(EventSender::new(move |e| sink.lock().unwrap().push(e)));
    let rt = Runtime::new(State { fx }, view, (400.0, 300.0), Env::new(true, 1.0));
    (rt, sent)
}

fn apply(rt: &mut Runtime<State>, c: Commit) {
    rt.update(move |s, tx| s.fx.receive(Outbound::Commit(c), tx));
    rt.frame(0.016);
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .collect()
}

fn first_tree() -> Commit {
    commit(
        1,
        vec![
            rec(ROOT, Kind::Root, vec![1]),
            rec(1, Kind::Col, vec![2, 3]),
            text(2, "hello"),
            button(3, "Count: 0"),
        ],
        vec![],
    )
}

#[test]
fn waits_for_the_first_commit_then_builds_the_tree() {
    let (mut rt, _) = runtime();
    rt.frame(0.0);
    assert_eq!(*rt.state.fx.status(), Status::Waiting);
    assert!(texts(&rt).is_empty());

    apply(&mut rt, first_tree());
    assert_eq!(*rt.state.fx.status(), Status::Running);
    assert_eq!(rt.state.fx.len(), 4);
    let t = texts(&rt);
    assert!(t.contains(&"hello".to_string()), "{t:?}");
    assert!(t.contains(&"Count: 0".to_string()), "{t:?}");
    assert!(rt.find("inc").is_some());
}

#[test]
fn an_update_bumps_the_node_and_its_ancestors_only() {
    let (mut rt, _) = runtime();
    apply(&mut rt, first_tree());
    let before = |id| rt.state.fx.version(id).unwrap();
    let (root, col, hello, btn) = (before(0), before(1), before(2), before(3));

    apply(&mut rt, commit(2, vec![button(3, "Count: 1")], vec![]));
    let fx = &rt.state.fx;
    assert!(fx.version(3).unwrap() > btn);
    assert!(fx.version(1).unwrap() > col);
    assert!(fx.version(0).unwrap() > root);
    assert_eq!(fx.version(2).unwrap(), hello, "a sibling keeps its memo");
    assert!(texts(&rt).contains(&"Count: 1".to_string()));
}

#[test]
fn drops_remove_nodes() {
    let (mut rt, _) = runtime();
    apply(&mut rt, first_tree());
    apply(
        &mut rt,
        commit(2, vec![rec(1, Kind::Col, vec![3])], vec![2]),
    );
    assert!(rt.state.fx.record(2).is_none());
    assert!(!texts(&rt).contains(&"hello".to_string()));
    assert_eq!(rt.state.fx.last_seq(), 2);
}

#[test]
fn pressing_a_kit_button_sends_press_to_js() {
    let (mut rt, sent) = runtime();
    apply(&mut rt, first_tree());
    let (x, y) = rt.find("inc").expect("button laid out");
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].node, 3);
    assert_eq!(sent[0].name, "press");
}

#[test]
fn events_js_does_not_listen_to_are_not_sent() {
    let (mut rt, sent) = runtime();
    let mut b = button(3, "Quiet");
    b.on.clear();
    apply(
        &mut rt,
        commit(1, vec![rec(ROOT, Kind::Root, vec![3]), b], vec![]),
    );
    let (x, y) = rt.find("inc").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn toggle_and_slider_decode_their_props() {
    let (mut rt, _) = runtime();
    let toggle = NodeRecord {
        key: Some("down".into()),
        props: json!({ "checked": true, "label": "Count down" }),
        on: vec!["change".into()],
        ..rec(
            1,
            Kind::Registered {
                name: "kit.toggle".into(),
            },
            vec![],
        )
    };
    let slider = NodeRecord {
        key: Some("step".into()),
        props: json!({ "value": 3, "min": 1, "max": 10, "step": 1 }),
        on: vec!["change".into()],
        ..rec(
            2,
            Kind::Registered {
                name: "kit.slider".into(),
            },
            vec![],
        )
    };
    apply(
        &mut rt,
        commit(
            1,
            vec![rec(ROOT, Kind::Root, vec![1, 2]), toggle, slider],
            vec![],
        ),
    );
    assert!(rt.find("down").is_some());
    assert!(rt.find("step").is_some());
    assert!(texts(&rt).contains(&"Count down".to_string()));
}

#[test]
fn bad_props_and_unknown_views_render_an_error_card() {
    let (mut rt, _) = runtime();
    let bad = NodeRecord {
        props: json!({ "label": 42 }),
        ..button(1, "")
    };
    let unknown = rec(
        2,
        Kind::Registered {
            name: "Nope".into(),
        },
        vec![],
    );
    apply(
        &mut rt,
        commit(
            1,
            vec![rec(ROOT, Kind::Root, vec![1, 2]), bad, unknown],
            vec![],
        ),
    );
    let t = texts(&rt);
    assert!(t.contains(&"Bad props for kit.button".to_string()), "{t:?}");
    assert!(t.contains(&"Unknown view".to_string()), "{t:?}");
}

#[test]
fn a_protocol_mismatch_fails_the_surface() {
    let (mut rt, _) = runtime();
    let hello = Hello {
        protocol: PROTOCOL_VERSION + 1,
        adapter: "9.9.9".into(),
    };
    rt.update(move |s, tx| s.fx.receive(Outbound::Hello(hello), tx));
    apply(&mut rt, first_tree());
    assert!(matches!(rt.state.fx.status(), Status::Failed(_)));
    assert!(texts(&rt).iter().any(|t| t.contains("speaks protocol")),);
}

#[test]
fn text_elements_join_their_text_children() {
    let (mut rt, _) = runtime();
    apply(
        &mut rt,
        commit(
            1,
            vec![
                rec(ROOT, Kind::Root, vec![1]),
                rec(1, Kind::Text, vec![2, 3]),
                text(2, "Count: "),
                text(3, "7"),
            ],
            vec![],
        ),
    );
    assert!(texts(&rt).contains(&"Count: 7".to_string()));
}

#[test]
fn commits_round_trip_through_json() {
    let c = first_tree();
    let json = serde_json::to_string(&c).unwrap();
    let back: Commit = serde_json::from_str(&json).unwrap();
    assert_eq!(c, back);
    // The adapter leaves defaults out.
    let minimal: Commit = serde_json::from_value(
        json!({ "seq": 1, "upsert": [{ "id": 0, "kind": { "_tag": "Root" } }], "drop": [] }),
    )
    .unwrap();
    assert_eq!(minimal.upsert[0].children, Vec::<u32>::new());
}

/// Heights of text elements in a 160-wide column, by the `wrap` / `lines` / `truncate` they ask for.
fn text_heights(styles: Vec<(&str, Style)>) -> Vec<f32> {
    let (mut rt, _) = runtime();
    let mut nodes = vec![rec(ROOT, Kind::Root, vec![1])];
    let mut col = rec(1, Kind::Col, (2..2 + styles.len() as u32).collect());
    col.style.w = Some(effect_rune::protocol::Size::Points(160.0));
    nodes.push(col);
    for (i, (content, style)) in styles.iter().enumerate() {
        nodes.push(NodeRecord {
            style: style.clone(),
            ..text(2 + i as u32, content)
        });
    }
    apply(&mut rt, commit(1, nodes, vec![]));
    styles
        .iter()
        .map(|(content, _)| {
            let e = rt
                .elements()
                .into_iter()
                .find(|e| e.text.as_deref() == Some(content))
                .expect("text laid out");
            e.rect[3]
        })
        .collect()
}

fn with(f: impl FnOnce(&mut Style)) -> Style {
    let mut s = Style::default();
    f(&mut s);
    s
}

const PROSE: &str = "the quick brown fox jumps over the lazy dog and keeps on running far away";
const PATH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn text_wraps_to_its_container_by_default() {
    let one = text_heights(vec![("short", Style::default())])[0];
    let h = text_heights(vec![
        (PROSE, Style::default()),
        (
            PROSE.trim_end_matches('y'),
            with(|s| s.wrap = Some(Wrap::Text(TextWrap::None))),
        ),
        (
            "the quick brown fox jumps over the lazy dog and keeps on running far awa",
            with(|s| s.wrap = Some(Wrap::Flag(false))),
        ),
        (
            "the quick brown fox jumps over the lazy dog and keeps on running far aw",
            with(|s| s.lines = Some(2)),
        ),
        (
            "the quick brown fox jumps over the lazy dog and keeps on running far a",
            with(|s| s.truncate = Some(true)),
        ),
    ]);
    assert!(
        h[0] >= one * 3.0,
        "wrapped prose is several lines: {h:?} vs {one}"
    );
    assert!(
        (h[1] - one).abs() < 0.5,
        "wrap none is one line: {h:?} vs {one}"
    );
    assert!(
        (h[2] - one).abs() < 0.5,
        "wrap false is one line: {h:?} vs {one}"
    );
    assert!(
        (h[3] - one * 2.0).abs() < 1.0,
        "lines: 2 clamps to two lines: {h:?} vs {one}"
    );
    assert!(
        (h[4] - one).abs() < 0.5,
        "truncate is one line: {h:?} vs {one}"
    );
}

#[test]
fn wrap_anywhere_breaks_inside_long_words() {
    let one = text_heights(vec![("short", Style::default())])[0];
    let h = text_heights(vec![
        (PATH, with(|s| s.wrap = Some(Wrap::Text(TextWrap::Word)))),
        (
            &PATH[2..],
            with(|s| s.wrap = Some(Wrap::Text(TextWrap::Anywhere))),
        ),
    ]);
    assert!(
        h[0] <= one + 0.5,
        "a word wider than the line stays on one line: {h:?} vs {one}"
    );
    assert!(
        h[1] >= one * 2.0,
        "anywhere breaks the hash across lines: {h:?} vs {one}"
    );
}

#[test]
fn wrap_decodes_as_flag_or_mode() {
    let s: Style = serde_json::from_value(json!({ "wrap": "anywhere", "color": "fg" })).unwrap();
    assert_eq!(s.wrap, Some(Wrap::Text(TextWrap::Anywhere)));
    let s: Style = serde_json::from_value(json!({ "wrap": true })).unwrap();
    assert_eq!(s.wrap, Some(Wrap::Flag(true)));
    assert!(serde_json::from_value::<Style>(json!({ "wrap": "sideways" })).is_err());
}

/// A col filled with the `accent` token, under the root.
fn accent_tree() -> Commit {
    let accent = Style {
        fill: Some(serde_json::from_value(json!("accent")).unwrap()),
        ..Style::default()
    };
    let col = NodeRecord {
        key: Some("swatch".into()),
        style: accent,
        ..rec(1, Kind::Col, vec![2])
    };
    commit(
        1,
        vec![rec(ROOT, Kind::Root, vec![1]), col, text(2, "hi")],
        vec![],
    )
}

fn swatch(rt: &Runtime<State>) -> rune::Color {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("swatch"))
        .expect("swatch")
        .fill
}

#[test]
fn set_theme_restyles_nodes_that_did_not_change() {
    let (mut rt, _) = runtime();
    apply(&mut rt, accent_tree());
    let before = swatch(&rt);
    let red = rune::color::hex("#e53935").unwrap();
    rt.update(move |s, _| {
        s.fx.set_theme(move |dark| {
            let mut kit = rune_kit::Kit::neutral(dark);
            kit.c.bg_accent = red;
            kit
        })
    });
    for _ in 0..60 {
        rt.frame(0.016);
    }
    let after = swatch(&rt);
    assert!(before.b > before.r, "neutral's accent is blue: {before:?}");
    assert!(
        after.r > 0.5 && after.r > after.b * 4.0,
        "the accent fill follows the new theme: {after:?}"
    );
}
