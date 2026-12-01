//! Motion (docs/DESIGN.md section 4.7) through a headless Rune runtime: per-node `enter`, `exit`,
//! `layout` and `matched` styles, the commit's `Motion`, and `Live` bindings. The test plays the
//! JS side, sending commits.

use effect_rune::protocol::{
    Commit, Kind, LiveBinding, LiveProp, Motion, NodeRecord, ROOT, Size, SpringSpec, Style,
};
use effect_rune::{EffectView, Lives, Outbound, Registry};
use rune::runtime::ElementInfo;
use rune::{Cx, El, Env, Runtime};

struct State {
    fx: EffectView<State>,
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

fn boxed(id: u32, key: &str, style: Style) -> NodeRecord {
    NodeRecord {
        id,
        kind: Kind::Box,
        key: Some(key.into()),
        text: None,
        style: Style {
            w: Some(Size::Points(80.0)),
            h: Some(Size::Points(40.0)),
            ..style
        },
        props: serde_json::Value::Null,
        on: vec![],
        children: vec![],
        rev: 0,
        live: vec![],
    }
}

fn layout(id: u32, kind: Kind, children: Vec<u32>) -> NodeRecord {
    NodeRecord {
        key: None,
        children,
        ..boxed(id, "", Style::default())
    }
    .with_kind(kind)
}

trait WithKind {
    fn with_kind(self, kind: Kind) -> Self;
}

impl WithKind for NodeRecord {
    fn with_kind(self, kind: Kind) -> Self {
        NodeRecord {
            kind,
            style: Style::default(),
            ..self
        }
    }
}

fn commit(seq: u64, motion: Motion, upsert: Vec<NodeRecord>, drop: Vec<u32>) -> Commit {
    Commit {
        seq,
        upsert,
        drop,
        motion,
        replies_to: None,
        requests: vec![],
    }
}

fn runtime(lives: Option<Lives>) -> Runtime<State> {
    let mut fx = EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx);
    if let Some(l) = lives {
        fx.connect_lives(l);
    }
    Runtime::new(State { fx }, view, (400.0, 400.0), Env::new(true, 1.0))
}

fn apply(rt: &mut Runtime<State>, c: Commit) {
    rt.update(move |s, tx| s.fx.receive(Outbound::Commit(c), tx));
    rt.frame(0.016);
}

fn settle(rt: &mut Runtime<State>) {
    for _ in 0..120 {
        rt.frame(0.016);
    }
}

