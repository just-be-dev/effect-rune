//! The Rust side of a Porffor-compiled bundle, as a C ABI the bundle calls through `node:ffi`.
//! A feeder thread plays the UI thread: it sends press events into the inbox; `rune_wait` is the
//! JS thread's blocking `recv_timeout`; `rune_commit` receives each commit as JSON.
use std::ffi::{CStr, c_char};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

struct Host {
    inbox: Mutex<Receiver<String>>,
    tx: Sender<String>,
    commits: Mutex<Vec<(Instant, usize)>>,
    sent: Mutex<Vec<Instant>>,
}

static HOST: OnceLock<Host> = OnceLock::new();

fn host() -> &'static Host {
    HOST.get_or_init(|| {
        let (tx, rx) = channel();
        Host {
            inbox: Mutex::new(rx),
            tx,
            commits: Mutex::new(Vec::new()),
            sent: Mutex::new(Vec::new()),
        }
    })
}

/// Starts the feeder: after the first commit, `n` presses on `node`, `gap_ms` apart, then close.
#[unsafe(no_mangle)]
pub extern "C" fn rune_start(node: i32, n: i32, gap_ms: i32) {
    let tx = host().tx.clone();
    std::thread::spawn(move || {
        for i in 0..n {
            std::thread::sleep(Duration::from_millis(gap_ms as u64));
            host().sent.lock().unwrap().push(Instant::now());
            let ev = format!(
                r#"{{"_tag":"Event","id":{},"node":{node},"name":"press","payload":null,"rev":0}}"#,
                1000 + i
            );
            tx.send(ev).unwrap();
        }
        std::thread::sleep(Duration::from_millis(gap_ms as u64));
        tx.send(r#"{"_tag":"Shutdown"}"#.into()).unwrap();
    });
}

/// Blocks up to `timeout_ms` (-1: forever) for the next inbox message; writes its JSON into
/// `buf` and returns its length, 0 on timeout.
#[unsafe(no_mangle)]
/// # Safety
/// `buf` must be valid for `cap` bytes.
pub unsafe extern "C" fn rune_wait(timeout_ms: f64, buf: *mut u8, cap: i32) -> i32 {
    let inbox = host().inbox.lock().unwrap();
    let msg = if timeout_ms < 0.0 {
        inbox.recv().ok()
    } else {
        match inbox.recv_timeout(Duration::from_secs_f64(timeout_ms / 1000.0)) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => None,
        }
    };
    let Some(msg) = msg else { return 0 };
    let bytes = msg.as_bytes();
    assert!(bytes.len() <= cap as usize, "event larger than the buffer");
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len()) };
    bytes.len() as i32
}

/// A commit from the adapter, as JSON (would be decoded into `effect_rune::Commit`).
#[unsafe(no_mangle)]
/// # Safety
/// `json` must be a NUL-terminated string.
pub unsafe extern "C" fn rune_commit(json: *const c_char) {
    let s = unsafe { CStr::from_ptr(json) }.to_bytes();
    host()
        .commits
        .lock()
        .unwrap()
        .push((Instant::now(), s.len()));
}

/// Prints round-trip latency (event sent by the feeder -> next commit received), in µs.
#[unsafe(no_mangle)]
pub extern "C" fn rune_report() {
    let sent = host().sent.lock().unwrap();
    let commits = host().commits.lock().unwrap();
    let mut lat: Vec<f64> = sent
        .iter()
        .filter_map(|s| {
            commits
                .iter()
                .find(|(c, _)| c >= s)
                .map(|(c, _)| (*c - *s).as_secs_f64() * 1e6)
        })
        .collect();
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let q = |p: f64| {
        lat.get(((lat.len() as f64 * p) as usize).min(lat.len().saturating_sub(1)))
            .copied()
            .unwrap_or(f64::NAN)
    };
    println!(
        "rust: {} commits, {} events; event->commit µs median {:.0} p99 {:.0}",
        commits.len(),
        sent.len(),
        q(0.5),
        q(0.99)
    );
}
