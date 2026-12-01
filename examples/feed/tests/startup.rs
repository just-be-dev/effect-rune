//! Startup time (docs/DESIGN.md section 9, M3): from starting the `effect-js` thread to the first
//! commit (bundle evaluated, app mounted, first view sent). Ignored by default; run with
//!
//! ```sh
//! cargo test --release -p feed --test startup -- --ignored --nocapture
//! ```

use std::sync::mpsc;
use std::time::{Duration, Instant};

use effect_rune::Outbound;
use effect_rune_js::EffectRuntime;
use feed::Backend;

fn once() -> (Duration, Duration) {
    let backend = Backend::new(Duration::ZERO);
    let (tx, rx) = mpsc::channel();
    let t0 = Instant::now();
    let js = EffectRuntime::start(feed::script(), feed::options(&backend), move |m| {
        let _ = tx.send((Instant::now(), m));
    });
    let mut hello = None;
    let first = loop {
        let (at, m) = rx.recv_timeout(Duration::from_secs(10)).expect("a message");
        match m {
            Outbound::Hello(_) => hello = Some(at - t0),
            Outbound::Commit(_) => break at - t0,
            Outbound::Failed(e) => panic!("failed: {e}"),
        }
    };
    js.shutdown();
    (hello.expect("Hello before the first commit"), first)
}

#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn startup_to_first_commit() {
    once();
    let mut runs: Vec<(Duration, Duration)> = (0..20).map(|_| once()).collect();
    runs.sort_by_key(|r| r.1);
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let (h, c) = runs[runs.len() / 2];
    println!(
        "feed startup over {} runs: median Hello {:.1} ms, first commit {:.1} ms (min {:.1}, max {:.1}); bundle {} KB",
        runs.len(),
        ms(h),
        ms(c),
        ms(runs[0].1),
        ms(runs[runs.len() - 1].1),
        feed::BUNDLE.len() / 1024
    );
}
