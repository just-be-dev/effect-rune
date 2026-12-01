//! Text inputs across the thread boundary (docs/DESIGN.md section 4.3), focus and scroll
//! requests, and app registrations, against a headless Rune runtime. The test plays the JS side:
//! it collects the `change` events typing sends and answers them with commits, late or out of
//! order, the way a slow Model would.

use std::sync::{Arc, Mutex};

use effect_rune::protocol::{Commit, Kind, Motion, NodeRecord, ROOT, Request, Style};
use effect_rune::{
    EffectView, Emit, Event, EventSender, Outbound, Registration, Registry, TextState,
};
use rune::{Cx, El, Env, Ime, Key, KeyEvent, Runtime, col, text};
use rune_kit::{Kit, TextInput};
use serde::{Deserialize, Serialize};
use serde_json::json;

struct State {
    fx: EffectView<State>,
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

type Sent = Arc<Mutex<Vec<Event>>>;

fn runtime_with(registry: Registry<State>) -> (Runtime<State>, Sent) {
    let sent: Sent = Arc::default();
    let sink = sent.clone();
    let mut fx = EffectView::new(registry, |s: &mut State| &mut s.fx);
    fx.connect(EventSender::new(move |e| sink.lock().unwrap().push(e)));
    let rt = Runtime::new(State { fx }, view, (420.0, 320.0), Env::new(true, 1.0));
    (rt, sent)
}

fn runtime() -> (Runtime<State>, Sent) {
    runtime_with(Registry::kit())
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

const FIELD: u32 = 1;

/// The text field node as JS writes it: `value` and the latest input revision JS has seen.
fn field(value: &str, rev: u32) -> NodeRecord {
    NodeRecord {
        key: Some("name".into()),
        props: json!({ "value": value, "placeholder": "Name" }),
        on: vec!["change".into(), "submit".into()],
        rev,
        ..rec(
            FIELD,
            Kind::Registered {
                name: "kit.textField".into(),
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

/// Mounts a root with the field, focused.
fn mounted(value: &str) -> (Runtime<State>, Sent) {
    let (mut rt, sent) = runtime();
    let mut c = commit(1, vec![rec(ROOT, Kind::Root, vec![FIELD]), field(value, 0)]);
    c.requests.push(Request::Focus {
        node: FIELD,
        ring: false,
    });
    apply(&mut rt, c);
    rt.frame(0.016);
    assert!(rt.has_focus(), "the focus request reached the field");
    (rt, sent)
}

fn shown(rt: &Runtime<State>) -> String {
    rt.state
        .fx
        .input(FIELD)
        .map(|(e, _)| e.text.clone())
        .unwrap_or_default()
}

fn typed(rt: &mut Runtime<State>, s: &str) {
    for ch in s.chars() {
        rt.key(KeyEvent::from(Key::Text(ch.to_string())));
        rt.frame(0.016);
    }
}

/// The `change` events sent so far: (text, rev).
fn changes(sent: &Sent) -> Vec<(String, u32)> {
    sent.lock()
        .unwrap()
        .iter()
        .filter(|e| e.name == "change")
        .map(|e| (e.payload.as_str().unwrap_or_default().to_owned(), e.rev))
        .collect()
}

#[test]
fn typing_sends_each_edit_with_a_rising_revision() {
    let (mut rt, sent) = mounted("");
    typed(&mut rt, "abc");
    assert_eq!(shown(&rt), "abc");
    assert_eq!(
        changes(&sent),
        vec![("a".into(), 1), ("ab".into(), 2), ("abc".into(), 3)]
    );
}

#[test]
fn late_replies_never_undo_newer_typing() {
    let (mut rt, sent) = mounted("");
    typed(&mut rt, "abc");
    // The Model answers each edit after all three were typed, in order.
    let mut seq = 2;
    for (text, rev) in changes(&sent) {
        apply(&mut rt, commit(seq, vec![field(&text, rev)]));
        seq += 1;
        if rev < 3 {
            assert_eq!(shown(&rt), "abc", "a reply to rev {rev} is stale");
        }
    }
    assert_eq!(shown(&rt), "abc");
    // A record written before any edit (rev 0), say by an unrelated re-render, is stale too.
    apply(&mut rt, commit(seq, vec![field("", 0)]));
    assert_eq!(shown(&rt), "abc");
    // More typing continues from the latest text and revision.
    typed(&mut rt, "d");
    assert_eq!(changes(&sent).last(), Some(&("abcd".into(), 4)));
}

#[test]
fn replies_out_of_order_are_sorted_by_revision() {
    let (mut rt, sent) = mounted("");
    typed(&mut rt, "hey");
    let c = changes(&sent);
    // The newest reply first, then older ones: only the newest is taken.
    apply(&mut rt, commit(2, vec![field(&c[2].0, c[2].1)]));
    apply(&mut rt, commit(3, vec![field(&c[0].0, c[0].1)]));
    apply(&mut rt, commit(4, vec![field(&c[1].0, c[1].1)]));
    assert_eq!(shown(&rt), "hey");
}

#[test]
fn typing_between_replies_keeps_every_character() {
    let (mut rt, sent) = mounted("");
    // Type, answer the first edit late, keep typing, answer in batches: the text is always
    // exactly what was typed.
    let mut seq = 2;
    let word = "the quick brown fox";
    for (i, ch) in word.chars().enumerate() {
        typed(&mut rt, &ch.to_string());
        if i % 3 == 2 {
            // Answer an edit from two keystrokes ago.
            let c = changes(&sent);
            let (text, rev) = c[c.len() - 3].clone();
            apply(&mut rt, commit(seq, vec![field(&text, rev)]));
            seq += 1;
        }
        let so_far = &word[..i + ch.len_utf8()];
        assert_eq!(shown(&rt), so_far, "after typing {so_far:?}");
    }
    let revs: Vec<u32> = changes(&sent).iter().map(|c| c.1).collect();
    assert_eq!(revs, (1..=word.len() as u32).collect::<Vec<_>>());
}

#[test]
fn the_model_rejects_or_reformats_the_latest_edit() {
    let (mut rt, sent) = mounted("");
    typed(&mut rt, "abc");
    // The Model upper-cases: its answer to the latest edit replaces the text.
    apply(&mut rt, commit(2, vec![field("ABC", 3)]));
    assert_eq!(shown(&rt), "ABC");
    // Typing goes on at the caret, which stayed at the end.
    typed(&mut rt, "d");
    assert_eq!(shown(&rt), "ABCd");
    // The Model rejects the edit (a length limit): the text goes back to its value.
    let (_, rev) = changes(&sent).last().cloned().unwrap();
    apply(&mut rt, commit(3, vec![field("ABC", rev)]));
    assert_eq!(shown(&rt), "ABC");
}

#[test]
fn the_caret_is_clamped_into_a_shorter_value() {
    let (mut rt, sent) = mounted("");
    typed(&mut rt, "hello");
    rt.key(KeyEvent::from(Key::Left));
    rt.key(KeyEvent::from(Key::Left));
    rt.frame(0.016);
    let (edit, _) = rt.state.fx.input(FIELD).unwrap();
    assert_eq!((edit.anchor, edit.focus), (3, 3));
    let rev = changes(&sent).last().unwrap().1;
    apply(&mut rt, commit(2, vec![field("hi", rev)]));
    let (edit, _) = rt.state.fx.input(FIELD).unwrap();
    assert_eq!(edit.text, "hi");
    assert!(edit.focus <= 2 && edit.anchor <= 2, "{edit:?}");
}

#[test]
fn the_model_sets_the_value_while_the_user_is_idle() {
    let (mut rt, sent) = mounted("draft");
    assert_eq!(shown(&rt), "draft");
    // A Clear button in the app: no edit since, so the new value applies at the same rev.
    apply(&mut rt, commit(2, vec![field("", 0)]));
    assert_eq!(shown(&rt), "");
    typed(&mut rt, "x");
    assert_eq!(changes(&sent), vec![("x".into(), 1)]);
}

#[test]
fn composition_stays_local_until_committed() {
    let (mut rt, sent) = mounted("");
    rt.ime(Ime::Preedit("に".into(), Some((0, 3)), vec![]));
    rt.frame(0.016);
    // A commit during composition does not fight the input method.
    apply(&mut rt, commit(2, vec![field("", 0)]));
    rt.ime(Ime::Commit("日".into()));
    rt.frame(0.016);
    assert_eq!(shown(&rt), "日");
    assert_eq!(changes(&sent).last(), Some(&("日".into(), 1)));
}

#[test]
fn submit_is_sent_on_return() {
    let (mut rt, sent) = mounted("");
    typed(&mut rt, "ok");
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    assert!(sent.lock().unwrap().iter().any(|e| e.name == "submit"));
}

#[test]
fn a_dropped_field_forgets_its_text() {
    let (mut rt, _) = mounted("");
    typed(&mut rt, "gone");
    let mut c = commit(2, vec![rec(ROOT, Kind::Root, vec![])]);
    c.drop.push(FIELD);
    apply(&mut rt, c);
    assert!(rt.state.fx.input(FIELD).is_none());
    // The same id coming back is a new field with JS's value.
    apply(
        &mut rt,
        commit(
            3,
            vec![rec(ROOT, Kind::Root, vec![FIELD]), field("fresh", 0)],
        ),
    );
    assert_eq!(shown(&rt), "fresh");
}

#[test]
fn blur_requests_take_focus_away() {
    let (mut rt, _) = mounted("");
    let mut c = commit(2, vec![]);
    c.requests.push(Request::Blur);
    apply(&mut rt, c);
    rt.frame(0.016);
    assert!(!rt.has_focus());
}

#[test]
fn scroll_requests_move_a_scroll_container() {
    let (mut rt, _) = runtime();
    let rows: Vec<NodeRecord> = (10..40)
        .map(|i| NodeRecord {
            key: Some(format!("row{i}")),
            text: Some(format!("Row {i}")),
            style: Style {
                h: Some(effect_rune::protocol::Size::Points(30.0)),
                ..Style::default()
            },
            ..rec(i, Kind::Text, vec![])
        })
        .collect();
    let list = NodeRecord {
        key: Some("list".into()),
        style: Style {
            h: Some(effect_rune::protocol::Size::Points(120.0)),
            scroll: Some(effect_rune::protocol::Scroll::Y),
            ..Style::default()
        },
        ..rec(1, Kind::Col, (10..40).collect())
    };
    let mut upsert = vec![rec(ROOT, Kind::Root, vec![1]), list];
    upsert.extend(rows);
    apply(&mut rt, commit(1, upsert));
    assert_eq!(rt.scroll_at_bottom("list"), Some(false));
    let mut c = commit(2, vec![]);
    c.requests.push(Request::ScrollToBottom { node: 1 });
    apply(&mut rt, c);
    for _ in 0..60 {
        rt.frame(0.016);
    }
    assert_eq!(rt.scroll_at_bottom("list"), Some(true));
}

// An app registration with a typed event, as in docs/DESIGN.md section 5.

#[derive(Deserialize)]
struct PickerProps {
    options: Vec<String>,
    selected: usize,
}

#[derive(Serialize)]
#[serde(tag = "_tag")]
enum PickerEvent {
    Selected { index: usize },
}

fn picker() -> Registration<State> {
    Registration::leaf(
        "PresetPicker",
        |p: &PickerProps, emit: Emit<PickerEvent>, kit: &Kit| {
            let mut row = rune::row().gap(4.0);
            for (i, o) in p.options.iter().enumerate() {
                let emit = emit.clone();
                let label = if i == p.selected {
                    format!("[{o}]")
                } else {
                    o.clone()
                };
                row = row.child(
                    rune_kit::Button::new(label)
                        .on_press_tx(move |_: &mut State, tx| {
                            emit.send_tx("event", PickerEvent::Selected { index: i }, tx)
                        })
                        .build(kit)
                        .key(format!("opt{i}")),
                );
            }
            row
        },
    )
}

fn card() -> Registration<State> {
    Registration::container("Card", |p: &CardProps, _: Emit, kit: &Kit, kids| {
        col()
            .padding(12.0)
            .fill(kit.c.layer_01)
            .child(text(p.title.clone()))
            .children(kids)
    })
}

#[derive(Deserialize)]
struct CardProps {
    title: String,
}

/// A registration's own text input, bound with [`TextState`] as `kit.textField` is.
fn search() -> Registration<State> {
    Registration::text_input(
        "Search",
        |_: &serde_json::Value, field: TextState<'_, State>, _: Emit, kit: &Kit| {
            TextInput::new(field.edit())
                .on_edit(field.access())
                .on_change(field.on_change())
                .build(kit)
        },
    )
}

#[test]
fn app_registrations_build_and_send_typed_events() {
    let registry = Registry::kit().with(picker()).with(card()).with(search());
    let (mut rt, sent) = runtime_with(registry);
    let picker = NodeRecord {
        props: json!({ "options": ["Small", "Large"], "selected": 0 }),
        on: vec!["event".into()],
        ..rec(
            3,
            Kind::Registered {
                name: "PresetPicker".into(),
            },
            vec![],
        )
    };
    let card = NodeRecord {
        props: json!({ "title": "Presets" }),
        ..rec(
            2,
            Kind::Registered {
                name: "Card".into(),
            },
            vec![3, 4],
        )
    };
    let search = NodeRecord {
        key: Some("search".into()),
        props: json!({ "value": "find me" }),
        on: vec!["change".into()],
        ..rec(
            4,
            Kind::Registered {
                name: "Search".into(),
            },
            vec![],
        )
    };
    apply(
        &mut rt,
        commit(
            1,
            vec![rec(ROOT, Kind::Root, vec![2]), card, picker, search],
        ),
    );
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.contains(&"Presets".into()), "{texts:?}");
    assert!(texts.contains(&"[Small]".into()), "{texts:?}");
    assert_eq!(rt.state.fx.input(4).unwrap().0.text, "find me");

    let (x, y) = rt.find("opt1").expect("option laid out");
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].name, "event");
    assert_eq!(sent[0].payload, json!({ "_tag": "Selected", "index": 1 }));
}

#[test]
fn the_error_card_registration_shows_title_and_message() {
    let (mut rt, _) = runtime();
    let card = NodeRecord {
        props: json!({ "title": "Settings failed", "message": "Error: boom\n    at load" }),
        ..rec(
            1,
            Kind::Registered {
                name: "kit.errorCard".into(),
            },
            vec![],
        )
    };
    apply(
        &mut rt,
        commit(1, vec![rec(ROOT, Kind::Root, vec![1]), card]),
    );
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.contains(&"Settings failed".into()), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("Error: boom")), "{texts:?}");
}
