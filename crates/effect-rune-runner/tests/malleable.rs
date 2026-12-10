//! The malleable loop end to end, headless (`examples/malleable`, docs/DESIGN.md section 8): the
//! app's own editor applies an edit (write, type-check with the real `tsc`, rebuild with the real
//! CLI, reload), Model state comes back through `LiveStore` across restarts, a Model schema that
//! no longer fits the snapshot falls back to `init` and undo restores it, and a type error blocks
//! the swap.
//!
//! The runner's reload (`Runner::start`) needs a window; here the `LiveCode` reload callback
//! only raises a flag and the test does what the runner's `reload` does: hot swap the app part,
//! else restart the script with the same store.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use effect_rune_js::Options;
use effect_rune_js::testing::Harness;
use effect_rune_runner::live_code::Outcome;
use effect_rune_runner::{Config, LiveCode, LiveCodeConfig, Runner, RunnerState, on_key, view};

/// How long a wait on an in-app Apply may take: a cold `tsc` plus a bundle, which a machine
/// busy with the rest of the workspace's tests can stretch well past the harness's default.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// The repo root. Not `canonicalize`d: on Windows that gives a `\\?\` path, which `tsc -p`
/// does not accept.
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn bun() -> String {
    std::env::var("BUN").unwrap_or_else(|_| "bun".into())
}

fn cli_main() -> String {
    repo()
        .join("packages/effect-rune/cli/main.js")
        .to_string_lossy()
        .into_owned()
}

/// The example copied into its own `target/` (ignored), so edits leave the repo alone and its
/// imports still resolve from the workspace's `node_modules`.
fn sandbox() -> PathBuf {
    let example = repo().join("examples/malleable");
    let src = example.join(format!("target/live-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    for f in [
        "app.ts",
        "counter.ts",
        "editor.ts",
        "main.ts",
        "tsconfig.json",
    ] {
        std::fs::copy(example.join(f), src.join(f)).unwrap();
    }
    src
}

struct Live {
    src: PathBuf,
    out: PathBuf,
    runner: Runner,
    code: LiveCode,
    reloads: Arc<AtomicUsize>,
}

impl Live {
    fn new() -> Self {
        let src = sandbox();
        let out = src.join("parts");
        let bundle = vec![
            bun(),
            cli_main(),
            "bundle".into(),
            "main.ts".into(),
            "--split".into(),
            out.to_string_lossy().into_owned(),
        ];
        let tsc = typescript_bin(&repo().join("examples/malleable"));
        let check = vec![
            bun(),
            tsc.to_string_lossy().into_owned(),
            "--noEmit".into(),
            "--pretty".into(),
            "false".into(),
            "-p".into(),
            src.to_string_lossy().into_owned(),
        ];
        let config = LiveCodeConfig {
            root: src.clone(),
            bundle: bundle.clone(),
            check,
        };
        let status = Command::new(&bundle[0])
            .args(&bundle[1..])
            .current_dir(&src)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("bun (run `bun install` at the repo root first)");
        assert!(status.success(), "the first bundle failed");
        let runner = Runner::new(Config {
            parts: vec![out.join("vendor.js"), out.join("app.js")],
            app_id: "dev.effect-rune.malleable-test".into(),
            live_code: Some(Box::new(config.clone())),
            ..Config::default()
        })
        .dirs_root(src.join("app"));
        let reloads = Arc::new(AtomicUsize::new(0));
        let flag = reloads.clone();
        let code = LiveCode::new(&config, move || {
            flag.fetch_add(1, Ordering::SeqCst);
        });
        Live {
            src,
            out,
            runner,
            code,
            reloads,
        }
    }

    /// The runner's options with the `LiveCode` host functions, as `Runner::start` builds them.
    fn options(&self) -> Options {
        let mut o = self.runner.options();
        o.host = self.code.install(o.host);
        o
    }

    fn start(&self) -> Harness<RunnerState> {
        let mut h = Harness::start_with(
            self.runner.script(),
            self.options(),
            self.runner.state(),
            view,
            |s| &mut s.fx,
            (1100.0, 760.0),
        );
        h.rt.on_key = Some(on_key);
        h
    }

    /// Waits for `LiveCode` to ask for reload number `n`, then reloads as the runner does.
    /// `true` when it hot swapped.
    fn reload(&self, h: &mut Harness<RunnerState>, n: usize) -> bool {
        h.until_within(&format!("reload request {n}"), CHECK_TIMEOUT, |_| {
            self.reloads.load(Ordering::SeqCst) >= n
        });
        match h.reload(self.runner.app_part().unwrap()) {
            Ok(true) => true,
            _ => {
                h.restart(self.runner.script(), self.options());
                false
            }
        }
    }

    fn counter_ts(&self) -> String {
        std::fs::read_to_string(self.src.join("counter.ts")).unwrap()
    }
}

/// The example's `tsc`, found as Node resolves `typescript` from `dir` (Bun links it into the
/// package's `node_modules` or hoists it to the workspace root, depending on its linker), through
/// the package's `bin` since its `exports` hide `bin/`.
fn typescript_bin(dir: &Path) -> PathBuf {
    let package = dir
        .ancestors()
        .map(|d| d.join("node_modules/typescript"))
        .find(|p| p.join("package.json").is_file())
        .expect("typescript installed (bun install)");
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(package.join("package.json")).unwrap())
            .unwrap();
    let bin = match &manifest["bin"] {
        serde_json::Value::String(s) => s.as_str(),
        bin => bin["tsc"].as_str().expect("typescript's bin.tsc"),
    };
    package.join(bin)
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.src);
        let _ = std::fs::remove_dir_all(&self.out);
    }
}

