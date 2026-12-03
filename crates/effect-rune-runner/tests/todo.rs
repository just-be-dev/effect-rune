//! The runner end to end, headless: `examples/todo-ts` bundled by the `effect-rune` CLI, run with
//! the runner's state, services and script exactly as the binary would, driven by real input.

use std::path::{Path, PathBuf};
use std::process::Command;

use effect_rune::MenuEntry;
use effect_rune_js::testing::Harness;
use effect_rune_runner::{Config, Runner, RunnerState, on_key, view};
use rune::Key;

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

/// Runs the `effect-rune` CLI in `cwd`, under Bun (the repo's JS tool; Node works the same).
fn cli(cwd: &Path, args: &[&str]) {
    let bun = std::env::var("BUN").unwrap_or_else(|_| "bun".into());
    let status = Command::new(bun)
        .current_dir(cwd)
        .arg(repo().join("packages/effect-rune/cli/main.js"))
        .args(args)
        .stdout(std::process::Stdio::null())
        .status()
        .expect("bun (run `bun install` at the repo root first)");
    assert!(status.success(), "effect-rune {args:?} failed");
}

/// `effect-rune bundle` (dev conditions, source map alongside) into `dir/app.js`.
fn bundle(dir: &Path) -> PathBuf {
    let out = dir.join("app.js");
    cli(
        &repo().join("examples/todo-ts"),
        &["bundle", "main.ts", "--dev", "-o", out.to_str().unwrap()],
    );
    out
}

