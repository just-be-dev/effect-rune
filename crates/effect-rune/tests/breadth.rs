//! The Kit breadth controls (`kit.listRow`, `kit.checkbox`, `kit.segmented`, `kit.tabs`,
//! `kit.select`, `kit.sheet`, `kit.splitView`, secure `kit.textField`) against a headless Rune
//! runtime. The test plays the JS side: it mounts records, presses what the user would, and reads
//! the events that go out.

use std::sync::{Arc, Mutex};

use effect_rune::protocol::{Commit, Kind, Motion, NodeRecord, ROOT, Style};
use effect_rune::{EffectView, Event, EventSender, Outbound, Registry};
use rune::{Cx, El, Env, Key, KeyEvent, Runtime};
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

fn node(
    id: u32,
    name: &str,
    key: &str,
    props: serde_json::Value,
    on: &[&str],
    children: Vec<u32>,
) -> NodeRecord {
    NodeRecord {
        key: Some(key.into()),
        props,
        on: on.iter().map(|s| s.to_string()).collect(),
        ..rec(id, Kind::Registered { name: name.into() }, children)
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

fn mount(nodes: Vec<NodeRecord>) -> (Runtime<State>, Sent) {
    let (mut rt, sent) = runtime();
    let nested: Vec<u32> = nodes.iter().flat_map(|n| n.children.clone()).collect();
    let ids = nodes
        .iter()
        .map(|n| n.id)
        .filter(|id| !nested.contains(id))
        .collect();
    let mut all = vec![rec(ROOT, Kind::Root, ids)];
    all.extend(nodes);
    apply(&mut rt, commit(1, all));
    (rt, sent)
}

fn click_at(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    rt.frame(0.016);
}

/// Presses the element that shows `label`.
fn click_text(rt: &mut Runtime<State>, label: &str) {
    let r = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.text.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("no element showing {label:?}: {:?}", texts(rt)))
        .rect;
    click_at(rt, r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

fn shows(rt: &Runtime<State>, t: &str) -> bool {
    texts(rt).iter().any(|s| s == t)
}

fn events(sent: &Sent, name: &str) -> Vec<serde_json::Value> {
    sent.lock()
        .unwrap()
        .iter()
        .filter(|e| e.name == name)
        .map(|e| e.payload.clone())
        .collect()
}

fn root_with(rt: &mut Runtime<State>, seq: u64, upsert: Vec<NodeRecord>) {
    apply(rt, commit(seq, upsert));
}

#[test]
fn a_secure_field_masks_its_text_and_still_reports_edits() {
    let (mut rt, sent) = mount(vec![node(
        1,
        "kit.textField",
        "pw",
        json!({ "value": "", "secure": true, "label": "Password" }),
        &["change"],
        vec![],
    )]);
    let (x, y) = rt.find("pw").expect("the field");
    click_at(&mut rt, x, y);
    for ch in "hunter2".chars() {
        rt.key(KeyEvent::from(Key::Text(ch.to_string())));
        rt.frame(0.016);
    }
    let shown: Vec<_> = events(&sent, "change")
        .into_iter()
        .map(|v| v.as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        shown.last().map(String::as_str),
        Some("hunter2"),
        "{shown:?}"
    );
    assert!(
        !texts(&rt).iter().any(|t| t.contains("hunter2")),
        "the text is not exposed: {:?}",
        texts(&rt)
    );
    let field = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("pw"));
    assert!(
        field.is_some_and(|f| f.text.is_none()),
        "a secure field has no readable text"
    );
}

fn rows(n: u32) -> Vec<NodeRecord> {
    let mut v = vec![node(
        1,
        "virtualList",
        "rows",
        json!(null),
        &[],
        (0..n).map(|i| 10 + i).collect(),
    )];
    v[0].kind = Kind::VirtualList;
    v[0].props = json!({ "rowHeight": 45 });
    for i in 0..n {
        v.push(node(
            10 + i,
            "kit.listRow",
            &format!("row-{i}"),
            json!({
                "label": format!("Thread {i}"),
                "subtitle": "effect-rune",
                "detail": "2m",
                "icon": "folder",
                "badge": if i == 0 { json!("3") } else { json!(null) },
                "badgeTone": "accent",
                "status": if i == 1 { json!("unread") } else { json!(null) },
                "selected": i == 2,
            }),
            &["select", "close"],
            vec![],
        ));
    }
    v
}

#[test]
fn list_rows_show_icon_text_badge_and_status_inside_a_virtual_list() {
    let (mut rt, sent) = mount(rows(200));
    for t in ["Thread 0", "effect-rune", "2m", "3"] {
        assert!(shows(&rt, t), "{t:?} in {:?}", texts(&rt));
    }
    assert!(rt.find("row-0").is_some());
    assert!(rt.find("row-150").is_none(), "far rows are not built");
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("row-2") && e.role != "group"),
        "the selected row is a row"
    );
    let (x, y) = rt.find("row-1").expect("row 1");
    click_at(&mut rt, x, y);
    let selected: Vec<_> = sent
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.name == "select")
        .map(|e| e.node)
        .collect();
    assert_eq!(selected, vec![11]);
}