fn el(rt: &Runtime<State>, key: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn exiting(rt: &Runtime<State>, key: &str) -> bool {
    rt.elements()
        .into_iter()
        .any(|e| e.exiting && e.key.as_deref() == Some(key))
}

/// A root column holding `children`.
fn tree(children: Vec<u32>) -> Vec<NodeRecord> {
    vec![
        layout(ROOT, Kind::Root, vec![1]),
        layout(1, Kind::Col, children),
    ]
}

fn fading(id: u32, key: &str) -> NodeRecord {
    boxed(
        id,
        key,
        Style {
            enter: Some("fade".into()),
            exit: Some("fade".into()),
            ..Style::default()
        },
    )
}

#[test]
fn enter_and_exit_play_on_an_animated_commit() {
    let mut rt = runtime(None);
    let mut up = tree(vec![]);
    apply(&mut rt, commit(1, Motion::Default, up.clone(), vec![]));

    up = tree(vec![2]);
    up.push(fading(2, "a"));
    apply(&mut rt, commit(2, Motion::Animated, up, vec![]));
    let o = el(&rt, "a").expect("mounted").opacity;
    assert!(o < 1.0, "fading in: {o}");
    settle(&mut rt);
    assert_eq!(el(&rt, "a").unwrap().opacity, 1.0);

    apply(&mut rt, commit(3, Motion::Animated, tree(vec![]), vec![2]));
    assert!(el(&rt, "a").is_none(), "gone for lookups");
    assert!(exiting(&rt, "a"), "but still fading out");
    settle(&mut rt);
    assert!(!exiting(&rt, "a"));
}

#[test]
fn an_instant_commit_skips_transitions() {
    let mut rt = runtime(None);
    apply(&mut rt, commit(1, Motion::Default, tree(vec![]), vec![]));
    let mut up = tree(vec![2]);
    up.push(fading(2, "a"));
    apply(&mut rt, commit(2, Motion::Instant, up, vec![]));
    assert_eq!(el(&rt, "a").unwrap().opacity, 1.0, "no fade in");
    apply(&mut rt, commit(3, Motion::Instant, tree(vec![]), vec![2]));
    assert!(!exiting(&rt, "a"), "no fade out");
}

/// Inserts a 40-point row above the node `moving` (with `layout`) on a spring commit; returns
/// its frame before, and its element on the commit's first frame.
fn push_down(layout: Option<bool>) -> ([f32; 4], ElementInfo, Runtime<State>) {
    let mut rt = runtime(None);
    let moving = boxed(
        3,
        "moving",
        Style {
            layout,
            ..Style::default()
        },
    );
    let mut up = tree(vec![3]);
    up.push(moving);
    apply(&mut rt, commit(1, Motion::Default, up, vec![]));
    settle(&mut rt);
    let before = el(&rt, "moving").unwrap().rect;
    let mut up = tree(vec![2, 3]);
    up.push(boxed(2, "above", Style::default()));
    let spring = Motion::Spring {
        duration: 0.4,
        bounce: 0.0,
    };
    apply(&mut rt, commit(2, spring, up, vec![]));
    let e = el(&rt, "moving").unwrap();
    assert_eq!(e.target[1], before[1] + 40.0, "laid out below the new row");
    (before, e, rt)
}

#[test]
fn an_animated_commit_springs_nodes_to_their_new_place() {
    let (_, e, mut rt) = push_down(None);
    assert!(e.rect[1] < e.target[1], "still on its way: {e:?}");
    settle(&mut rt);
    let e = el(&rt, "moving").unwrap();
    assert_eq!(e.rect, e.target);
}

#[test]
fn layout_false_lands_a_node_at_once() {
    let (_, e, _) = push_down(Some(false));
    assert_eq!(e.rect, e.target, "no spring: {e:?}");
}

#[test]
fn matched_nodes_fly_from_the_old_place_to_the_new() {
    let mut rt = runtime(None);
    let card = |id, key: &str| {
        boxed(
            id,
            key,
            Style {
                matched: Some("card".into()),
                ..Style::default()
            },
        )
    };
    // The card sits at the top, then a different node with the same id appears lower down.
    let mut up = tree(vec![2]);
    up.push(card(2, "small"));
    apply(&mut rt, commit(1, Motion::Default, up, vec![]));
    settle(&mut rt);
    let from = el(&rt, "small").unwrap().rect;

    let mut up = tree(vec![4, 5, 3]);
    up.push(boxed(4, "spacer1", Style::default()));
    up.push(boxed(5, "spacer2", Style::default()));
    up.push(card(3, "large"));
    apply(&mut rt, commit(2, Motion::Animated, up, vec![2]));
    let e = el(&rt, "large").expect("the new card");
    assert_eq!(e.target[1], from[1] + 80.0);
    assert!(
        e.rect[1] < e.target[1],
        "starts from the old card's place: {e:?}, from {from:?}"
    );
    settle(&mut rt);
    let e = el(&rt, "large").unwrap();
    assert_eq!(e.rect, e.target);
}

#[test]
fn live_bindings_move_paint_without_a_commit() {
    let lives = Lives::new();
    let mut rt = runtime(Some(lives.clone()));
    let mut dot = boxed(2, "dot", Style::default());
    dot.live = vec![
        LiveBinding {
            prop: LiveProp::Opacity,
            live: "pulse".into(),
            smooth: None,
        },
        LiveBinding {
            prop: LiveProp::Scale,
            live: "grow".into(),
            smooth: Some(SpringSpec {
                duration: 0.3,
                bounce: 0.0,
            }),
        },
    ];
    let mut up = tree(vec![2]);
    up.push(dot);
    apply(&mut rt, commit(1, Motion::Default, up, vec![]));
    let e = el(&rt, "dot").unwrap();
    assert_eq!((e.opacity, e.scale), (1.0, 1.0), "unset values rest");

    // Set from "another thread", no commit: the next frame shows it.
    lives.set_number("pulse", 0.4).unwrap();
    lives.set_number("grow", 2.0).unwrap();
    rt.frame(0.016);
    let e = el(&rt, "dot").unwrap();
    assert!(
        (e.opacity - 0.4).abs() < 1e-4,
        "opacity lands: {}",
        e.opacity
    );
    assert!(
        e.scale > 1.0 && e.scale < 2.0,
        "scale eases in: {}",
        e.scale
    );
    settle(&mut rt);
    assert!((el(&rt, "dot").unwrap().scale - 2.0).abs() < 1e-3);
    assert_eq!(rt.state.fx.last_seq(), 1, "nothing was committed");

    assert!(
        lives.set_point("pulse", [1.0, 2.0]).is_err(),
        "kinds are fixed"
    );
}
