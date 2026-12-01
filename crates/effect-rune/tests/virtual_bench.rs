//! The `virtualList` benchmark (docs/DESIGN.md section 4.6): how a list of N rows costs to mount,
//! to change one row and to scroll, built three ways:
//!
//! - `full`: every row laid out in a scroll column (no windowing);
//! - `virtualize`: every row built (memoized) and handed to `El::virtualize`, which lays out only
//!   the mounted window: what `EffectView` can do, since each row is a built child;
//! - `virtual_rows`: rows built by index for the mounted window only (`El::virtual_rows`).
//!
//! Ignored by default; run it optimized:
//! `cargo test -p effect-rune --test virtual_bench --release -- --ignored --nocapture`.

use std::time::Instant;

use rune::{El, Env, GrowthSpec, Runtime, ScrollSpec, col, memo, row, text};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Full,
    Virtualize,
    VirtualRows,
}

struct Item {
    id: String,
    title: String,
    rev: u64,
}

struct State {
    mode: Mode,
    items: Vec<Item>,
}

fn row_el(item: &Item) -> El {
    memo(&item.id, item.rev, || {
        row()
            .key(item.id.clone())
            .h(48.0)
            .padding(8.0)
            .gap(8.0)
            .child(text(item.title.clone()).grow(1.0))
            .child(text(format!("rev {}", item.rev)))
    })
}

fn view(s: &State, _: &mut rune::Cx<State>) -> El {
    let outer = col()
        .key("scroll")
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .w_full()
        .grow(1.0);
    let list = match s.mode {
        Mode::Full => col().key("rows").children(s.items.iter().map(row_el)),
        Mode::Virtualize => col()
            .key("rows")
            .growth(GrowthSpec::default())
            .virtualize(48.0)
            .children(s.items.iter().map(row_el)),
        Mode::VirtualRows => col()
            .key("rows")
            .growth(GrowthSpec::default())
            .virtual_rows(
                s.items.len(),
                48.0,
                |s: &State, i| s.items[i].id.as_str().into(),
                |s: &State, i| row_el(&s.items[i]),
            ),
    };
    col().w_full().h_full().child(outer.child(list))
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn run(mode: Mode, n: usize) -> (f64, f64, f64) {
    let items = (0..n)
        .map(|i| Item {
            id: format!("item{i}"),
            title: format!("Item number {i} with a title"),
            rev: 0,
        })
        .collect();
    let t = Instant::now();
    let mut rt = Runtime::new(
        State { mode, items },
        view,
        (480.0, 640.0),
        Env::new(true, 1.0),
    );
    rt.set_wheel_glide(false);
    rt.frame(0.016);
    let mount = ms(t);

    // Change one row in the middle of the visible window, 20 times.
    let t = Instant::now();
    for k in 0..20 {
        rt.update(move |s, _| {
            s.items[5].rev += 1;
            s.items[5].title = format!("changed {k}");
        });
        rt.frame(0.016);
    }
    let change = ms(t) / 20.0;

    // Scroll down 40 wheel steps.
    let t = Instant::now();
    for _ in 0..40 {
        rt.wheel(240.0, 320.0, -120.0);
        rt.frame(0.016);
    }
    let scroll = ms(t) / 40.0;
    let top = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("item0"))
        .map(|e| e.rect[1])
        .unwrap_or(f32::NAN);
    assert!(
        top.is_nan() || top < -1000.0,
        "the list did not scroll (item0 at y {top})"
    );
    (mount, change, scroll)
}

#[test]
#[ignore = "benchmark; run with --release --ignored --nocapture"]
fn virtual_list_bench() {
    // Warm up fonts and shaders.
    run(Mode::VirtualRows, 100);
    println!("mode          rows   mount ms  change ms  scroll ms/frame");
    for n in [100, 1_000, 10_000] {
        for (name, mode) in [
            ("full", Mode::Full),
            ("virtualize", Mode::Virtualize),
            ("virtual_rows", Mode::VirtualRows),
        ] {
            if mode == Mode::Full && n > 1_000 {
                // Minutes of layout; the trend is clear by 1 000.
                continue;
            }
            let (mount, change, scroll) = run(mode, n);
            println!("{name:<12} {n:>6} {mount:>10.1} {change:>10.2} {scroll:>10.2}");
        }
    }
}