#[test]
fn a_checkbox_reports_the_value_it_would_become() {
    let (mut rt, sent) = mount(vec![node(
        1,
        "kit.checkbox",
        "agree",
        json!({ "checked": false, "label": "Send reports" }),
        &["change"],
        vec![],
    )]);
    click_text(&mut rt, "Send reports");
    assert_eq!(events(&sent, "change"), vec![json!(true)]);
    root_with(
        &mut rt,
        2,
        vec![node(
            1,
            "kit.checkbox",
            "agree",
            json!({ "checked": true, "label": "Send reports" }),
            &["change"],
            vec![],
        )],
    );
    click_text(&mut rt, "Send reports");
    assert_eq!(events(&sent, "change"), vec![json!(true), json!(false)]);
}

fn modes(kind: &str, value: &str) -> NodeRecord {
    node(
        1,
        kind,
        "mode",
        json!({
            "value": value,
            "options": [
                { "value": "light", "label": "Light", "help": "Light theme" },
                { "value": "dark", "label": "Dark", "icon": "star" },
                { "value": "auto", "label": "Auto", "badge": "2" },
            ],
        }),
        &["change"],
        vec![],
    )
}

#[test]
fn segmented_and_tabs_send_the_picked_value_and_follow_the_controlled_one() {
    for (kind, role) in [("kit.segmented", "radiogroup"), ("kit.tabs", "tablist")] {
        let (mut rt, sent) = mount(vec![modes(kind, "light")]);
        assert!(
            rt.elements().iter().any(|e| e.role == role),
            "{kind} is a {role}: {:?}",
            rt.elements().iter().map(|e| e.role).collect::<Vec<_>>()
        );
        click_text(&mut rt, "Dark");
        assert_eq!(events(&sent, "change"), vec![json!("dark")], "{kind}");
        // Until the Model answers, the selection stays where it was told.
        root_with(&mut rt, 2, vec![modes(kind, "dark")]);
        click_text(&mut rt, "Auto");
        assert_eq!(
            events(&sent, "change"),
            vec![json!("dark"), json!("auto")],
            "{kind}"
        );
    }
}

fn picker(value: &str) -> NodeRecord {
    node(
        1,
        "kit.select",
        "lang",
        json!({
            "value": value,
            "placeholder": "Language",
            "appearance": "field",
            "options": [
                { "value": "en", "label": "English" },
                { "value": "fr", "label": "Français" },
                { "value": "de", "label": "Deutsch" },
            ],
        }),
        &["change"],
        vec![],
    )
}

#[test]
fn a_select_opens_over_the_window_chooses_and_closes_on_escape() {
    let (mut rt, sent) = mount(vec![picker("en")]);
    assert!(shows(&rt, "English"), "{:?}", texts(&rt));
    assert!(!shows(&rt, "Français"), "closed");
    click_text(&mut rt, "English");
    assert!(
        shows(&rt, "Français") && shows(&rt, "Deutsch"),
        "{:?}",
        texts(&rt)
    );
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.016);
    rt.frame(0.5);
    assert!(
        !shows(&rt, "Français"),
        "Escape closes it: {:?}",
        texts(&rt)
    );
    assert!(events(&sent, "change").is_empty());

    click_text(&mut rt, "English");
    click_text(&mut rt, "Deutsch");
    assert_eq!(events(&sent, "change"), vec![json!("de")]);
    rt.frame(0.5);
    assert!(!shows(&rt, "Français"), "choosing closes it");
    // The shown value is the Model's.
    assert!(shows(&rt, "English"));
    root_with(&mut rt, 2, vec![picker("de")]);
    assert!(shows(&rt, "Deutsch"), "{:?}", texts(&rt));
}

