//! [`LiveCode`] (experimental): the app edits its own source from inside the window. docs/DESIGN.md
//! section 8.
//!
//! One edit is: write the file, type-check the project, rebuild the bundle, reload the script.
//! A type error or a failed build puts the file back as it was and reports why; the running
//! script is not touched. Every applied edit goes on an undo stack, which lives here, in the
//! host, so it outlives the script the edit replaced. Component state survives the reload through
//! the runtime's `LiveStore` (or the hot swap, when the change allows one).
//!
//! The type checker is a command behind [`Checker`] (`tsc --noEmit` of TypeScript 7, which is
//! tsgo, by default; `tsrs --noEmit` speaks the same output). A long-lived checker process (an
//! LSP or API mode) can implement the trait later for warm checks.

use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use effect_rune_js::HostFunctions;
use serde::{Deserialize, Serialize};

/// What `--live-code` carries (JSON): where the source is and how to rebuild and check it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LiveCodeConfig {
    /// The app's source folder. Edits stay inside it; the commands run in it.
    pub root: PathBuf,
    /// Rebuilds the bundle parts the runner runs, in place (argv).
    pub bundle: Vec<String>,
    /// Type-checks the project (argv), printing `file(line,col): error TSxxxx: message` lines.
    /// Empty: no check.
    #[serde(default)]
    pub check: Vec<String>,
}

/// One type error.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    /// Relative to the root, as the checker printed it.
    pub file: String,
    pub line: u32,
    pub column: u32,
    /// `TS2322`.
    pub code: String,
    /// The message, with its continuation lines.
    pub message: String,
}

/// What a check found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckReport {
    pub ok: bool,
    pub diagnostics: Vec<Diagnostic>,
    /// The checker's output, for a failure it printed in no known shape (a bad tsconfig).
    pub output: String,
}

/// A type checker for the project in `root`.
pub trait Checker: Send + Sync {
    /// `Err` when the checker could not run at all.
    fn check(&self, root: &Path) -> Result<CheckReport, String>;
}

/// A checker that runs a command and reads `tsc --pretty false` output: tsgo (`tsc` of
/// TypeScript 7), `tsrs --noEmit`, or `tsc` 5.
pub struct CommandChecker {
    argv: Vec<String>,
}

impl CommandChecker {
    pub fn new(argv: Vec<String>) -> Self {
        CommandChecker { argv }
    }
}

impl Checker for CommandChecker {
    fn check(&self, root: &Path) -> Result<CheckReport, String> {
        let Some((program, args)) = self.argv.split_first() else {
            return Ok(CheckReport {
                ok: true,
                ..CheckReport::default()
            });
        };
        let out = Command::new(program)
            .args(args)
            .current_dir(root)
            .output()
            .map_err(|e| format!("running {program}: {e}"))?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        let diagnostics = parse_diagnostics(&text);
        Ok(CheckReport {
            ok: out.status.success() && diagnostics.is_empty(),
            diagnostics,
            output: text,
        })
    }
}

/// The `file(line,col): error TSxxxx: message` lines of a checker's output, each with the
/// indented lines after it.
pub fn parse_diagnostics(text: &str) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = Vec::new();
    for line in text.lines() {
        if let Some(d) = parse_line(line) {
            out.push(d);
        } else if let Some(last) = out.last_mut()
            && line.starts_with(' ')
            && !line.trim().is_empty()
        {
            last.message.push('\n');
            last.message.push_str(line.trim_end());
        }
    }
    out
}

fn parse_line(line: &str) -> Option<Diagnostic> {
    let (head, rest) = line.split_once("): error ")?;
    let (file, pos) = head.rsplit_once('(')?;
    let (l, c) = pos.split_once(',')?;
    let (code, message) = rest.split_once(": ")?;
    if !code.starts_with("TS") {
        return None;
    }
    Some(Diagnostic {
        file: file.trim().to_owned(),
        line: l.trim().parse().ok()?,
        column: c.trim().parse().ok()?,
        code: code.to_owned(),
        message: message.to_owned(),
    })
}

/// Milliseconds each phase of an edit took (0: it did not run).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timings {
    pub write_ms: f64,
    pub check_ms: f64,
    pub bundle_ms: f64,
}

/// How an edit, an undo or a rebuild went.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "_tag")]
pub enum Outcome {
    /// The new code is built and the script is reloading onto it.
    #[serde(rename_all = "camelCase")]
    Applied {
        file: String,
        timings: Timings,
        undo_depth: usize,
    },
    /// The checker found errors: the file is as it was.
    #[serde(rename_all = "camelCase")]
    Rejected {
        file: String,
        diagnostics: Vec<Diagnostic>,
        output: String,
        timings: Timings,
    },
    /// The bundle did not build: the file is as it was.
    #[serde(rename_all = "camelCase")]
    BuildFailed {
        file: String,
        message: String,
        timings: Timings,
    },
}

