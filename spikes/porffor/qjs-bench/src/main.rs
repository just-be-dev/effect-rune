//! rquickjs baseline for the Porffor spike: the effect-rune-js event loop reduced to its core
//! (drain jobs, run due timers through `__rune.runTimers`, sleep until the next one).
use rquickjs::{Context, Function, Object, Runtime};
use std::time::{Duration, Instant};

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let start = Instant::now();
    let rt = Runtime::new().unwrap();
    rt.set_memory_limit(64 << 20);
    let cx = Context::full(&rt).unwrap();
    cx.with(|ctx| {
        let g = ctx.globals();
        g.set(
            "__now",
            Function::new(ctx.clone(), move || start.elapsed().as_secs_f64() * 1000.0).unwrap(),
        )
        .unwrap();
        g.set(
            "__log",
            Function::new(ctx.clone(), |_level: String, msg: String| println!("{msg}")).unwrap(),
        )
        .unwrap();
        for f in &files {
            let src = std::fs::read(f).unwrap();
            if let Err(e) = ctx.eval::<(), _>(src) {
                let ex = ctx.catch();
                panic!("{f}: {e} {ex:?}");
            }
        }
    });
    loop {
        cx.with(|ctx| ctx.drain_jobs().unwrap());
        let next: f64 = cx.with(|ctx| {
            let rune: Object = ctx.globals().get("__rune").unwrap();
            let run: Function = rune.get("runTimers").unwrap();
            run.call((start.elapsed().as_secs_f64() * 1000.0,)).unwrap()
        });
        if rt.is_job_pending() || next == 0.0 {
            continue;
        }
        if next < 0.0 {
            break;
        }
        let wait = next - start.elapsed().as_secs_f64() * 1000.0;
        if wait > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(wait / 1000.0));
        }
    }
    let usage = rt.memory_usage();
    println!("qjs_heap_bytes {}", usage.memory_used_size);
}
