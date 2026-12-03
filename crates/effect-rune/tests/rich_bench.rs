//! Rich-text benchmark (docs/DESIGN.md section 4.5): what `kit.markdown` costs on a long
//! document and in a long `virtualList`, through `EffectView` as an app drives it.
//!
//! - `doc`: one ~200 KB document in a scroll column: mount, a sibling's change (the document's
//!   memo holds), a one-word edit at the end (Markdown re-parses and lays out), and a wheel scroll.
//! - `rows`: 500 Markdown rows (a paragraph, a list, sometimes code) in a `virtualList`: mount,
//!   one row's edit, a wheel scroll; with the measured heights of mounted rows.
//!
//! Ignored by default; run it optimized:
//! `cargo test -p effect-rune --test rich_bench --release -- --ignored --nocapture`.

use std::time::Instant;

use effect_rune::protocol::{Commit, Kind, Motion, NodeRecord, ROOT, Scroll, Size, Style};
use effect_rune::{EffectView, Outbound, Registry};
use rune::{Cx, El, Env, Runtime};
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

fn md(id: u32, key: String, source: String) -> NodeRecord {
    NodeRecord {
        key: Some(key),
        props: json!({ "source": source }),
        on: vec!["link".into()],
        ..rec(
            id,
            Kind::Registered {
                name: "kit.markdown".into(),
            },
            vec![],
        )
    }
}

fn label(id: u32, s: &str) -> NodeRecord {
    NodeRecord {
        text: Some(s.into()),
        ..rec(id, Kind::Text, vec![])
    }
}

fn filling(mut r: NodeRecord) -> NodeRecord {
    r.style.w = Some(Size::Relative("full".into()));
    r.style.h = Some(Size::Relative("full".into()));
    r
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

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

const LOREM: &str = "Effect programs describe work as values, and the runtime decides when and where \
     it runs. A [fiber](https://effect.website/docs/concurrency/fibers) is a lightweight thread: \
     *cheap* to start, **interruptible**, and supervised by its parent scope. `Effect.gen` reads \
     like async code, without losing typed errors.";

/// Section `i` of the long document (~1.1 KB).
fn section(i: usize) -> String {
    let code = if i.is_multiple_of(3) {
        format!(
            "```ts\nconst program{i} = Effect.gen(function* () {{\n  const n = yield* Ref.get(counter)\n  return n + {i}\n}})\n```\n\n"
        )
    } else {
        String::new()
    };
    let table = if i.is_multiple_of(7) {
        "| Name | Type | Default |\n|---|---|---|\n| `retries` | `number` | 3 |\n| `timeout` | `Duration` | 30s |\n\n"
    } else {
        ""
    };
    format!(
        "## Section {i}\n\n{LOREM}\n\n- First point of {i}\n- Second, with `code`\n  - Nested detail\n\n> A quote in section {i}.\n\n{code}{table}{LOREM}\n\n"
    )
}

fn document(bytes: usize) -> String {
    let mut s = String::from("# A long document\n\n");
    let mut i = 0;
    while s.len() < bytes {
        s.push_str(&section(i));
        i += 1;
    }
    s
}

fn runtime() -> Runtime<State> {
    let fx =
        EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx).with_reader(|s: &State| &s.fx);
    let mut rt = Runtime::new(State { fx }, view, (720.0, 900.0), Env::new(false, 1.0));
    rt.set_wheel_glide(false);
    rt
}