/// Some text on screen contains `part`.
fn shows(h: &Harness<RunnerState>, part: &str) -> bool {
    h.texts().iter().any(|t| t.contains(part))
}

fn count(h: &Harness<RunnerState>) -> String {
    h.text_of("count")
}

#[test]
fn state_survives_edits_and_type_errors_block_the_swap() {
    let live = Live::new();
    let mut h = live.start();
    h.until("the counter", |h| count(h) == "0");
    h.until("the editor read counter.ts", |h| {
        h.field("source")
            .is_some_and(|s| s.contains("LiveStore.persist"))
    });
    for _ in 0..3 {
        h.press("inc");
    }
    h.until("count 3", |h| count(h) == "3");

    // 1. From the app's own editor: a comment at the end, Apply. It checks, builds and swaps.
    h.press("source");
    h.chord("ctrl+end");
    h.type_text("\n// edited in the app\n");
    h.until("the edit in the model", |h| {
        h.field("source")
            .is_some_and(|s| s.ends_with("// edited in the app\n"))
    });
    let t = Instant::now();
    h.press("apply");
    let hot = live.reload(&mut h, 1);
    eprintln!(
        "UI apply → reload: {:?} (hot: {hot}); {:?}",
        t.elapsed(),
        live.code.status().last
    );
    assert!(live.counter_ts().ends_with("// edited in the app\n"));
    h.until_within("the outcome", CHECK_TIMEOUT, |h| {
        shows(h, "counter.ts: applied: check")
    });
    assert_eq!(count(&h), "3", "the Model stayed");

    // 2. An `init` edit (step 1 → 5): the Model schema is the same, so it hot swaps and the
    // running Model (count 3, step 1) stays. Then the script restarts outright (the runner's
    // `restart`, a crash, a vendor change): a fresh QuickJS runtime, and the count still comes back,
    // from the store this time.
    let source = live.counter_ts();
    let edited = source.replace("step: 1, log: []", "step: 5, log: []");
    assert_ne!(edited, source);
    let outcome = live.code.apply("counter.ts", &edited).unwrap();
    let Outcome::Applied { timings, .. } = &outcome else {
        panic!("{outcome:?}")
    };
    eprintln!("init edit: {timings:?}");
    assert!(live.reload(&mut h, 2), "an init edit hot swaps");
    assert_eq!(count(&h), "3");
    let t = Instant::now();
    h.restart(live.runner.script(), live.options());
    h.until("count 3 after the restart", |h| count(h) == "3");
    eprintln!("restart to the restored count: {:?}", t.elapsed());
    assert!(
        h.has_text("+1"),
        "the stored step, not init's: {:?}",
        h.texts()
    );

    // 3. A breaking schema change: `count` becomes a string. The snapshot does not decode, the
    // counter starts fresh, and the editor says so.
    let breaking = live
        .counter_ts()
        .replace("count: Schema.Number", "count: Schema.String")
        .replace(
            "init: () => ({ count: 0,",
            "init: () => ({ count: \"fresh\",",
        )
        .replace(
            "count: model.count + model.step",
            "count: model.count + \"+\"",
        )
        .replace(
            "count: model.count - model.step",
            "count: model.count + \"-\"",
        )
        .replace("count: 0, log", "count: \"\", log")
        .replace("String(model.count)", "model.count");
    let outcome = live.code.apply("counter.ts", &breaking).unwrap();
    assert!(matches!(outcome, Outcome::Applied { .. }), "{outcome:?}");
    assert!(!live.reload(&mut h, 3), "a Model schema change restarts");
    h.until("the fresh counter", |h| count(h) == "fresh");
    h.until("the fallback notice", |h| {
        shows(h, "Counter: the saved state no longer fits")
    });

    // 4. Undo: the old schema finds the stale snapshot, and the count is back.
    live.code.undo().unwrap();
    assert!(!live.reload(&mut h, 4), "and so does its undo");
    h.until("count 3 after the undo", |h| count(h) == "3");

    // 5. A type error: rejected, the file is put back, nothing reloads, the state stays.
    let before = live.counter_ts();
    let bad = before.replace(
        "count: model.count + model.step",
        "count: String(model.count)",
    );
    assert_ne!(bad, before);
    let outcome = live.code.apply("counter.ts", &bad).unwrap();
    let Outcome::Rejected {
        diagnostics,
        timings,
        ..
    } = &outcome
    else {
        panic!("{outcome:?}")
    };
    eprintln!("rejected in {timings:?}: {diagnostics:?}");
    assert!(
        diagnostics
            .iter()
            .any(|d| d.file.ends_with("counter.ts") && d.code.starts_with("TS")),
        "{diagnostics:?}"
    );
    assert_eq!(live.counter_ts(), before, "the file is put back");
    h.settle(Duration::from_millis(200));
    assert_eq!(live.reloads.load(Ordering::SeqCst), 4, "no reload");
    assert_eq!(count(&h), "3");
    h.shutdown();
}
