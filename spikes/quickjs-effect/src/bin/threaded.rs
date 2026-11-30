//! Spike: the same counter bundle, but QuickJS lives on its own thread with its own event loop
//! (channel in, timers via `recv_timeout`) and sends one batch of ops per flush to the "UI"
//! thread, the way effect-rune would hand batches to Rune through `AppHandle::update`.
//! Measures event → batch round trip as seen from the UI thread.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rquickjs::{CatchResultExt, Context, Function, Object, Runtime, Value};

const PRELUDE: &str = include_str!("../prelude.js");

enum In {
    Dispatch(i32),
    Quit,
}

/// One flush worth of ops, owned data so it can cross threads.
type Batch = Vec<(String, i32, String, String)>;

fn js_thread(src: String, rx: mpsc::Receiver<In>, tx: mpsc::Sender<Batch>) {
    let start = Instant::now();
    let now = move || start.elapsed().as_secs_f64() * 1000.0;
    let rt = Runtime::new().unwrap();
    rt.set_memory_limit(64 << 20);
    let ctx = Context::full(&rt).unwrap();
    let pending: Rc<RefCell<Batch>> = Rc::default();
    let next_id = Rc::new(RefCell::new(0));
    ctx.with(|ctx| {
        let g: Object = ctx.globals();
        g.set(
            "__log",
            Function::new(ctx.clone(), |l: String, m: String| {
                eprintln!("[js {l}] {m}")
            })
            .unwrap(),
        )
        .unwrap();
        g.set("__now", Function::new(ctx.clone(), now).unwrap())
            .unwrap();
        let (p, n) = (pending.clone(), next_id.clone());
        g.set(
            "__op",
            Function::new(
                ctx.clone(),
                move |op: String, node: i32, a: String, b: String| -> i32 {
                    // Ids are allocated on the JS side of the bridge; no round trip to the UI thread.
                    let id = if op == "create" {
                        *n.borrow_mut() += 1;
                        *n.borrow()
                    } else {
                        node
                    };
                    p.borrow_mut().push((op, id, a, b));
                    id
                },
            )
            .unwrap(),
        )
        .unwrap();
        ctx.eval::<(), _>(PRELUDE).catch(&ctx).unwrap();
        ctx.eval::<Value, _>(src.as_bytes()).catch(&ctx).unwrap();
    });
    // Run microtasks and due timers; return the next timer deadline (ms on our clock) if any.
    let settle = || -> Option<f64> {
        loop {
            while rt.is_job_pending() {
                ctx.with(|ctx| ctx.drain_jobs())
                    .map_err(|_| "job failed")
                    .unwrap();
            }
            let next: f64 = ctx.with(|ctx| {
                let run: Function = ctx.globals().get("__runTimers").unwrap();
                run.call((now(),)).catch(&ctx).unwrap()
            });
            if rt.is_job_pending() || (next >= 0.0 && next <= now()) {
                continue;
            }
            return (next >= 0.0).then_some(next);
        }
    };
    loop {
        let next = settle();
        let batch = std::mem::take(&mut *pending.borrow_mut());
        if !batch.is_empty() {
            tx.send(batch).unwrap();
        }
        let msg = match next {
            Some(at) => {
                match rx.recv_timeout(Duration::from_secs_f64(((at - now()).max(0.0)) / 1000.0)) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            None => match rx.recv() {
                Ok(m) => m,
                Err(_) => return,
            },
        };
        match msg {
            In::Dispatch(id) => ctx.with(|ctx| {
                let d: Function = ctx.globals().get("__suDispatch").unwrap();
                d.call::<_, ()>((id, Value::new_undefined(ctx.clone())))
                    .catch(&ctx)
                    .unwrap();
            }),
            In::Quit => return,
        }
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("bundle path");
    let src = std::fs::read_to_string(&path).expect("read bundle");
    let (to_js, js_rx) = mpsc::channel();
    let (js_tx, from_js) = mpsc::channel::<Batch>();
    let t0 = Instant::now();
    let js = std::thread::Builder::new()
        .name("effect-js".into())
        .stack_size(8 << 20)
        .spawn(move || js_thread(src, js_rx, js_tx))
        .unwrap();

    // "UI thread": wait for the first-mount batch, find the counter button.
    let mount = from_js.recv().unwrap();
    println!("first batch after {:?}: {} ops", t0.elapsed(), mount.len());
    let button = mount
        .iter()
        .find(|(op, _, k, v)| op == "set" && k == "title" && v.starts_with("Count:"))
        .map(|(_, id, _, _)| *id)
        .expect("button");
    let mut samples = Vec::new();
    for i in 0..200 {
        let t = Instant::now();
        to_js.send(In::Dispatch(button)).unwrap();
        let batch = from_js.recv().unwrap();
        let rtt = t.elapsed();
        samples.push(rtt);
        if i < 3 {
            let title = batch
                .iter()
                .find(|(_, id, k, _)| *id == button && k == "title")
                .map(|b| b.3.clone());
            println!("press {i}: {rtt:?}, {} ops, title {title:?}", batch.len());
        }
    }
    samples.sort();
    println!(
        "round trip over {} presses: p50 {:?}, p99 {:?}, max {:?}",
        samples.len(),
        samples[samples.len() / 2],
        samples[samples.len() * 99 / 100],
        samples[samples.len() - 1]
    );
    to_js.send(In::Quit).unwrap();
    js.join().unwrap();
}
