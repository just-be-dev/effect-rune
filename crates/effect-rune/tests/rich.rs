//! `kit.markdown`, `kit.mermaid` and `kit.image` against a headless Rune runtime with a fake
//! transport (as tests/view.rs): the typed events they send, and failures that stay in the view.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use effect_rune::protocol::{Commit, Kind, Motion, NodeRecord, ROOT, Style};
use effect_rune::{EffectView, Event, EventSender, Outbound, Registry};
use rune::{Cx, El, Env, Key, KeyEvent, Runtime};
use serde_json::{Value, json};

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
        props: Value::Null,
        on: vec![],
        children,
        rev: 0,
        live: vec![],
    }
}

fn tag(id: u32, name: &str, key: &str, props: Value, on: &[&str]) -> NodeRecord {
    NodeRecord {
        key: Some(key.into()),
        props,
        on: on.iter().map(|s| s.to_string()).collect(),
        ..rec(id, Kind::Registered { name: name.into() }, vec![])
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

type Sent = Arc<Mutex<Vec<Event>>>;

/// A runtime showing `node` (id 2) in a column.
fn mount(node: NodeRecord) -> (Runtime<State>, Sent) {
    let sent: Sent = Arc::default();
    let sink = sent.clone();
    let mut fx = EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx);
    fx.connect(EventSender::new(move |e| sink.lock().unwrap().push(e)));
    let mut rt = Runtime::new(State { fx }, view, (480.0, 600.0), Env::new(false, 1.0));
    let c = commit(
        1,
        vec![
            rec(ROOT, Kind::Root, vec![1]),
            rec(1, Kind::Col, vec![2]),
            node,
        ],
    );
    rt.update(move |s, tx| s.fx.receive(Outbound::Commit(c), tx));
    rt.frame(0.016);
    (rt, sent)
}

fn events(sent: &Sent, name: &str) -> Vec<Value> {
    sent.lock()
        .unwrap()
        .iter()
        .filter(|e| e.name == name)
        .map(|e| e.payload.clone())
        .collect()
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .collect()
}

/// Frames until `done`, for pictures decoding on a worker thread.
fn until(rt: &mut Runtime<State>, what: &str, done: impl Fn(&Runtime<State>) -> bool) {
    let start = Instant::now();
    while !done(rt) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
        rt.update(|_, _| {});
        rt.frame(0.016);
    }
}

#[test]
fn markdown_renders_and_a_link_sends_href_and_words() {
    let src = "# Title\n\nRead [the **guide**](app:guide) or <https://effect.website>.\n";
    let (mut rt, sent) = mount(tag(
        2,
        "kit.markdown",
        "doc",
        json!({ "source": src }),
        &["link"],
    ));
    let t = texts(&rt).join(" ");
    assert!(t.contains("Title"), "{t}");
    // Links are Tab stops when there is a handler: Tab to the first, Enter opens it.
    rt.key(KeyEvent::from(Key::Tab));
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    assert_eq!(
        events(&sent, "link"),
        vec![json!({ "href": "app:guide", "text": "the guide" })]
    );
    rt.key(KeyEvent::from(Key::Tab));
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    assert_eq!(
        events(&sent, "link")[1],
        json!({ "href": "https://effect.website", "text": "https://effect.website" })
    );
}

#[test]
fn markdown_code_blocks_get_a_copy_button() {
    let src = "```rust\nfn main() {}\n```\n";
    let (mut rt, sent) = mount(tag(
        2,
        "kit.markdown",
        "doc",
        json!({ "source": src }),
        &["copy"],
    ));
    let (x, y) = rt.find("doc/copy0").expect("a copy button");
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(
        events(&sent, "copy"),
        vec![json!({ "text": "fn main() {}", "language": "rust" })]
    );
}

#[test]
fn markdown_without_copy_buttons_has_none() {
    let src = "```\nx\n```\n";
    let (rt, _) = mount(tag(
        2,
        "kit.markdown",
        "doc",
        json!({ "source": src, "copyButton": false }),
        &[],
    ));
    assert!(rt.find("doc/copy0").is_none());
}

#[test]
fn a_markdown_image_that_fails_sends_image_error_once() {
    let src = "![a cat](/no/such/cat.png)\n";
    let (mut rt, sent) = mount(tag(
        2,
        "kit.markdown",
        "doc",
        json!({ "source": src }),
        &["imageError"],
    ));
    until(&mut rt, "imageError", |_| {
        !events(&sent, "imageError").is_empty()
    });
    for _ in 0..5 {
        rt.update(|_, _| {});
        rt.frame(0.016);
    }
    let errs = events(&sent, "imageError");
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert_eq!(errs[0]["src"], "/no/such/cat.png");
    assert_eq!(errs[0]["notFound"], true);
}

#[test]
fn mermaid_draws_a_diagram() {
    let (rt, sent) = mount(tag(
        2,
        "kit.mermaid",
        "chart",
        json!({ "source": "flowchart LR\n  A[Start] --> B[End]" }),
        &["error"],
    ));
    let t = texts(&rt).join(" ");
    assert!(t.contains("Start") && t.contains("End"), "{t}");
    assert!(events(&sent, "error").is_empty());
}

#[test]
fn a_bad_diagram_shows_its_error_and_sends_it_once() {
    let (mut rt, sent) = mount(tag(
        2,
        "kit.mermaid",
        "chart",
        json!({ "source": "kanban\n  todo" }),
        &["error"],
    ));
    rt.update(|_, _| {});
    rt.frame(0.016);
    let errs = events(&sent, "error");
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert_eq!(errs[0]["kind"], "unsupported");
    let t = texts(&rt).join(" ");
    assert!(t.contains("Diagram error") && t.contains("kanban"), "{t}");
}

/// A 2×1 PNG.
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8AAQv8BD/kD/YURmXYAAAAASUVORK5CYII=";

#[test]
fn an_image_loads_from_a_data_url_and_reports_its_size() {
    let (mut rt, sent) = mount(tag(
        2,
        "kit.image",
        "pic",
        json!({ "src": PNG, "width": 100, "alt": "dots" }),
        &["load", "error"],
    ));
    until(&mut rt, "load", |_| !events(&sent, "load").is_empty());
    assert_eq!(
        events(&sent, "load"),
        vec![json!({ "src": PNG, "width": 2.0, "height": 1.0 })]
    );
    assert!(events(&sent, "error").is_empty());
    // Width alone: the height follows the aspect ratio.
    until(&mut rt, "the box to size", |rt| {
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("pic") && (e.rect[3] - 50.0).abs() < 0.5)
    });
}

#[test]
fn an_image_that_is_missing_shows_its_alt_and_sends_error() {
    let (mut rt, sent) = mount(tag(
        2,
        "kit.image",
        "pic",
        json!({ "src": "/no/such/picture.png", "alt": "A missing picture", "width": 120, "height": 80 }),
        &["error"],
    ));
    until(&mut rt, "error", |_| !events(&sent, "error").is_empty());
    let errs = events(&sent, "error");
    assert_eq!(errs[0]["notFound"], true, "{errs:?}");
    until(&mut rt, "the alt text", |rt| {
        texts(rt).iter().any(|t| t == "A missing picture")
    });
}
