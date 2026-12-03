//! Host streams through the whole TS path (fixtures/streams.ts): `RuneHostFn.stream` with Schema
//! decoding, a typed producer error, a `take` that stops a producer, `RuneSocket` reading a real
//! Unix socket (TCP on Windows), and 1000 open/close cycles that leave no thread behind. Prints throughput and
//! latency. One test, since it reads the process-wide host thread count.

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use effect_rune_js::{
    EffectRuntime, HostFunctions, Level, Options, Script, StreamSink, running_host_threads,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct Tick {
    i: u64,
}

#[derive(Serialize)]
#[serde(tag = "_tag")]
enum CountError {
    TooFar { limit: u64 },
}

#[derive(Deserialize)]
struct Count {
    n: u64,
    limit: u64,
}

#[derive(Deserialize)]
struct Every {
    every: u64,
}

/// Serves one reader: waits for `subscribe`, then writes NDJSON events (with blank lines between)
/// until the reader goes away.
fn serve(conn: impl std::io::Read + Write) {
    let mut lines = BufReader::new(conn);
    let mut req = String::new();
    lines.read_line(&mut req).expect("request");
    assert_eq!(req, "subscribe\n");
    let w = lines.get_mut();
    for n in 0.. {
        let line = format!("{{\"kind\":\"tick\",\"n\":{n}}}\n\n");
        if w.write_all(line.as_bytes()).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A daemon on a Unix socket (TCP on Windows), and the `SocketAddress` that reaches it.
fn daemon() -> (std::thread::JoinHandle<()>, serde_json::Value) {
    #[cfg(unix)]
    {
        let path =
            std::env::temp_dir().join(format!("effect-rune-streams-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
        let address = serde_json::json!({ "unix": path.display().to_string() });
        let h = std::thread::spawn(move || {
            serve(listener.accept().expect("accept").0);
            let _ = std::fs::remove_file(&path);
        });
        (h, address)
    }
    #[cfg(not(unix))]
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address =
            serde_json::json!({ "tcp": listener.local_addr().expect("addr").to_string() });
        (
            std::thread::spawn(move || serve(listener.accept().expect("accept").0)),
            address,
        )
    }
}

#[test]
fn host_streams_through_runehostfn_and_runesocket() {
    let sent_at: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let forever_running = Arc::new(AtomicUsize::new(0));
    let (server, address) = daemon();
    let (stamps, running) = (sent_at.clone(), forever_running.clone());
    let host = HostFunctions::default()
        .add_stream_blocking("count", |a: Count, sink: StreamSink<Tick>| {
            for i in 0..a.n {
                if i >= a.limit {
                    return Err(CountError::TooFar { limit: a.limit });
                }
                if sink.send_blocking(Tick { i }).is_err() {
                    break;
                }
            }
            Ok(())
        })
        .add_stream_blocking("forever", move |a: Every, sink: StreamSink<Tick>| {
            running.fetch_add(1, Ordering::SeqCst);
            let mut i = 0;
            loop {
                if a.every > 0 {
                    stamps.lock().unwrap().push(Instant::now());
                }
                if sink.send_blocking(Tick { i }).is_err() {
                    break;
                }
                i += 1;
                if a.every > 0 {
                    std::thread::sleep(Duration::from_millis(a.every));
                }
            }
            running.fetch_sub(1, Ordering::SeqCst);
            Ok::<(), ()>(())
        })
        .add_blocking("socketAddress", move |(): ()| {
            Ok::<_, String>(address.clone())
        });
    let host = effect_rune_runner_socket(host);

    let (tx, rx) = mpsc::channel::<(Instant, String)>();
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
        // A fifth of the default: a burst must not hold one event-loop turn, however slow the
        // machine (CI), so the stream yields between batches it did not wait for.
        time_limit: Duration::from_millis(50),
        ..Options::default()
    };
    let before = running_host_threads();
    let script = Script::bytes("streams.js", include_bytes!(env!("STREAMS_BUNDLE")));
    let rt = EffectRuntime::start(script, options, |m| {
        if let effect_rune::Outbound::Failed(e) = m {
            eprintln!("[failed] {e}");
        }
    });
    let next = |prefix: &str| -> (Instant, String) {
        let (at, line) = rx
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("no {prefix:?} line"));
        assert!(line.starts_with(prefix), "wanted {prefix:?}, got {line:?}");
        (at, line)
    };

    let (_, burst) = next("burst ");
    let parts: Vec<&str> = burst.split(' ').collect();
    assert_eq!((parts[1], parts[3]), ("100000", "true"), "{burst}");
    let ms: f64 = parts[2].parse().unwrap();

    let mut latencies = Vec::new();
    for _ in 0..200 {
        let (at, line) = next("item ");
        let i: usize = line[5..].parse().unwrap();
        latencies.push(at.duration_since(sent_at.lock().unwrap()[i]));
    }
    next("trickle done");
    latencies.sort();
    let p = |q: f64| latencies[((latencies.len() - 1) as f64 * q) as usize];
    eprintln!(
        "RuneHostFn.stream: 100000 decoded items in {ms:.1} ms = {:.0}/s; latency p50 {:?} p99 {:?} max {:?}",
        100_000.0 / (ms / 1000.0),
        p(0.5),
        p(0.99),
        latencies[latencies.len() - 1]
    );

    let (_, error) = next("error ");
    assert_eq!(error, r#"error {"_tag":"TooFar","limit":5}"#);
    let (_, took) = next("took ");
    assert_eq!(took, "took 0,1,2,3,4");
    let (_, socket) = next("socket ");
    assert_eq!(socket, "socket tick:0,tick:1,tick:2");
    // Closing the Stream shut the socket down: the daemon's writes fail and it returns.
    server.join().expect("the daemon thread");

    let t = Instant::now();
    next("cycles done");
    eprintln!("1000 open/close cycles in {:?}", t.elapsed());
    let deadline = Instant::now() + Duration::from_secs(10);
    while running_host_threads() > before || forever_running.load(Ordering::SeqCst) > 0 {
        assert!(
            Instant::now() < deadline,
            "{} host threads still running",
            running_host_threads().saturating_sub(before)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    rt.shutdown();
}

fn effect_rune_runner_socket(host: HostFunctions) -> HostFunctions {
    effect_rune_runner::socket::install(host)
}