/// What the script asks `liveCode.status` for, typically once it starts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The TypeScript files at the root, which the editor may open.
    pub files: Vec<String>,
    pub undo_depth: usize,
    /// The last edit, undo or rebuild, which may have replaced the script asking.
    pub last: Option<Outcome>,
    /// From the reload request to this script's first `status` call, when it was started by one.
    pub reload_ms: Option<f64>,
}

/// An applied edit: what the file held before.
struct Edit {
    file: String,
    before: String,
}

struct State {
    undo: Vec<Edit>,
    last: Option<Outcome>,
    reload_at: Option<Instant>,
    reload_ms: Option<f64>,
}

struct Inner {
    root: PathBuf,
    bundle: Vec<String>,
    checker: Box<dyn Checker>,
    reload: Box<dyn Fn() + Send + Sync>,
    /// One edit at a time; holds the stack and the last outcome.
    state: Mutex<State>,
}

/// The edit loop for one app. Cheap to clone.
#[derive(Clone)]
pub struct LiveCode {
    inner: Arc<Inner>,
}

#[derive(Deserialize)]
struct FileArg {
    file: String,
}

#[derive(Deserialize)]
struct ApplyArgs {
    file: String,
    source: String,
}

fn ms(since: Instant) -> f64 {
    (since.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0
}

impl LiveCode {
    /// The loop for `config`, with its command checker. `reload` starts the reload onto the new
    /// bundle (the runner hot swaps, or restarts the script); it may return before that is done.
    pub fn new(config: &LiveCodeConfig, reload: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_checker(config, CommandChecker::new(config.check.clone()), reload)
    }

    pub fn with_checker(
        config: &LiveCodeConfig,
        checker: impl Checker + 'static,
        reload: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        LiveCode {
            inner: Arc::new(Inner {
                root: config.root.clone(),
                bundle: config.bundle.clone(),
                checker: Box::new(checker),
                reload: Box::new(reload),
                state: Mutex::new(State {
                    undo: Vec::new(),
                    last: None,
                    reload_at: None,
                    reload_ms: None,
                }),
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `file` under the root: relative, without `..`, an existing `.ts` or `.tsx` file.
    fn path(&self, file: &str) -> Result<PathBuf, String> {
        let rel = Path::new(file);
        let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
        if !plain || file.is_empty() {
            return Err(format!("{file:?}: not a path inside the app"));
        }
        if !matches!(rel.extension().and_then(|e| e.to_str()), Some("ts" | "tsx")) {
            return Err(format!("{file:?}: only TypeScript files are editable"));
        }
        let path = self.inner.root.join(rel);
        if !path.is_file() {
            return Err(format!("{file:?}: no such file"));
        }
        Ok(path)
    }

    /// The source of `file`.
    pub fn read(&self, file: &str) -> Result<String, String> {
        let path = self.path(file)?;
        std::fs::read_to_string(&path).map_err(|e| format!("{file}: {e}"))
    }

    /// Writes `source` to `file`, checks and rebuilds, then reloads. A check or build failure
    /// puts the file back.
    pub fn apply(&self, file: &str, source: &str) -> Result<Outcome, String> {
        let path = self.path(file)?;
        let mut state = self.state();
        let before = std::fs::read_to_string(&path).map_err(|e| format!("{file}: {e}"))?;
        let mut timings = Timings::default();
        let t = Instant::now();
        std::fs::write(&path, source).map_err(|e| format!("{file}: {e}"))?;
        timings.write_ms = ms(t);
        let restore = |what: &str| {
            std::fs::write(&path, &before).map_err(|e| format!("{what}, and {file}: {e}"))
        };
        let t = Instant::now();
        let report = match self.inner.checker.check(&self.inner.root) {
            Ok(r) => r,
            Err(e) => {
                restore(&e)?;
                return Err(e);
            }
        };
        timings.check_ms = ms(t);
        let outcome = if !report.ok {
            restore("the check failed")?;
            Outcome::Rejected {
                file: file.to_owned(),
                diagnostics: report.diagnostics,
                output: report.output,
                timings,
            }
        } else {
            let t = Instant::now();
            let built = self.build();
            timings.bundle_ms = ms(t);
            match built {
                Ok(()) => {
                    state.undo.push(Edit {
                        file: file.to_owned(),
                        before: before.clone(),
                    });
                    Outcome::Applied {
                        file: file.to_owned(),
                        timings,
                        undo_depth: state.undo.len(),
                    }
                }
                Err(message) => {
                    restore("the build failed")?;
                    // Put the bundle back too, so a later reload runs what is on disk.
                    let _ = self.build();
                    Outcome::BuildFailed {
                        file: file.to_owned(),
                        message,
                        timings,
                    }
                }
            }
        };
        self.finish(state, outcome)
    }

    /// Puts back the file of the last applied edit, rebuilds and reloads. No check: that code
    /// was running before.
    pub fn undo(&self) -> Result<Outcome, String> {
        let mut state = self.state();
        let Some(edit) = state.undo.pop() else {
            return Err("nothing to undo".into());
        };
        let path = self.inner.root.join(&edit.file);
        let mut timings = Timings::default();
        let t = Instant::now();
        let current = std::fs::read_to_string(&path).ok();
        if let Err(e) = std::fs::write(&path, &edit.before) {
            state.undo.push(edit);
            return Err(format!("writing {}: {e}", path.display()));
        }
        timings.write_ms = ms(t);
        let t = Instant::now();
        let built = self.build();
        timings.bundle_ms = ms(t);
        let outcome = match built {
            Ok(()) => Outcome::Applied {
                file: edit.file,
                timings,
                undo_depth: state.undo.len(),
            },
            Err(message) => {
                if let Some(c) = current {
                    let _ = std::fs::write(&path, c);
                }
                let file = edit.file.clone();
                state.undo.push(edit);
                Outcome::BuildFailed {
                    file,
                    message,
                    timings,
                }
            }
        };
        self.finish(state, outcome)
    }

    /// Rebuilds from what is on disk (an edit made outside the app) and reloads.
    pub fn rebuild(&self) -> Result<Outcome, String> {
        let state = self.state();
        let mut timings = Timings::default();
        let t = Instant::now();
        let built = self.build();
        timings.bundle_ms = ms(t);
        let outcome = match built {
            Ok(()) => Outcome::Applied {
                file: String::new(),
                timings,
                undo_depth: state.undo.len(),
            },
            Err(message) => Outcome::BuildFailed {
                file: String::new(),
                message,
                timings,
            },
        };
        self.finish(state, outcome)
    }

    /// Records `outcome` and starts the reload when it applied.
    fn finish(
        &self,
        mut state: MutexGuard<'_, State>,
        outcome: Outcome,
    ) -> Result<Outcome, String> {
        state.last = Some(outcome.clone());
        let reload = matches!(outcome, Outcome::Applied { .. });
        if reload {
            state.reload_at = Some(Instant::now());
            state.reload_ms = None;
        }
        drop(state);
        if reload {
            (self.inner.reload)();
        }
        Ok(outcome)
    }

    /// The editable files, the undo depth and the last outcome. The first call after a reload
    /// also fixes [`Status::reload_ms`].
    pub fn status(&self) -> Status {
        let mut state = self.state();
        if let Some(at) = state.reload_at.take() {
            state.reload_ms = Some(ms(at));
        }
        let mut files: Vec<String> = std::fs::read_dir(&self.inner.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".ts") || n.ends_with(".tsx"))
            .filter(|n| !n.ends_with(".d.ts"))
            .collect();
        files.sort();
        Status {
            files,
            undo_depth: state.undo.len(),
            last: state.last.clone(),
            reload_ms: state.reload_ms,
        }
    }

    fn build(&self) -> Result<(), String> {
        let Some((program, args)) = self.inner.bundle.split_first() else {
            return Err("no bundle command".into());
        };
        let out = Command::new(program)
            .args(args)
            .current_dir(&self.inner.root)
            .output()
            .map_err(|e| format!("running {program}: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let mut text = String::from_utf8_lossy(&out.stderr).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stdout));
            Err(text.trim().to_owned())
        }
    }

    /// The script's side: `effect-rune/liveCode.{read,apply,undo,rebuild,status}` (`LiveCode`
    /// in `@just-be/effect-rune`).
    pub fn install(&self, host: HostFunctions) -> HostFunctions {
        let (a, b, c, d, e) = (
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
        );
        host.add_blocking("effect-rune/liveCode.read", move |f: FileArg| {
            a.read(&f.file)
        })
        .add_blocking("effect-rune/liveCode.apply", move |x: ApplyArgs| {
            b.apply(&x.file, &x.source)
        })
        .add_blocking("effect-rune/liveCode.undo", move |(): ()| c.undo())
        .add_blocking("effect-rune/liveCode.rebuild", move |(): ()| d.rebuild())
        .add_blocking("effect-rune/liveCode.status", move |(): ()| {
            Ok::<_, String>(e.status())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn parses_tsc_diagnostics_with_continuations() {
        let text = "\
app.ts(12,5): error TS2322: Type 'string' is not assignable to type 'number'.
widget.ts(3,1): error TS2345: Argument of type '{ a: number; }' is not assignable to parameter of type 'B'.
  Property 'b' is missing in type '{ a: number; }' but required in type 'B'.

Found 2 errors in 2 files.
";
        let d = parse_diagnostics(text);
        assert_eq!(d.len(), 2);
        assert_eq!(
            d[0],
            Diagnostic {
                file: "app.ts".into(),
                line: 12,
                column: 5,
                code: "TS2322".into(),
                message: "Type 'string' is not assignable to type 'number'.".into(),
            }
        );
        assert_eq!(d[1].file, "widget.ts");
        assert!(
            d[1].message.ends_with("required in type 'B'."),
            "{}",
            d[1].message
        );
    }

    #[test]
    fn ignores_lines_of_other_shapes() {
        assert!(parse_diagnostics("error TS5083: Cannot read file 'tsconfig.json'.").is_empty());
        assert!(parse_diagnostics("a(1,2): warning X: y").is_empty());
    }

    /// A checker that rejects any source containing `BAD`.
    struct Grep;
    impl Checker for Grep {
        fn check(&self, root: &Path) -> Result<CheckReport, String> {
            let text = std::fs::read_to_string(root.join("app.ts")).unwrap();
            Ok(if text.contains("BAD") {
                CheckReport {
                    ok: false,
                    diagnostics: vec![Diagnostic {
                        file: "app.ts".into(),
                        line: 1,
                        column: 1,
                        code: "TS0000".into(),
                        message: "bad".into(),
                    }],
                    output: String::new(),
                }
            } else {
                CheckReport {
                    ok: true,
                    ..CheckReport::default()
                }
            })
        }
    }

    fn fixture(name: &str) -> (PathBuf, LiveCode, Arc<AtomicUsize>) {
        let root = std::env::temp_dir().join(format!(
            "effect-rune-live-code-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("app.ts"), "one").unwrap();
        let reloads = Arc::new(AtomicUsize::new(0));
        let r = reloads.clone();
        let config = LiveCodeConfig {
            root: root.clone(),
            bundle: vec!["true".into()],
            check: Vec::new(),
        };
        let live = LiveCode::with_checker(&config, Grep, move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        (root, live, reloads)
    }

    #[test]
    fn apply_check_reject_and_undo() {
        let (root, live, reloads) = fixture("loop");
        let app = root.join("app.ts");

        let out = live.apply("app.ts", "two").unwrap();
        assert!(
            matches!(out, Outcome::Applied { undo_depth: 1, .. }),
            "{out:?}"
        );
        assert_eq!(std::fs::read_to_string(&app).unwrap(), "two");
        assert_eq!(reloads.load(Ordering::SeqCst), 1);

        // A rejected edit leaves the file and the script alone.
        let out = live.apply("app.ts", "BAD").unwrap();
        assert!(matches!(&out, Outcome::Rejected { diagnostics, .. } if diagnostics.len() == 1));
        assert_eq!(std::fs::read_to_string(&app).unwrap(), "two");
        assert_eq!(reloads.load(Ordering::SeqCst), 1);

        let out = live.undo().unwrap();
        assert!(
            matches!(out, Outcome::Applied { undo_depth: 0, .. }),
            "{out:?}"
        );
        assert_eq!(std::fs::read_to_string(&app).unwrap(), "one");
        assert_eq!(reloads.load(Ordering::SeqCst), 2);
        assert!(live.undo().is_err());

        let status = live.status();
        assert_eq!(status.files, vec!["app.ts".to_owned()]);
        assert!(status.reload_ms.is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn edits_stay_inside_the_root() {
        let (root, live, _) = fixture("paths");
        for bad in ["../app.ts", "/etc/passwd", "", "app.js", "missing.ts"] {
            assert!(live.read(bad).is_err(), "{bad} was readable");
        }
        assert_eq!(live.read("app.ts").unwrap(), "one");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_build_puts_the_file_back() {
        let (root, _, reloads) = fixture("build");
        let config = LiveCodeConfig {
            root: root.clone(),
            bundle: vec!["false".into()],
            check: Vec::new(),
        };
        let r = reloads.clone();
        let live = LiveCode::with_checker(&config, Grep, move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        let out = live.apply("app.ts", "two").unwrap();
        assert!(matches!(out, Outcome::BuildFailed { .. }), "{out:?}");
        assert_eq!(std::fs::read_to_string(root.join("app.ts")).unwrap(), "one");
        assert_eq!(reloads.load(Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(root);
    }
}
