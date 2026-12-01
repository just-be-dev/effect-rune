//! The runner binary's command line: the contract between the `effect-rune` npm bin, which
//! bundles the app and reads its `package.json`, and any runner (the prebuilt one or a custom
//! one built with [`Runner`](crate::Runner)). docs/DESIGN.md section 6.2.
//!
//! ```text
//! effect-rune-runner [options] <part>... [-- <rune flags>]
//! effect-rune-runner --version
//! ```

use std::path::PathBuf;

/// The usage text `--help` and argument errors print.
pub const USAGE: &str = "\
usage: effect-rune-runner [options] <bundle.js>... [-- <rune flags>]
       effect-rune-runner --version

Runs an @effect/ui bundle (as `effect-rune bundle` writes it) in a Rune window. Several bundle
parts evaluate in order in one global scope (a dev build's vendor.js, then app.js).

options:
  --title <text>          window title (default: Effect Rune)
  --size <w>x<h>          window size in points (default: 800x600)
  --min-size <w>x<h>      smallest window size
  --resizable <bool>      whether the window resizes (default: true)
  --theme <name>          system | light | dark (default: system)
  --app-id <id>           names the app's config and data folders (default: dev.effect-rune.app)
  --watch                 take `reload` / `restart` lines on stdin (`effect-rune run --watch`)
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
    /// Read `reload`/`restart` commands from stdin and mount with `@effect/ui`'s hot hook.
    pub watch: bool,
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
            watch: false,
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
            "--watch" => c.watch = true,
            f if f.starts_with('-') => return Err(format!("unknown option {f}")),
            _ => c.parts.push(PathBuf::from(a)),
        }
    }
    if c.parts.is_empty() {
        return Err("no bundle to run".into());
    }
    Ok(Command::Run(c))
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
}
