//! The runner binary's command line: the contract between the `effect-rune` npm bin, which
//! bundles the app and reads its `package.json`, and any runner (the prebuilt one or a custom
//! one built with [`Runner`](crate::Runner)). docs/DESIGN.md section 6.2.
//!
//! ```text
//! effect-rune-runner [options] <part>... [-- <rune flags>]
//! effect-rune-runner --version
//! ```
//!
//! A **packaged app** (`effect-rune package`, docs/DESIGN.md section 6.3) carries the same
//! arguments in an `app.json` next to its bundle, in an `app` folder the runner finds from its
//! own path ([`packaged_dir`]); [`packaged`] reads it and appends the process's own arguments.

use std::path::{Path, PathBuf};

/// The usage text `--help` and argument errors print.
pub const USAGE: &str = "\
usage: effect-rune-runner [options] <bundle.js>... [-- <rune flags>]
       effect-rune-runner --version

Runs an effect/ui bundle (as `effect-rune bundle` writes it) in a Rune window. Several bundle
parts evaluate in order in one global scope (a dev build's vendor.js, then app.js).

options:
  --title <text>          window title (default: Effect Rune)
  --size <w>x<h>          window size in points (default: 800x600)
  --min-size <w>x<h>      smallest window size
  --resizable <bool>      whether the window resizes (default: true)
  --theme <name>          system | light | dark (default: system)
  --app-id <id>           names the app's config and data folders (default: dev.effect-rune.app)
  --icon <png>            the window, taskbar and Dock icon while the app runs
  --watch                 take `reload` / `restart` lines on stdin (`effect-rune run --watch`)
  --live-code <json>      experimental: let the app edit, check and reload its own source
                          (JSON {root, bundle, check}; `effect-rune run --live`)
  --version               print the runner and protocol versions

Arguments after `--` go to Rune (`--snap shot.png --at 2`, `--tree`, ...).";

/// Light or dark Kit tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// Follow the system appearance.
    #[default]
    System,
    Light,
    Dark,
}

/// What to run and how the window looks.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Bundle parts, evaluated in order.
    pub parts: Vec<PathBuf>,
    pub title: String,
    pub size: (f32, f32),
    pub min_size: Option<(f32, f32)>,
    pub resizable: bool,
    pub theme: Theme,
    pub app_id: String,
    /// A PNG shown as the app's icon while it runs (`rune::set_app_icon`).
    pub icon: Option<PathBuf>,
    /// Read `reload`/`restart` commands from stdin and mount with `effect/ui`'s hot hook.
    pub watch: bool,
    /// Experimental: the app's edit loop (`LiveCode`); also mounts with the hot hook.
    pub live_code: Option<Box<crate::live_code::LiveCodeConfig>>,
    /// Passed to Rune (`App::args`).
    pub rune_args: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            parts: Vec::new(),
            title: "Effect Rune".into(),
            size: (800.0, 600.0),
            min_size: None,
            resizable: true,
            theme: Theme::System,
            app_id: "dev.effect-rune.app".into(),
            icon: None,
            watch: false,
            live_code: None,
            rune_args: Vec::new(),
        }
    }
}

/// A parsed command line.
#[derive(Debug, PartialEq)]
pub enum Command {
    Run(Config),
    Version,
    Help,
}

/// The `--version` line. The npm bin compares the version with its own and refuses a mismatch.
pub fn version_line() -> String {
    format!(
        "effect-rune-runner {} protocol {}",
        env!("CARGO_PKG_VERSION"),
        effect_rune::PROTOCOL_VERSION
    )
}

/// Parses `args` (without the program name).
pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut c = Config::default();
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
            _ => (a.clone(), None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match flag.as_str() {
            "--" => {
                c.rune_args = args.by_ref().collect();
                break;
            }
            "--version" | "-V" => return Ok(Command::Version),
            "--help" | "-h" => return Ok(Command::Help),
            "--title" => c.title = value("--title")?,
            "--size" => c.size = size(&value("--size")?)?,
            "--min-size" => c.min_size = Some(size(&value("--min-size")?)?),
            "--resizable" => c.resizable = boolean(&value("--resizable")?)?,
            "--theme" => {
                c.theme = match value("--theme")?.as_str() {
                    "system" | "neutral" => Theme::System,
                    "light" => Theme::Light,
                    "dark" => Theme::Dark,
                    t => return Err(format!("unknown theme {t:?} (system, light or dark)")),
                }
            }
            "--app-id" => c.app_id = value("--app-id")?,
            "--icon" => c.icon = Some(PathBuf::from(value("--icon")?)),
            "--watch" => c.watch = true,
            "--live-code" => {
                let json = value("--live-code")?;
                c.live_code = Some(Box::new(
                    serde_json::from_str(&json).map_err(|e| format!("bad --live-code: {e}"))?,
                ));
            }
            f if f.starts_with('-') => return Err(format!("unknown option {f}")),
            _ => c.parts.push(PathBuf::from(a)),
        }
    }
    if c.parts.is_empty() {
        return Err("no bundle to run".into());
    }
    Ok(Command::Run(c))
}

/// The file in a packaged app's `app` folder that holds its runner arguments.
pub const APP_FILE: &str = "app.json";

/// A packaged app's `app` folder, found from the runner's own path `exe`: `<exe dir>/app`
/// (Windows), `<exe dir>/../Resources/app` (a macOS `.app`), or `<exe dir>/../share/<exe
/// name>/app` (a Linux AppImage's `usr/bin`). None when there is no `app.json` in any: the runner
/// was started by `effect-rune run`.
pub fn packaged_dir(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let stem = exe.file_stem()?;
    [
        dir.join("app"),
        dir.join("..").join("Resources").join("app"),
        dir.join("..").join("share").join(stem).join("app"),
    ]
    .into_iter()
    .find(|d| d.join(APP_FILE).is_file())
}

