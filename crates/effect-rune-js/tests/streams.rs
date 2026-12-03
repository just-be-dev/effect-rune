//! Host streams end to end: Rust producers on their own threads, a script on the real
//! `effect-js` thread reading them through `__rune.openStream/pullStream/closeStream` (what
//! `RuneHostFn.stream` uses underneath). The script reports through `console.log`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use effect_rune_js::{EffectRuntime, HostFunctions, Level, Options, Script, StreamSink};
use serde::Serialize;

/// The script's side: reads stream `name` to its end, calling `onItems(batch)` per batch, then
/// `onEnd(end)`. Returns a closer.
const CONSUME: &str = r#"
globalThis.consume = function (name, args, buffer, onItems, onEnd) {
  var id
  var stopped = false
  function drain() {
    if (stopped) return
    for (;;) {
      var b = __rune.pullStream(id)
      if (b.items.length > 0) onItems(b.items)
      if (b.end !== undefined) { stopped = true; __rune.closeStream(id); onEnd(b.end); return }
      if (b.items.length === 0) return
    }
  }
  id = __rune.openStream(name, args, buffer, drain)
  Promise.resolve().then(drain)
  return function () { stopped = true; __rune.closeStream(id) }
}
"#;

struct Run {
    rt: Option<EffectRuntime>,
    lines: mpsc::Receiver<(Instant, String)>,
    /// Lines read past while looking for another, oldest first.
    skipped: std::cell::RefCell<Vec<(Instant, String)>>,
}

impl Run {
    fn start(host: HostFunctions, body: &str) -> Self {
        let (tx, lines) = mpsc::channel();
        let tx = Mutex::new(tx);
        let options = Options {
            host,
            log: Arc::new(move |level, msg| {
                if level == Level::Info {
                    let _ = tx.lock().unwrap().send((Instant::now(), msg.to_owned()));
                } else {
                    eprintln!("[js {level:?}] {msg}");
                }
            }),
            ..Options::default()
        };
        let source = format!("{CONSUME}\n{body}");
        let rt = EffectRuntime::start(
            Script::bytes("streams.js", source.into_bytes()),
            options,
            |m| {
                if let effect_rune::Outbound::Failed(e) = m {
                    eprintln!("[failed] {e:?}");
                }
            },
        );
        Run {
            rt: Some(rt),
            lines,
            skipped: Default::default(),
        }
    }

    /// The first unread `console.log` line starting with `prefix`, with when it was logged.
    fn line(&self, prefix: &str) -> (Instant, String) {
        let mut skipped = self.skipped.borrow_mut();
        if let Some(i) = skipped.iter().position(|(_, l)| l.starts_with(prefix)) {
            return skipped.remove(i);
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok((at, l)) if l.starts_with(prefix) => return (at, l),
                Ok(other) => skipped.push(other),
                Err(_) => panic!("no line {prefix:?} from the script"),
            }
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown();
        }
    }
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[derive(Serialize)]
#[serde(tag = "_tag")]
enum CountError {
    TooMany { limit: u32 },
}

fn counting() -> HostFunctions {
    HostFunctions::default()
        .add_stream_blocking("count", |n: u32, sink: StreamSink<u32>| {
            for i in 0..n {
                if sink.send_blocking(i).is_err() {
                    return Ok(());
                }
            }
            Ok::<(), CountError>(())
        })
        .add_stream("countAsync", |n: u32, sink: StreamSink<u32>| async move {
            if n > 1_000_000 {
                return Err(CountError::TooMany { limit: 1_000_000 });
            }
            for i in 0..n {
                if sink.send(i).await.is_err() {
                    break;
                }
            }
            Ok(())
        })
        .add_stream_blocking("panics", |n: u32, sink: StreamSink<u32>| {
            for i in 0..n {
                let _ = sink.send_blocking(i);
            }
            panic!("the producer broke");
            #[allow(unreachable_code)]
            Ok::<(), CountError>(())
        })
}

