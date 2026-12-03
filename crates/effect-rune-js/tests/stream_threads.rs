//! 1000 host streams opened and closed: every producer thread exits. Alone in its binary, since
//! it reads the process-wide thread count.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use effect_rune_js::{
    EffectRuntime, HostFunctions, Level, Options, Script, StreamSink, running_host_threads,
};

#[test]
fn a_thousand_open_close_cycles_leave_no_thread_behind() {
    let host = HostFunctions::default()
        .add_stream_blocking("ticks", |(): (), sink: StreamSink<u32>| {
            let mut i = 0;
            while sink.send_blocking(i).is_ok() {
                i += 1;
            }
            Ok::<(), ()>(())
        })
        .add_stream("asyncTicks", |(): (), sink: StreamSink<u32>| async move {
            let mut i = 0;
            while sink.send(i).await.is_ok() {
                i += 1;
            }
            Ok::<(), ()>(())
        });
    let (tx, rx) = mpsc::channel::<String>();
    let tx = std::sync::Mutex::new(tx);
    let options = Options {
        host,
        log: Arc::new(move |level, msg| {
            if level == Level::Info {
                let _ = tx.lock().unwrap().send(msg.to_owned());
            }
        }),
        ..Options::default()
    };
    // Each cycle opens a stream, waits for its first batch, closes it, then opens the next.
    let script = r#"
      var left = 1000
      function cycle() {
        if (left === 0) { console.log("cycles done"); return }
        var name = left % 2 === 0 ? "ticks" : "asyncTicks"
        left--
        var id
        function drain() {
          var b = __rune.pullStream(id)
          if (b.items.length === 0) return
          __rune.closeStream(id)
          Promise.resolve().then(cycle)
        }
        id = __rune.openStream(name, null, { capacity: 4 }, drain)
        Promise.resolve().then(drain)
      }
      cycle()
    "#;
    let before = running_host_threads();
    let rt = EffectRuntime::start(
        Script::bytes("cycles.js", script.as_bytes().to_vec()),
        options,
        |_| {},
    );
    let line = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("the cycles finished");
    assert_eq!(line, "cycles done");
    let deadline = Instant::now() + Duration::from_secs(10);
    while running_host_threads() > before {
        assert!(
            Instant::now() < deadline,
            "{} host threads still running",
            running_host_threads() - before
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    rt.shutdown();
}
