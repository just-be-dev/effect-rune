//! Spike: does an Effect v4 + @effect/ui bundle (effect-swiftui's counter, built as an IIFE)
//! run inside rquickjs with a mock host bridge, microtasks and timers driven from Rust?

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use rquickjs::{CatchResultExt, Context, Function, Object, Runtime, Value};

const PRELUDE: &str = include_str!("prelude.js");

#[derive(Default)]
struct Host {
    next: i32,
    ops: Vec<String>,
    labels: Vec<(i32, String, String)>,
}

fn main() {
    let path = std::env::args().nth(1).expect("bundle path");
    let src = std::fs::read_to_string(&path).expect("read bundle");
    let t0 = Instant::now();
    let rt = Runtime::new().unwrap();
    rt.set_memory_limit(64 << 20);
    rt.set_max_stack_size(1 << 20);
    let ctx = Context::full(&rt).unwrap();
    let host = Rc::new(RefCell::new(Host {
        next: 1,
        ..Default::default()
    }));
    let start = Instant::now();

    ctx.with(|ctx| {
        let g: Object = ctx.globals();
        g.set(
            "__log",
            Function::new(ctx.clone(), |lvl: String, msg: String| {
                eprintln!("[js {lvl}] {msg}")
            })
            .unwrap(),
        )
        .unwrap();
        g.set(
            "__now",
            Function::new(ctx.clone(), move || start.elapsed().as_secs_f64() * 1000.0).unwrap(),
        )
        .unwrap();
        let h = host.clone();
        g.set(
            "__op",
            Function::new(
                ctx.clone(),
                move |op: String, node: i32, a: String, b: String| -> i32 {
                    let mut h = h.borrow_mut();
                    let id = if op == "create" {
                        h.next += 1;
                        h.next
                    } else {
                        node
                    };
                    if op == "set" {
                        h.labels.push((id, a.clone(), b.clone()));
                    }
                    h.ops.push(format!("{op} {id} {a} {b}"));
                    id
                },
            )
            .unwrap(),
        )
        .unwrap();
        ctx.eval::<(), _>(PRELUDE).catch(&ctx).unwrap();
    });
    let t_ctx = t0.elapsed();

    let t1 = Instant::now();
    ctx.with(|ctx| {
        if let Err(e) = ctx.eval::<Value, _>(src.as_bytes()).catch(&ctx) {
            panic!("eval failed: {e}");
        }
    });
    let t_eval = t1.elapsed();
    let drain = |label: &str| {
        let t = Instant::now();
        let mut jobs = 0;
        loop {
            while rt.is_job_pending() {
                ctx.with(|ctx| ctx.drain_jobs())
                    .map_err(|_| "job failed")
                    .unwrap();
                jobs += 1;
            }
            let next: f64 = ctx.with(|ctx| {
                let run: Function = ctx.globals().get("__runTimers").unwrap();
                run.call((start.elapsed().as_secs_f64() * 1000.0,))
                    .catch(&ctx)
                    .unwrap()
            });
            if rt.is_job_pending() {
                continue;
            }
            // Only wait for timers due within 50 ms (Effect's scheduler yields via setTimeout 0).
            let now = start.elapsed().as_secs_f64() * 1000.0;
            if next >= 0.0 && next - now < 50.0 {
                std::thread::sleep(std::time::Duration::from_secs_f64(
                    ((next - now).max(0.0)) / 1000.0,
                ));
                continue;
            }
            break;
        }
        eprintln!("{label}: {jobs} jobs in {:?}", t.elapsed());
    };
    drain("mount");
    let t_mount = t1.elapsed();
    let n_mount = host.borrow().ops.len();
    println!(
        "ctx {:?}, eval {:?}, eval+mount {:?}, {} host ops",
        t_ctx, t_eval, t_mount, n_mount
    );
    for op in host.borrow().ops.iter().take(40) {
        println!("  {op}");
    }

    if let Some(prefix) = std::env::args().nth(2) {
        for round in 0..2 {
            let target = host
                .borrow()
                .labels
                .iter()
                .rev()
                .find(|(_, k, v)| k == "title" && v.starts_with(&prefix))
                .map(|(id, _, _)| *id)
                .expect("target");
            ctx.with(|ctx| {
                let d: Function = ctx.globals().get("__suDispatch").unwrap();
                d.call::<_, ()>((target, Value::new_undefined(ctx.clone())))
                    .catch(&ctx)
                    .unwrap();
            });
            drain("press");
            let h = host.borrow();
            let mut last = std::collections::BTreeMap::new();
            for (id, k, v) in &h.labels {
                last.insert((*id, k.clone()), v.clone());
            }
            println!("round {round}:");
            for ((id, k), v) in last {
                println!("  {id}.{k} = {v:?}");
            }
        }
        return;
    }
    // Press the button: find the node whose title starts with "Count:".
    let button = host
        .borrow()
        .labels
        .iter()
        .find(|(_, k, v)| k == "title" && v.starts_with("Count:"))
        .map(|(id, _, _)| *id)
        .expect("button");
    for i in 0..3 {
        let t = Instant::now();
        ctx.with(|ctx| {
            let d: Function = ctx.globals().get("__suDispatch").unwrap();
            d.call::<_, ()>((button, Value::new_undefined(ctx.clone())))
                .catch(&ctx)
                .unwrap();
        });
        drain("press");
        let h = host.borrow();
        let last = h
            .labels
            .iter()
            .rev()
            .find(|(id, k, _)| *id == button && k == "title")
            .unwrap();
        println!("press {i}: title = {:?} ({:?})", last.2, t.elapsed());
    }
    println!("total ops {}", host.borrow().ops.len());
    // Slider change then press: step 1 + round(0.5*9)=6 (round half up = 5?) — just print.
    let slider = host
        .borrow()
        .ops
        .iter()
        .find_map(|o| {
            o.strip_prefix("create ")
                .filter(|r| r.contains("slider"))
                .map(|r| r.split(' ').next().unwrap().parse::<i32>().unwrap())
        })
        .unwrap();
    ctx.with(|ctx| {
        let d: Function = ctx.globals().get("__suDispatch").unwrap();
        d.call::<_, ()>((slider, 0.5f64)).catch(&ctx).unwrap();
    });
    drain("slider");
    let h = host.borrow();
    let step = h
        .labels
        .iter()
        .rev()
        .find(|(_, k, v)| k == "value" && v.starts_with("Step:"))
        .unwrap();
    println!(
        "after slider: {:?}; heap {:?}",
        step.2,
        rt.memory_usage().memory_used_size
    );
}