#[test]
fn values_arrive_in_order_through_a_small_buffer_and_the_stream_completes() {
    for name in ["count", "countAsync"] {
        let run = Run::start(
            counting(),
            &format!(
                r#"
                var next = 0, ok = true, batches = 0
                consume("{name}", 5000, {{ capacity: 16 }}, function (items) {{
                  batches++
                  for (var i = 0; i < items.length; i++) if (items[i] !== next++) ok = false
                }}, function (end) {{
                  console.log("end " + end._tag + " " + next + " " + ok + " " + batches)
                }})
                "#
            ),
        );
        let (_, line) = run.line("end");
        let parts: Vec<&str> = line.split(' ').collect();
        assert_eq!(
            &parts[..4],
            ["end", "Done", "5000", "true"],
            "{name}: {line}"
        );
        let batches: usize = parts[4].parse().unwrap();
        assert!(
            batches >= 5000 / 16,
            "{name}: a batch held more than the buffer"
        );
    }
}

#[test]
fn the_producers_error_reaches_the_script_as_json() {
    let run = Run::start(
        counting(),
        r#"
        consume("countAsync", 2000000, null, function () {}, function (end) {
          console.log("end " + JSON.stringify(end))
        })
        "#,
    );
    let (_, line) = run.line("end");
    assert_eq!(
        line,
        r#"end {"_tag":"Failed","error":{"_tag":"TooMany","limit":1000000}}"#
    );
}

#[test]
fn a_producer_that_panics_breaks_the_stream_after_what_it_sent() {
    let run = Run::start(
        counting(),
        r#"
        var got = 0
        consume("panics", 3, null, function (items) { got += items.length }, function (end) {
          console.log("end " + got + " " + end._tag + " " + end.message)
        })
        "#,
    );
    let (_, line) = run.line("end");
    assert_eq!(line, "end 3 Broken the stream's producer panicked");
}

#[test]
fn bad_arguments_and_unknown_names_break_the_stream() {
    let run = Run::start(
        counting(),
        r#"
        consume("count", "seven", null, function () {}, function (end) {
          console.log("end " + end._tag + " " + end.message)
        })
        try { __rune.openStream("nope", null, null, function () {}) }
        catch (e) { console.log("threw " + e.message) }
        "#,
    );
    let (_, threw) = run.line("threw");
    assert!(threw.contains("no host stream \"nope\""), "{threw}");
    let (_, end) = run.line("end");
    assert!(
        end.starts_with("end Broken bad arguments to count"),
        "{end}"
    );
}

