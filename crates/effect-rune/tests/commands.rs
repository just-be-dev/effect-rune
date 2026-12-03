//! Shortcuts and menus (docs/DESIGN.md section 4.8) against a headless Rune runtime whose window
//! `on_key` is `EffectView::on_key`. The test plays the JS side: it commits the records and reads
//! the events the keys send.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use effect_rune::protocol::{Commit, Kind, Motion, NodeRecord, ROOT, Request, Style};
use effect_rune::{EffectView, Event, EventSender, MenuEntry, Outbound, Registry};
use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime};
use serde_json::{Value, json};

struct State {
    fx: EffectView<State>,
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

type Sent = Arc<Mutex<Vec<Event>>>;

fn runtime() -> (Runtime<State>, Sent) {
    let sent: Sent = Arc::default();
    let sink = sent.clone();
    let mut fx = EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx);
    fx.connect(EventSender::new(move |e| sink.lock().unwrap().push(e)));
    let mut rt = Runtime::new(State { fx }, view, (420.0, 320.0), Env::new(true, 1.0));
    rt.on_key = Some(|s, ev, tx| s.fx.on_key(ev, tx));
    (rt, sent)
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

fn with(kind: Kind, id: u32, props: Value, on: &str) -> NodeRecord {
    NodeRecord {
        props,
        on: vec![on.into()],
        ..rec(id, kind, vec![])
    }
}

fn shortcut(id: u32, props: Value) -> NodeRecord {
    with(Kind::Shortcut, id, props, "fire")
}

fn item(id: u32, props: Value) -> NodeRecord {
    with(Kind::MenuItem, id, props, "select")
}

fn menu(id: u32, props: Value, children: Vec<u32>) -> NodeRecord {
    NodeRecord {
        props,
        ..rec(id, Kind::Menu, children)
    }
}

fn field(id: u32, key: &str) -> NodeRecord {
    NodeRecord {
        key: Some(key.into()),
        props: json!({ "value": "" }),
        on: vec!["change".into()],
        ..rec(
            id,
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
    rt.frame(0.016);
}

fn focus(rt: &mut Runtime<State>, seq: u64, node: u32) {
    let mut c = commit(seq, vec![]);
    c.requests.push(Request::Focus { node, ring: false });
    apply(rt, c);
    assert!(rt.has_focus(), "the focus request reached node {node}");
}

/// ⌘/Ctrl plus `c` (with Shift when `shift`), as the platform reports it.
fn chord(c: char, shift: bool, alt: bool) -> KeyEvent {
    KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            cmd: true,
            shift,
            alt,
            ..Mods::default()
        },
    }
}

fn press(rt: &mut Runtime<State>, ev: KeyEvent) {
    rt.key(ev);
    rt.frame(0.016);
}

fn typed(rt: &mut Runtime<State>, s: &str) {
    for ch in s.chars() {
        press(rt, KeyEvent::from(Key::Text(ch.to_string())));
    }
}

/// The (node, event) pairs sent other than text `change`s, and forgets them.
fn fired(sent: &Sent) -> Vec<(u32, String)> {
    let mut sent = sent.lock().unwrap();
    let out = sent
        .iter()
        .filter(|e| e.name != "change")
        .map(|e| (e.node, e.name.clone()))
        .collect();
    sent.clear();
    out
}

fn fire(node: u32) -> Vec<(u32, String)> {
    vec![(node, "fire".into())]
}

fn select(node: u32) -> Vec<(u32, String)> {
    vec![(node, "select".into())]
}

#[test]
fn a_shortcut_fires_on_its_chord_only() {
    let (mut rt, sent) = runtime();
    apply(
        &mut rt,
        commit(
            1,
            vec![
                rec(ROOT, Kind::Root, vec![1, 2, 3]),
                shortcut(1, json!({ "keys": "mod+f" })),
                shortcut(2, json!({ "keys": "mod+shift+f" })),
                shortcut(3, json!({ "keys": ["mod+r", "f5"] })),
            ],
        ),
    );
    press(&mut rt, chord('f', false, false));
    assert_eq!(fired(&sent), fire(1));
    press(&mut rt, chord('f', true, false));
    assert_eq!(fired(&sent), fire(2), "⇧⌘F is not ⌘F");
    press(&mut rt, chord('r', false, false));
    press(&mut rt, KeyEvent::from(Key::Function(5)));
    assert_eq!(
        fired(&sent),
        [fire(3), fire(3)].concat(),
        "either alternative"
    );
    typed(&mut rt, "f");
    press(&mut rt, chord('f', false, true));
    assert_eq!(fired(&sent), vec![], "plain f and ⌥⌘F fire nothing");
}

#[test]
fn a_focused_field_keeps_its_typing_and_editing_chords() {
    let (mut rt, sent) = runtime();
    apply(
        &mut rt,
        commit(
            1,
            vec![
                rec(ROOT, Kind::Root, vec![1, 2, 3, 4]),
                field(1, "draft"),
                shortcut(2, json!({ "keys": "mod+f" })),
                shortcut(3, json!({ "keys": "/" })),
                shortcut(4, json!({ "keys": "mod+a" })),
            ],
        ),
    );
    // Nothing focused: the window hears keys first.
    typed(&mut rt, "/");
    assert_eq!(fired(&sent), fire(3));
    focus(&mut rt, 2, 1);
    typed(&mut rt, "a/b");
    let text = rt.state.fx.input(1).map(|(e, _)| e.text.clone());
    assert_eq!(text.as_deref(), Some("a/b"), "the field took the slash");
    press(&mut rt, chord('a', false, false));
    assert_eq!(fired(&sent), vec![], "the field took ⌘A (select all)");
    press(&mut rt, chord('f', false, false));
    assert_eq!(fired(&sent), fire(2), "⌘F passes the field");
}

#[test]
fn a_focus_within_shortcut_listens_only_inside_its_parent() {
    let (mut rt, sent) = runtime();
    let pane = NodeRecord {
        key: Some("pane".into()),
        ..rec(2, Kind::Col, vec![3, 4, 6])
    };
    apply(
        &mut rt,
        commit(
            1,
            vec![
                rec(ROOT, Kind::Root, vec![1, 2, 5]),
                field(1, "outside"),
                pane,
                field(3, "inside"),
                shortcut(4, json!({ "keys": "mod+g", "scope": "focusWithin" })),
                shortcut(5, json!({ "keys": "mod+g" })),
                shortcut(6, json!({ "keys": "escape", "scope": "focusWithin" })),
            ],
        ),
    );
    focus(&mut rt, 2, 3);
    press(&mut rt, chord('g', false, false));
    assert_eq!(
        fired(&sent),
        fire(4),
        "the scoped shortcut wins inside the pane"
    );
    typed(&mut rt, "x");
    press(&mut rt, KeyEvent::from(Key::Escape));
    assert_eq!(
        fired(&sent),
        fire(6),
        "before the focused field: typing stays the field's"
    );
    assert_eq!(
        rt.state.fx.input(3).map(|(e, _)| e.text.clone()).as_deref(),
        Some("x")
    );
    focus(&mut rt, 3, 1);
    press(&mut rt, chord('g', false, false));
    assert_eq!(fired(&sent), fire(5), "outside, the window's");
    press(&mut rt, KeyEvent::from(Key::Escape));
    assert_eq!(fired(&sent), vec![], "Escape is the pane's only");
}

#[test]
fn unmounted_or_disabled_shortcuts_are_gone() {
    let (mut rt, sent) = runtime();
    apply(
        &mut rt,
        commit(
            1,
            vec![
                rec(ROOT, Kind::Root, vec![1, 2]),
                shortcut(1, json!({ "keys": "mod+f" })),
                shortcut(2, json!({ "keys": "mod+k", "disabled": true })),
            ],
        ),
    );
    press(&mut rt, chord('k', false, false));
    assert_eq!(fired(&sent), vec![]);
    let mut c = commit(2, vec![rec(ROOT, Kind::Root, vec![2])]);
    c.drop.push(1);
    apply(&mut rt, c);
    press(&mut rt, chord('f', false, false));
    assert_eq!(fired(&sent), vec![], "the pane that bound ⌘F closed");
    apply(
        &mut rt,
        commit(3, vec![shortcut(2, json!({ "keys": "mod+k" }))]),
    );
    press(&mut rt, chord('k', false, false));
    assert_eq!(fired(&sent), fire(2), "enabled again from state");
}

fn helm_menus() -> Vec<NodeRecord> {
    vec![
        rec(ROOT, Kind::Root, vec![1, 6]),
        menu(1, json!({ "title": "File" }), vec![2, 3, 4, 5]),
        NodeRecord {
            key: Some("run".into()),
            ..item(2, json!({ "label": "Run", "keys": "mod+r" }))
        },
        rec(3, Kind::MenuSeparator, vec![]),
        item(
            4,
            json!({ "label": "Find", "keys": "mod+f", "checked": true }),
        ),
        menu(5, json!({ "title": "Recent" }), vec![7]),
        menu(6, json!({ "title": "Window" }), vec![8, 9]),
        item(
            7,
            json!({ "label": "Find in Files", "keys": "mod+shift+f", "disabled": true }),
        ),
        item(8, json!({ "label": "Merge", "keys": "mod+alt+m" })),
        rec(9, Kind::MenuItem, vec![]),
    ]
}

#[test]
fn menus_describe_the_bar_and_answer_their_keys() {
    let (mut rt, sent) = runtime();
    let bars: Rc<RefCell<Vec<usize>>> = Rc::default();
    let seen = bars.clone();
    rt.state
        .fx
        .set_menu_bar(move |items| seen.borrow_mut().push(items.len()));
    let mut recs = helm_menus();
    // A role item: label and keys from the role.
    recs[9] = NodeRecord {
        props: json!({ "role": "minimize" }),
        ..recs[9].clone()
    };
    apply(&mut rt, commit(1, recs));

    let menus = rt.state.fx.menus();
    assert_eq!(menus.len(), 2);
    assert_eq!(
        (menus[0].title.as_str(), menus[0].entries.len()),
        ("File", 4)
    );
    let MenuEntry::Item {
        id, label, checked, ..
    } = &menus[0].entries[0]
    else {
        panic!()
    };
    assert_eq!(
        (id.as_str(), label.as_str(), *checked),
        ("run", "Run", false)
    );
    assert_eq!(menus[0].entries[1], MenuEntry::Separator);
    let MenuEntry::Submenu { title, entries, .. } = &menus[0].entries[3] else {
        panic!()
    };
    assert_eq!(title, "Recent");
    assert!(matches!(
        &entries[0],
        MenuEntry::Item { enabled: false, .. }
    ));
    let MenuEntry::Item { label, role, .. } = &menus[1].entries[1] else {
        panic!()
    };
    assert_eq!(label, "Minimize");
    assert!(role.is_some());
    assert_eq!(bars.borrow().len(), 1, "installed once");

    press(&mut rt, chord('r', false, false));
    press(&mut rt, chord('f', false, false));
    press(&mut rt, chord('m', false, true));
    assert_eq!(fired(&sent), [select(2), select(4), select(8)].concat());
    press(&mut rt, chord('f', true, false));
    assert_eq!(fired(&sent), vec![], "a disabled item's keys do nothing");

    // A click on the item, by id.
    let picked: Rc<RefCell<Vec<bool>>> = Rc::default();
    for id in ["run", "fx0:7"] {
        let p = picked.clone();
        rt.update(move |s, tx| p.borrow_mut().push(s.fx.pick_menu_item(id, tx)));
    }
    assert_eq!(*picked.borrow(), [true, false], "Recent's item is disabled");
    assert_eq!(fired(&sent), select(2));

    // State changes the bar: Find unchecked, Recent enabled; the bar is set again.
    apply(
        &mut rt,
        commit(
            2,
            vec![
                item(4, json!({ "label": "Find", "keys": "mod+f" })),
                item(
                    7,
                    json!({ "label": "Find in Files", "keys": "mod+shift+f" }),
                ),
            ],
        ),
    );
    assert_eq!(bars.borrow().len(), 2);
    press(&mut rt, chord('f', true, false));
    assert_eq!(fired(&sent), select(7));
    // A commit that leaves the menus alone leaves the bar alone.
    apply(&mut rt, commit(3, vec![rec(ROOT, Kind::Root, vec![1, 6])]));
    assert_eq!(bars.borrow().len(), 2);
    // A restart forgets the tree: the bar empties until the new script declares its menus.
    rt.update(|s, _| s.fx.reset());
    assert_eq!(bars.borrow().last(), Some(&0));
    assert!(rt.state.fx.menus().is_empty());
}

#[test]
fn menu_items_keep_their_keys_inside_a_field_unless_they_edit() {
    let (mut rt, sent) = runtime();
    apply(
        &mut rt,
        commit(
            1,
            vec![
                rec(ROOT, Kind::Root, vec![1, 2]),
                field(1, "draft"),
                menu(2, json!({ "title": "Edit" }), vec![3, 4]),
                item(3, json!({ "role": "selectAll" })),
                item(4, json!({ "label": "Find", "keys": "mod+f" })),
            ],
        ),
    );
    focus(&mut rt, 2, 1);
    typed(&mut rt, "abc");
    press(&mut rt, chord('a', false, false));
    press(&mut rt, chord('f', false, false));
    assert_eq!(
        fired(&sent),
        select(4),
        "⌘A edits the field; ⌘F reaches the menu item"
    );
    let sel = rt.state.fx.input(1).map(|(e, _)| e.range());
    assert_eq!(sel, Some((0, 3)), "select all ran in the field");
}