fn sheet(open: bool) -> Vec<NodeRecord> {
    vec![
        node(
            1,
            "kit.sheet",
            "settings",
            json!({ "open": open, "title": "Settings" }),
            &["close"],
            vec![2],
        ),
        {
            let mut t = rec(2, Kind::Text, vec![]);
            t.text = Some("Sheet body".into());
            t
        },
    ]
}

#[test]
fn a_sheet_is_controlled_by_open_and_asks_to_close_on_escape() {
    let (mut rt, sent) = mount(sheet(false));
    assert!(!shows(&rt, "Sheet body"), "closed");
    root_with(&mut rt, 2, sheet(true));
    rt.frame(0.5);
    assert!(shows(&rt, "Sheet body"), "{:?}", texts(&rt));
    assert!(shows(&rt, "Settings"));
    assert!(rt.elements().iter().any(|e| e.role == "dialog"));
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.016);
    assert_eq!(events(&sent, "close").len(), 1, "Escape asks to close");
    assert!(
        shows(&rt, "Sheet body"),
        "it stays until the Model closes it"
    );
    root_with(&mut rt, 3, sheet(false));
    rt.frame(0.5);
    assert!(!shows(&rt, "Sheet body"));
}

fn shell(sidebar_width: f32, sidebar_open: bool) -> Vec<NodeRecord> {
    vec![
        node(
            1,
            "kit.splitView",
            "shell",
            json!({
                "sidebar": { "width": sidebar_width, "open": sidebar_open },
                "inspector": { "width": 100, "open": false },
            }),
            &["resize"],
            vec![2, 3, 4],
        ),
        rec(2, Kind::Box, vec![]),
        rec(3, Kind::Box, vec![]),
        rec(4, Kind::Box, vec![]),
    ]
}

fn width_of(rt: &Runtime<State>, key: &str) -> f32 {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .map(|e| e.rect[2])
        .unwrap_or(-1.0)
}

#[test]
fn a_split_view_reports_settled_pane_changes_and_follows_the_model() {
    let (mut rt, sent) = mount(shell(240.0, true));
    assert_eq!(width_of(&rt, "sidebar-pane"), 240.0);
    assert!(
        events(&sent, "resize").is_empty(),
        "nothing the user did yet"
    );

    // Drag the sidebar's edge 60 points wider.
    let g = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("sidebar-grip"))
        .expect("the grip")
        .rect;
    let (x, y) = (g[0] + g[2] / 2.0, g[1] + g[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    for step in 1..=6 {
        rt.pointer_move(x + 10.0 * step as f32, y);
        rt.frame(0.016);
    }
    assert!(
        events(&sent, "resize").is_empty(),
        "nothing is reported mid-drag: {:?}",
        events(&sent, "resize")
    );
    rt.pointer_up(x + 60.0, y);
    rt.frame(0.016);
    rt.frame(0.5);
    let resized = events(&sent, "resize");
    assert_eq!(
        resized,
        vec![json!({ "pane": "sidebar", "width": 300.0, "open": true })]
    );
    assert_eq!(width_of(&rt, "sidebar-pane"), 300.0);

    // The Model keeps it: the same props change nothing, and a new width applies.
    root_with(&mut rt, 2, shell(300.0, true));
    assert_eq!(width_of(&rt, "sidebar-pane"), 300.0);
    assert_eq!(events(&sent, "resize").len(), 1, "no echo");
    root_with(&mut rt, 3, shell(200.0, true));
    rt.frame(0.5);
    assert_eq!(width_of(&rt, "sidebar-pane"), 200.0);

    // The toggle button collapses the pane and says so.
    click_text_key(&mut rt, "sidebar-toggle");
    rt.frame(0.5);
    let resized = events(&sent, "resize");
    assert_eq!(
        resized.last(),
        Some(&json!({ "pane": "sidebar", "width": 200.0, "open": false })),
        "{resized:?}"
    );
}

fn click_text_key(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key:?}"));
    click_at(rt, x, y);
}
