use boa_engine::property::Attribute;
use boa_engine::{js_string, Context, JsResult, JsValue, NativeFunction, Source};
use std::cell::RefCell;
use std::time::Instant;

const PRELUDE: &str = r#"
globalThis.console = {
  log: (...a) => __log("log", a.map(String).join(" ")),
  error: (...a) => __log("error", a.map(String).join(" ")),
  warn: (...a) => __log("warn", a.map(String).join(" ")),
  info: (...a) => __log("info", a.map(String).join(" ")),
  debug: () => {},
};
globalThis.performance = { now: () => __now() };
const timers = new Map(); let nextTimer = 1;
globalThis.setTimeout = (f, ms = 0, ...args) => { const id = nextTimer++; timers.set(id, { at: __now() + Math.max(0, +ms || 0), f, args }); return id; };
globalThis.clearTimeout = id => { timers.delete(id); };
globalThis.setInterval = (f, ms = 0) => { const id = nextTimer++; const tick = () => { timers.set(id, { at: __now() + ms, f: () => { tick(); f(); }, args: [] }); }; tick(); return id; };
globalThis.clearInterval = globalThis.clearTimeout;
globalThis.__runTimers = now => {
  for (const [id, t] of [...timers].sort((a, b) => a[1].at - b[1].at)) {
    if (t.at <= now && timers.get(id) === t) { timers.delete(id); t.f(...t.args); }
  }
  let next = -1; for (const t of timers.values()) if (next < 0 || t.at < next) next = t.at; return next;
};
// Opaque native nodes: plain frozen objects carrying a host id (a Class in the real crate).
const node = id => Object.freeze({ id });
const listeners = new Map();
globalThis.__suRoot = node(0);
globalThis.__suCreate = (kind, value) => node(__op("create", -1, kind, value));
globalThis.__suInsert = (p, n, b) => { __op("insert", p.id, String(n.id), b ? String(b.id) : ""); };
globalThis.__suRemove = n => { __op("remove", n.id, "", ""); };
globalThis.__suSet = (n, k, v) => { __op("set", n.id, k, v); };
globalThis.__suListen = (n, cb) => { if (cb) listeners.set(n.id, cb); else listeners.delete(n.id); __op("listen", n.id, cb ? "on" : "off", ""); };
globalThis.__suDispatch = (id, payload) => { const cb = listeners.get(id); if (!cb) throw new Error("no listener " + id); cb(payload, true); };
"#;

thread_local! {
    static OPS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static LABELS: RefCell<Vec<(i32, String, String)>> = const { RefCell::new(Vec::new()) };
    static NEXT: RefCell<i32> = const { RefCell::new(1) };
    static START: Instant = Instant::now();
}
fn now() -> f64 {
    START.with(|s| s.elapsed().as_secs_f64() * 1000.0)
}
fn s(ctx: &mut Context, v: &JsValue) -> String {
    v.to_string(ctx)
        .map(|s| s.to_std_string_escaped())
        .unwrap_or_default()
}

fn drain(ctx: &mut Context, label: &str) {
    let t = Instant::now();
    loop {
        ctx.run_jobs().unwrap();
        let run = ctx
            .global_object()
            .get(js_string!("__runTimers"), ctx)
            .unwrap();
        let next = run
            .as_callable()
            .unwrap()
            .call(&JsValue::undefined(), &[JsValue::from(now())], ctx)
            .unwrap()
            .to_number(ctx)
            .unwrap();
        ctx.run_jobs().unwrap();
        let n = now();
        if next >= 0.0 && next - n < 50.0 {
            std::thread::sleep(std::time::Duration::from_secs_f64(
                (next - n).max(0.0) / 1000.0,
            ));
            continue;
        }
        break;
    }
    eprintln!("{label}: {:?}", t.elapsed());
}

fn dispatch(ctx: &mut Context, id: i32, payload: JsValue) -> JsResult<JsValue> {
    let d = ctx.global_object().get(js_string!("__suDispatch"), ctx)?;
    d.as_callable()
        .unwrap()
        .call(&JsValue::undefined(), &[JsValue::from(id), payload], ctx)
}

fn main() {
    let path = std::env::args().nth(1).expect("bundle");
    let src = std::fs::read_to_string(path).unwrap();
    let t0 = Instant::now();
    now();
    let mut ctx = Context::default();
    ctx.register_global_callable(
        js_string!("__log"),
        2,
        NativeFunction::from_fn_ptr(|_, a, c| {
            let l = s(c, &a[0]);
            let m = s(c, &a[1]);
            eprintln!("[js {l}] {m}");
            Ok(JsValue::undefined())
        }),
    )
    .unwrap();
    ctx.register_global_callable(
        js_string!("__now"),
        0,
        NativeFunction::from_fn_ptr(|_, _, _| Ok(JsValue::from(now()))),
    )
    .unwrap();
    ctx.register_global_callable(
        js_string!("__op"),
        4,
        NativeFunction::from_fn_ptr(|_, a, c| {
            let op = s(c, &a[0]);
            let node = a[1].to_i32(c)?;
            let x = s(c, &a[2]);
            let y = s(c, &a[3]);
            let id = if op == "create" {
                NEXT.with(|n| {
                    *n.borrow_mut() += 1;
                    *n.borrow()
                })
            } else {
                node
            };
            if op == "set" {
                LABELS.with(|l| l.borrow_mut().push((id, x.clone(), y.clone())));
            }
            OPS.with(|o| o.borrow_mut().push(format!("{op} {id} {x} {y}")));
            Ok(JsValue::from(id))
        }),
    )
    .unwrap();
    let _ = Attribute::all();
    ctx.eval(Source::from_bytes(PRELUDE)).unwrap();
    let t_ctx = t0.elapsed();
    let t1 = Instant::now();
    if let Err(e) = ctx.eval(Source::from_bytes(&src)) {
        panic!("eval: {e}");
    }
    let t_eval = t1.elapsed();
    drain(&mut ctx, "mount");
    println!(
        "ctx {t_ctx:?} eval {t_eval:?} eval+mount {:?} ops {}",
        t1.elapsed(),
        OPS.with(|o| o.borrow().len())
    );
    let button = LABELS
        .with(|l| {
            l.borrow()
                .iter()
                .find(|(_, k, v)| k == "title" && v.starts_with("Count:"))
                .map(|x| x.0)
        })
        .expect("button");
    for i in 0..3 {
        let t = Instant::now();
        dispatch(&mut ctx, button, JsValue::undefined()).unwrap();
        drain(&mut ctx, "press");
        let title = LABELS.with(|l| {
            l.borrow()
                .iter()
                .rev()
                .find(|(id, k, _)| *id == button && k == "title")
                .unwrap()
                .2
                .clone()
        });
        println!("press {i}: {title} ({:?})", t.elapsed());
    }
    if let Some(prefix) = std::env::args().nth(2) {
        let target = LABELS
            .with(|l| {
                l.borrow()
                    .iter()
                    .rev()
                    .find(|(_, k, v)| k == "title" && v.starts_with(&prefix))
                    .map(|x| x.0)
            })
            .unwrap();
        dispatch(&mut ctx, target, JsValue::undefined()).unwrap();
        drain(&mut ctx, "press2");
        LABELS.with(|l| {
            for x in l.borrow().iter().rev().take(4) {
                println!("  {x:?}")
            }
        });
    }
}