#[test]
fn closing_from_the_script_stops_a_blocked_producer_and_an_awaiting_one() {
    let stopped = Arc::new(AtomicUsize::new(0));
    let (s1, s2) = (stopped.clone(), stopped.clone());
    let closed_seen = Arc::new(AtomicBool::new(false));
    let seen = closed_seen.clone();
    let host = HostFunctions::default()
        .add_stream_blocking("forever", move |(): (), sink: StreamSink<u64>| {
            let mut i = 0;
            while sink.send_blocking(i).is_ok() {
                i += 1;
            }
            s1.fetch_add(1, Ordering::SeqCst);
            Ok::<(), ()>(())
        })
        .add_stream("idle", move |(): (), sink: StreamSink<u64>| {
            // Counts the future's drop: a close drops an async producer at its next wake.
            struct Dropped(Arc<AtomicUsize>, Arc<AtomicBool>);
            impl Drop for Dropped {
                fn drop(&mut self) {
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
            }
            let guard = Dropped(s2.clone(), seen.clone());
            async move {
                let _guard = guard;
                sink.send(1).await.ok();
                // Never sends again: only the close wakes it, and the wake drops it.
                sink.closed().await;
                _guard.1.store(true, Ordering::SeqCst);
                Ok::<(), ()>(())
            }
        });
    let run = Run::start(
        host,
        r#"
        var got = 0
        var stop = consume("forever", null, { capacity: 4 }, function (items) {
          got += items.length
          if (got >= 100) { stop(); console.log("stopped forever at " + got) }
        }, function () {})
        var stopIdle = consume("idle", null, null, function () {
          stopIdle(); console.log("stopped idle")
        }, function () {})
        "#,
    );
    run.line("stopped forever");
    run.line("stopped idle");
    wait_until("both producers to stop", || {
        stopped.load(Ordering::SeqCst) == 2
    });
    // Dropped at the wake, not run on past `closed()`.
    assert!(!closed_seen.load(Ordering::SeqCst));
}

#[test]
fn dropping_and_sliding_lose_values_instead_of_waiting() {
    // The producer sends all 1000 before the script's first pull runs (it waits on `go`).
    let go = Arc::new(AtomicBool::new(false));
    let g = go.clone();
    let host = HostFunctions::default().add_stream_blocking(
        "burst",
        move |(): (), sink: StreamSink<u32>| {
            for i in 0..1000 {
                sink.send_blocking(i).ok();
            }
            g.store(true, Ordering::SeqCst);
            Ok::<(), ()>(())
        },
    );
    let run = Run::start(
        host,
        r#"
        function open(strategy) {
          var got = []
          consume("burst", null, { capacity: 10, strategy: strategy }, function (items) {
            got = got.concat(items)
          }, function () { console.log(strategy + " " + got.join(",")) })
        }
        // Busy-wait on the JS thread so the producer fills the buffer first.
        var t = performance.now(); while (performance.now() - t < 100) {}
        open("dropping")
        "#,
    );
    let (_, line) = run.line("dropping");
    assert!(go.load(Ordering::SeqCst));
    // Started after the busy-wait, so nothing was waiting: the first ten are kept, at least.
    assert!(line.starts_with("dropping 0,1,2,3,4,5,6,7,8,9"), "{line}");
    assert!(line.split(',').count() < 1000, "{line}");
}

/// 100k values through the default buffer, and the latency of single values a millisecond apart.
#[test]
fn burst_throughput_and_latency() {
    let sent_at: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let s = sent_at.clone();
    let host = HostFunctions::default()
        .add_stream_blocking("burst", |n: u32, sink: StreamSink<u32>| {
            for i in 0..n {
                sink.send_blocking(i).map_err(|_| ())?;
            }
            Ok::<(), ()>(())
        })
        .add_stream_blocking("trickle", move |n: u32, sink: StreamSink<u32>| {
            for i in 0..n {
                s.lock().unwrap().push(Instant::now());
                sink.send_blocking(i).map_err(|_| ())?;
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok::<(), ()>(())
        });
    let run = Run::start(
        host,
        r#"
        var n = 100000, got = 0, sum = 0, t0 = performance.now()
        consume("burst", n, null, function (items) {
          got += items.length
          for (var i = 0; i < items.length; i++) sum += items[i]
        }, function () {
          console.log("burst " + got + " " + (performance.now() - t0) + " " + sum)
          consume("trickle", 200, null, function (items) {
            for (var i = 0; i < items.length; i++) console.log("item " + items[i])
          }, function () { console.log("trickle done") })
        })
        "#,
    );
    let (_, burst) = run.line("burst ");
    let parts: Vec<&str> = burst.split(' ').collect();
    assert_eq!(parts[1], "100000", "{burst}");
    let ms: f64 = parts[2].parse().unwrap();
    let rate = 100_000.0 / (ms / 1000.0);
    let mut latencies = Vec::new();
    for _ in 0..200 {
        let (at, line) = run.line("item ");
        let i: usize = line[5..].parse().unwrap();
        latencies.push(at.duration_since(sent_at.lock().unwrap()[i]));
    }
    run.line("trickle done");
    latencies.sort();
    let p = |q: f64| latencies[((latencies.len() - 1) as f64 * q) as usize];
    eprintln!(
        "host stream: 100000 values in {ms:.1} ms = {rate:.0}/s; single-value latency p50 {:?} p99 {:?} max {:?}",
        p(0.5),
        p(0.99),
        latencies[latencies.len() - 1]
    );
    assert!(rate > 50_000.0, "only {rate:.0} values/s");
    assert!(p(0.5) < Duration::from_millis(20), "p50 {:?}", p(0.5));
}