/// (bytes, mount, empty rebuild, sibling change, edit, scroll per frame) in ms.
fn bench_doc(bytes: usize) -> (usize, f64, f64, f64, f64, f64) {
    let src = document(bytes);
    let len = src.len();
    let mut rt = runtime();
    let mut scroller = filling(rec(1, Kind::Col, vec![2, 3]));
    scroller.style.scroll = Some(Scroll::Y);
    let t = Instant::now();
    apply(
        &mut rt,
        commit(
            1,
            vec![
                rec(ROOT, Kind::Root, vec![1]),
                scroller,
                label(2, "status 0"),
                md(3, "doc".into(), src.clone()),
            ],
        ),
    );
    let mount = ms(t);

    let t = Instant::now();
    for _ in 0..20 {
        rt.update(|_, _| {});
        rt.frame(0.016);
    }
    let rebuild = ms(t) / 20.0;

    let t = Instant::now();
    for k in 1..=20u64 {
        apply(
            &mut rt,
            commit(1 + k, vec![label(2, &format!("status {k}"))]),
        );
    }
    let sibling = ms(t) / 20.0;

    let t = Instant::now();
    for k in 1..=10u64 {
        apply(
            &mut rt,
            commit(30 + k, vec![md(3, "doc".into(), format!("{src}word{k}\n"))]),
        );
    }
    let edit = ms(t) / 10.0;

    let t = Instant::now();
    for _ in 0..40 {
        rt.wheel(360.0, 450.0, -120.0);
        rt.frame(0.016);
    }
    let scroll = ms(t) / 40.0;
    (len, mount, rebuild, sibling, edit, scroll)
}

/// Row `i` of the list.
fn row_source(i: usize, rev: usize) -> String {
    let code = if i.is_multiple_of(4) {
        format!("\n```rust\nlet row = {i};\n```\n")
    } else {
        String::new()
    };
    format!(
        "**Message {i}** (rev {rev}): see [docs](https://effect.website/{i}).\n\n- a point\n- another, with `code`\n{code}"
    )
}

/// (mount, row edit, scroll per frame, mounted rows, min/mean/max row height).
fn bench_rows(n: u32) -> (f64, f64, f64, usize, [f32; 3]) {
    let mut rt = runtime();
    let ids: Vec<u32> = (0..n).map(|i| 10 + i).collect();
    let mut list = filling(rec(1, Kind::VirtualList, ids.clone()));
    list.props = json!({ "rowHeight": 96 });
    let mut upsert = vec![rec(ROOT, Kind::Root, vec![1]), list];
    upsert.extend((0..n).map(|i| md(10 + i, format!("row{i}"), row_source(i as usize, 0))));
    let t = Instant::now();
    apply(&mut rt, commit(1, upsert));
    let mount = ms(t);

    let t = Instant::now();
    for k in 1..=20u64 {
        apply(
            &mut rt,
            commit(
                1 + k,
                vec![md(12, "row2".into(), row_source(2, k as usize))],
            ),
        );
    }
    let edit = ms(t) / 20.0;

    let heights: Vec<f32> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("row") && !k.contains('/'))
        })
        .map(|e| e.rect[3])
        .collect();
    let mounted = heights.len();
    let (min, max) = heights
        .iter()
        .fold((f32::MAX, 0f32), |(a, b), h| (a.min(*h), b.max(*h)));
    let mean = heights.iter().sum::<f32>() / mounted.max(1) as f32;

    let t = Instant::now();
    // 30 × 240 pt: short of the end of 100 rows, so every frame scrolls.
    for _ in 0..30 {
        rt.wheel(360.0, 450.0, -240.0);
        rt.frame(0.016);
    }
    let scroll = ms(t) / 30.0;
    let first_gone = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("row0"))
        .map(|e| e.rect[1])
        .is_none_or(|y| y < -1000.0);
    assert!(first_gone, "the list did not scroll");
    (mount, edit, scroll, mounted, [min, mean, max])
}

#[test]
#[ignore = "benchmark; run with --release --ignored --nocapture"]
fn rich_text_bench() {
    // Warm up fonts, shaping and the highlighter.
    bench_doc(8_000);
    println!("doc     bytes   mount ms  rebuild ms  sibling ms  edit ms  scroll ms/frame");
    for bytes in [20_000, 200_000] {
        let (len, mount, rebuild, sibling, edit, scroll) = bench_doc(bytes);
        println!(
            "doc {len:>9} {mount:>10.1} {rebuild:>11.2} {sibling:>11.2} {edit:>8.1} {scroll:>10.2}"
        );
    }
    println!("rows    n   mount ms  edit ms  scroll ms/frame  mounted  row h min/mean/max");
    for n in [100, 500] {
        let (mount, edit, scroll, mounted, [min, mean, max]) = bench_rows(n);
        println!(
            "rows {n:>5} {mount:>9.1} {edit:>8.2} {scroll:>10.2} {mounted:>12}   {min:.0}/{mean:.0}/{max:.0}"
        );
    }
}