fn runner(dir: &Path, app: PathBuf) -> Runner {
    Runner::new(Config {
        parts: vec![app],
        app_id: "dev.effect-rune.todo-test".into(),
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
        (520.0, 640.0),
    );
    // The window's key handler, as `Runner::run` installs it.
    h.rt.on_key = Some(on_key);
    h
}

/// The menu item keyed `id`: (label, enabled, checked).
fn menu_item(h: &Harness<RunnerState>, id: &str) -> Option<(String, bool, bool)> {
    fn find(entries: &[MenuEntry], id: &str) -> Option<(String, bool, bool)> {
        entries.iter().find_map(|e| match e {
            MenuEntry::Item {
                id: i,
                label,
                enabled,
                checked,
                ..
            } if i == id => Some((label.clone(), *enabled, *checked)),
            MenuEntry::Submenu { entries, .. } => find(entries, id),
            _ => None,
        })
    }
    h.rt.state
        .fx
        .menus()
        .iter()
        .find_map(|m| find(&m.entries, id))
}

#[test]
fn todos_add_toggle_remove_and_persist() {
    let dir = temp("todo");
    let app = bundle(&dir);
    let r = runner(&dir, app);
    let file = dir.join("app/data/todos.json");

    let mut h = start(&r);
    h.until("loaded", |h| h.has_text("Nothing to do yet."));
    for text in ["Buy milk", "Write the report"] {
        h.press("draft");
        h.type_text(text);
        h.key(Key::Enter);
        h.until(text, |h| h.has_text(text));
        // The field clears once the Model's `draft: ""` arrives.
        h.until("the field cleared", |h| {
            h.field("draft").as_deref() == Some("")
        });
    }
    h.until("2 left", |h| h.text_of("left") == "2 items left");
    h.until("saved", |_| {
        std::fs::read_to_string(&file).is_ok_and(|s| s.contains("Write the report"))
    });

    h.press("done-1");
    h.until("1 left", |h| h.text_of("left") == "1 item left");
    h.press("filter-done");
    h.until("done filter", |h| !h.has_text("Write the report"));
    h.press("filter-all");
    h.until("all filter", |h| h.has_text("Write the report"));
    h.press("remove-2");
    h.until("removed", |h| !h.has_text("Write the report"));
    h.until("saved after remove", |_| {
        std::fs::read_to_string(&file).is_ok_and(|s| !s.contains("Write the report"))
    });
    h.shutdown();

    // A new run reads the file back.
    let mut h = start(&r);
    h.until("reloaded from disk", |h| h.has_text("Buy milk"));
    assert_eq!(h.text_of("left"), "0 items left");
    h.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Menus and shortcuts (docs/DESIGN.md section 4.8) through the runner: key equivalents fire
/// their items, the Model drives enabled and checked states, and a focused field keeps its keys.
#[test]
fn menus_and_shortcuts_drive_the_app() {
    let dir = temp("keys");
    let app = bundle(&dir);
    let r = runner(&dir, app);
    let mut h = start(&r);
    h.until("loaded", |h| h.has_text("Nothing to do yet."));
    h.until("the menus", |h| {
        menu_item(h, "menu-new").is_some_and(|i| i.1)
    });
    let titles: Vec<_> =
        h.rt.state
            .fx
            .menus()
            .iter()
            .map(|m| m.title.clone())
            .collect();
    assert_eq!(titles, ["Todos", "Edit"]);
    assert_eq!(
        menu_item(&h, "menu-clear"),
        Some(("Clear Done".into(), false, false))
    );
    assert_eq!(menu_item(&h, "menu-filter-all").map(|i| i.2), Some(true));

    // ⌘N focuses the draft; typing goes into it, Escape (scoped to the row) clears it.
    assert!(!h.focus_within("draft"));
    h.chord("mod+n");
    h.until("the draft focused", |h| h.focus_within("draft"));
    h.type_text("Buy milk");
    h.until("typed", |h| h.field("draft").as_deref() == Some("Buy milk"));
    h.chord("escape");
    h.until("Escape cleared the draft", |h| {
        h.field("draft").as_deref() == Some("")
    });
    h.type_text("Buy milk");
    h.key(Key::Enter);
    h.until("added", |h| h.has_text("Buy milk"));

    // ⌘2 (still in the field) switches the filter; the menu's check follows the Model.
    assert!(h.focus_within("draft"));
    h.chord("mod+2");
    h.until("active checked", |h| {
        menu_item(h, "menu-filter-active").is_some_and(|i| i.2)
    });
    assert_eq!(menu_item(&h, "menu-filter-all").map(|i| i.2), Some(false));

    // ⇧⌘⌫ is disabled until something is done, then clears it.
    h.chord("mod+shift+backspace");
    h.pump();
    assert!(h.has_text("Buy milk"));
    h.chord("mod+1");
    h.until("all checked", |h| {
        menu_item(h, "menu-filter-all").is_some_and(|i| i.2)
    });
    h.press("done-1");
    h.until("clear enabled", |h| {
        menu_item(h, "menu-clear").is_some_and(|i| i.1)
    });
    h.chord("mod+shift+backspace");
    h.until("cleared", |h| !h.has_text("Buy milk"));
    h.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// `run --watch`'s loop without the window: the two-part dev bundle, an edit to the view, the
/// app part rebuilt and swapped in, the Model (the todos, the draft) kept.
#[test]
fn a_view_edit_hot_swaps_and_keeps_the_model() {
    let dir = temp("hot");
    // In the example's folder, so its imports resolve; `target/` is ignored.
    let src = repo().join("examples/todo-ts/target/hot-test");
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    let example = repo().join("examples/todo-ts");
    let app = std::fs::read_to_string(example.join("app.ts")).unwrap();
    std::fs::write(src.join("app.ts"), &app).unwrap();
    std::fs::copy(example.join("main.ts"), src.join("main.ts")).unwrap();
    let out = dir.join("parts");
    cli(
        &src,
        &["bundle", "main.ts", "--split", out.to_str().unwrap()],
    );

    let r = Runner::new(Config {
        parts: vec![out.join("vendor.js"), out.join("app.js")],
        app_id: "dev.effect-rune.todo-hot".into(),
        watch: true,
        ..Config::default()
    })
    .dirs_root(dir.join("app"));
    let mut h = start(&r);
    h.until("loaded", |h| h.has_text("Nothing to do yet."));
    h.press("draft");
    h.type_text("Keep me");
    h.key(Key::Enter);
    h.until("added", |h| h.has_text("Keep me"));
    h.until("the field cleared", |h| {
        h.field("draft").as_deref() == Some("")
    });
    h.type_text("half typed");
    h.until("the draft", |h| {
        h.field("draft").as_deref() == Some("half typed")
    });

    std::fs::write(
        src.join("app.ts"),
        app.replace(r#"children("Todos")"#, r#"children("Tasks")"#)
            .replace(r#"label("New Todo")"#, r#"label("New Task")"#),
    )
    .unwrap();
    cli(
        &src,
        &["bundle", "main.ts", "--split", out.to_str().unwrap()],
    );
    let swapped = h.reload(r.app_part().expect("a two-part bundle"));
    assert_eq!(swapped, Ok(true), "logs: {:?}", h.logs());
    h.until("the new view", |h| h.has_text("Tasks"));
    // The menus are the new code's.
    assert_eq!(
        menu_item(&h, "menu-new").map(|i| i.0).as_deref(),
        Some("New Task")
    );
    assert_eq!(h.rt.state.fx.menus().len(), 2, "replaced, not added");
    assert!(h.has_text("Keep me"), "the todos stayed: {:?}", h.texts());
    assert_eq!(
        h.field("draft").as_deref(),
        Some("half typed"),
        "the draft stayed"
    );

    // A Model schema change cannot swap: the runner restarts instead.
    let changed = app.replace(
        "error: Schema.String\n})",
        "error: Schema.String,\n  extra: Schema.Number\n})",
    );
    assert_ne!(changed, app, "the edit applies");
    std::fs::write(src.join("app.ts"), changed).unwrap();
    cli(
        &src,
        &["bundle", "main.ts", "--split", out.to_str().unwrap()],
    );
    assert_eq!(h.reload(r.app_part().unwrap()), Ok(false));
    h.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&src);
}