/// What `effect-rune package` writes to `app.json`.
#[derive(serde::Deserialize)]
struct Packaged {
    /// Runner arguments, as `effect-rune run` would pass them; paths are relative to the folder.
    args: Vec<String>,
}

/// The command line of a packaged app in `dir`: the arguments in its `app.json`, then `args`
/// (the process's own, so `-- --tree out.json` still reaches Rune), with the bundle parts and
/// the icon resolved against `dir`.
pub fn packaged(dir: &Path, args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let file = dir.join(APP_FILE);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let app: Packaged =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut command = parse(app.args.into_iter().chain(args))?;
    if let Command::Run(c) = &mut command {
        for p in &mut c.parts {
            *p = dir.join(&*p);
        }
        if let Some(icon) = &mut c.icon {
            *icon = dir.join(&*icon);
        }
    }
    Ok(command)
}

fn size(s: &str) -> Result<(f32, f32), String> {
    let bad = || format!("bad size {s:?}: want <width>x<height>, as 800x600");
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(bad)?;
    let w: f32 = w.trim().parse().map_err(|_| bad())?;
    let h: f32 = h.trim().parse().map_err(|_| bad())?;
    if w > 0.0 && h > 0.0 {
        Ok((w, h))
    } else {
        Err(bad())
    }
}

fn boolean(s: &str) -> Result<bool, String> {
    match s {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(format!("bad boolean {s:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Config, String> {
        match parse(args.iter().map(|s| s.to_string()))? {
            Command::Run(c) => Ok(c),
            other => panic!("not a run: {other:?}"),
        }
    }

    #[test]
    fn parses_window_options_and_parts() {
        let c = run(&[
            "--title",
            "Todos",
            "--size=640x480",
            "--min-size",
            "320x240",
            "--resizable",
            "false",
            "--theme",
            "dark",
            "--app-id",
            "dev.example.todos",
            "--watch",
            "vendor.js",
            "app.js",
            "--",
            "--snap",
            "shot.png",
        ])
        .unwrap();
        assert_eq!(c.title, "Todos");
        assert_eq!(c.size, (640.0, 480.0));
        assert_eq!(c.min_size, Some((320.0, 240.0)));
        assert!(!c.resizable);
        assert_eq!(c.theme, Theme::Dark);
        assert_eq!(c.app_id, "dev.example.todos");
        assert!(c.watch);
        assert_eq!(c.parts, [PathBuf::from("vendor.js"), "app.js".into()]);
        assert_eq!(c.rune_args, ["--snap", "shot.png"]);
        assert_eq!(c.live_code, None);
    }

    #[test]
    fn parses_live_code() {
        let c = run(&[
            "--live-code",
            r#"{"root":"/src/app","bundle":["bun","x=1"],"check":["tsc","--noEmit"]}"#,
            "app.js",
        ])
        .unwrap();
        let live = c.live_code.unwrap();
        assert_eq!(live.root, PathBuf::from("/src/app"));
        assert_eq!(live.bundle, ["bun", "x=1"]);
        assert_eq!(live.check, ["tsc", "--noEmit"]);
        assert!(run(&["--live-code", "{", "app.js"]).is_err());
    }

    #[test]
    fn defaults_and_errors() {
        let c = run(&["app.js"]).unwrap();
        assert_eq!(c.size, (800.0, 600.0));
        assert!(c.resizable && !c.watch);
        assert!(run(&[]).unwrap_err().contains("no bundle"));
        assert!(
            run(&["--size", "big", "a.js"])
                .unwrap_err()
                .contains("bad size")
        );
        assert!(
            run(&["--nope", "a.js"])
                .unwrap_err()
                .contains("unknown option")
        );
        assert!(run(&["--title"]).unwrap_err().contains("needs a value"));
        assert_eq!(parse(["--version".to_string()]).unwrap(), Command::Version);
    }

    #[test]
    fn packaged_app_folder_and_arguments() {
        let root =
            std::env::temp_dir().join(format!("effect-rune-packaged-{}", std::process::id()));
        let mac = root.join("Todos.app").join("Contents");
        let app = mac.join("Resources").join("app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(mac.join("MacOS")).unwrap();
        let exe = mac.join("MacOS").join("Todos");
        assert_eq!(packaged_dir(&exe), None);
        std::fs::write(
            app.join(APP_FILE),
            r#"{ "args": ["--title=Todos", "--icon=icon.png", "app.js"] }"#,
        )
        .unwrap();
        let dir = packaged_dir(&exe).unwrap();
        assert_eq!(
            dir,
            mac.join("MacOS").join("..").join("Resources").join("app")
        );
        let extra = ["--", "--tree", "out.json"].map(String::from);
        let Command::Run(c) = packaged(&dir, extra).unwrap() else {
            panic!("not a run")
        };
        assert_eq!(c.title, "Todos");
        assert_eq!(c.parts, [dir.join("app.js")]);
        assert_eq!(c.icon, Some(dir.join("icon.png")));
        assert_eq!(c.rune_args, ["--tree", "out.json"]);
        // An AppImage's usr/bin/<exe> with usr/share/<exe>/app.
        let linux = root.join("usr");
        let share = linux.join("share").join("todos").join("app");
        std::fs::create_dir_all(&share).unwrap();
        std::fs::create_dir_all(linux.join("bin")).unwrap();
        std::fs::write(share.join(APP_FILE), r#"{ "args": ["app.js"] }"#).unwrap();
        assert!(packaged_dir(&linux.join("bin").join("todos")).is_some());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
