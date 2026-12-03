//! `examples/notes` end to end, headless: the real bundle on the runner's state and services,
//! driven by keys and presses. It covers what the example is for: the first-run notes, the menu
//! bar's key equivalents, find in the preview, the delete sheet over the window, and notes that
//! survive a restart.

use std::path::{Path, PathBuf};
use std::process::Command;

use effect_rune_js::testing::Harness;
use effect_rune_runner::{Config, Runner, RunnerState, on_key, view};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("effect-rune-runner-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `effect-rune bundle` of the notes app (dev conditions) into `dir/app.js`.
fn bundle(dir: &Path) -> PathBuf {
    let out = dir.join("app.js");
    let bun = std::env::var("BUN").unwrap_or_else(|_| "bun".into());
    let status = Command::new(bun)
        .current_dir(repo().join("examples/notes"))
        .arg(repo().join("packages/effect-rune/cli/main.js"))
        .args(["bundle", "main.ts", "--dev", "-o", out.to_str().unwrap()])
        .stdout(std::process::Stdio::null())
        .status()
        .expect("bun (run `bun install` at the repo root first)");
    assert!(status.success(), "effect-rune bundle failed");
    out
}

fn runner(dir: &Path, app: PathBuf) -> Runner {
    Runner::new(Config {
        parts: vec![app],
        app_id: "dev.effect-rune.notes-test".into(),
        ..Config::default()
    })
    .dirs_root(dir.join("app"))
}

fn start(r: &Runner) -> Harness<RunnerState> {
    let mut h = Harness::start_with(
        r.script(),
        r.options(),
        r.state(),
        view,
        |s| &mut s.fx,
        (1180.0, 760.0),
    );
    h.rt.on_key = Some(on_key);
    h
}

#[test]
fn notes_seed_find_delete_and_persist() {
    let dir = temp("notes");
    let app = bundle(&dir);
    let r = runner(&dir, app);
    let file = dir.join("app/data/notes.json");

    // A first run shows the seeded notes and saves them.
    let mut h = start(&r);
    h.until("seeded", |h| h.has_text("Welcome to Notes"));
    for title in [
        "Architecture sketch",
        "Reading list",
        "Why effects? A long read",
    ] {
        assert!(h.has_text(title), "{title} missing");
    }
    assert_eq!(h.text_of("count"), "4 notes");
    h.until("seed saved", |_| file.exists());

    // A note with comments shows them in the inspector.
    h.press("note-architecture");
    h.until("two comments", |h| h.text_of("comments-count") == "2");

    // ⌘F opens the find bar on the long note and counts the matches.
    h.press("note-long-read");
    h.until("long note", |h| h.has_text("Part 1"));
    h.chord("mod+f");
    h.until("find bar", |h| h.focus_within("find-field"));
    h.type_text("effect");
    h.until("matches counted", |h| {
        h.text_of("find-count").contains(" of ") || h.text_of("find-count").ends_with("matches")
    });
    h.chord("escape");
    h.until("find closed", |h| h.element("find-bar").is_none());

    // ⌘N makes a note; ⇧⌘⌫ asks before deleting; Cancel keeps the note, Delete removes it.
    h.chord("mod+n");
    h.until("a new note", |h| h.text_of("count") == "5 notes");
    // The new note's editor has the keys; the list row hands them back to the window.
    h.press("note-welcome");
    h.until("welcome open", |h| h.has_text("Try this"));
    h.chord("mod+shift+backspace");
    h.until("the sheet", |h| h.element("delete-cancel").is_some());
    h.press("delete-cancel");
    h.until("sheet closed", |h| h.element("delete-cancel").is_none());
    assert_eq!(h.text_of("count"), "5 notes");
    h.chord("mod+shift+backspace");
    h.until("the sheet again", |h| h.element("delete-cancel").is_some());
    h.press("delete-confirm");
    h.until("deleted", |h| h.text_of("count") == "4 notes");

    // Deleting a note removes it from disk.
    h.press("note-reading");
    h.until("reading list", |h| {
        h.has_text("Things to read next, and why.")
    });
    h.chord("mod+shift+backspace");
    h.until("the sheet for reading", |h| {
        h.element("delete-cancel").is_some()
    });
    h.press("delete-confirm");
    h.until("three left", |h| h.text_of("count") == "3 notes");
    h.until("saved without it", |_| {
        std::fs::read_to_string(&file).is_ok_and(|s| !s.contains("Reading list"))
    });
    h.shutdown();

    // A new run reads the file back: no seeds again, and the two deleted notes stay gone.
    let mut h = start(&r);
    h.until("reloaded", |h| h.has_text("Architecture sketch"));
    assert_eq!(h.text_of("count"), "3 notes");
    assert!(!h.has_text("Reading list") && !h.has_text("Welcome to Notes"));
    h.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
