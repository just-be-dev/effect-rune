//! The runner (docs/DESIGN.md section 6.2): a prebuilt Rune host that runs a TS-only
//! `effect/ui` app. `effect-rune run app.ts` bundles the app and starts the
//! `effect-rune-runner` binary on it; the binary is [`Runner::from_args`] then
//! [`Runner::run`].
//!
//! A **custom runner** is the same thing with more in it: an app that needs a native view or a
//! host function the standard runner lacks builds its own binary from this crate, and points
//! `effect-rune run` at it (`EFFECT_RUNE_RUNNER=path` or `"runner"` in `package.json`):
//!
//! ```no_run
//! use effect_rune::Registry;
//! use effect_rune_runner::{Runner, RunnerState};
//!
//! fn registry() -> Registry<RunnerState> {
//!     Registry::kit() // .with(my_native_view())
//! }
//!
//! Runner::from_args()
//!     .registry(registry)
//!     .host_functions(|h| h.add_blocking("hostname", |(): ()| {
//!         std::fs::read_to_string("/etc/hostname").map_err(|e| e.to_string())
//!     }))
//!     .run();
//! ```

pub mod config;
pub mod live_code;
pub mod notify;
pub mod services;
pub mod socket;

use std::io::BufRead;
use std::sync::{Arc, Mutex};

use effect_rune::{EffectView, Registry};
use effect_rune_js::{EffectRuntime, HostFunctions, LiveStore, Options, Reloader, Script};
use rune::{App, AppHandle, AppSpec, Cx, El, KeyEvent, Tx, WindowOptions};
use rune_kit::Kit;

pub use config::{Command, Config, Theme};
pub use live_code::{LiveCode, LiveCodeConfig};
pub use services::ServiceConfig;

/// The error card's note under a view the runner has no registration for.
const UNKNOWN_HINT: &str = "the standard runner has no native view by this name; build a custom \
     runner with effect_rune_runner::Runner::registry (docs/DESIGN.md section 6.2)";

/// The runner's app state: one Effect UI surface and its script.
pub struct RunnerState {
    pub fx: EffectView<RunnerState>,
    js: Option<EffectRuntime>,
    /// How to start the script again (`--watch` restarts).
    launch: Option<Launch>,
}

#[derive(Clone)]
struct Launch {
    script: Script,
    options: Options,
    handle: AppHandle<RunnerState>,
    /// The running script's reloader, for the stdin thread.
    reloader: Arc<Mutex<Option<Reloader>>>,
}

impl RunnerState {
    /// An empty surface building `registry`'s views, themed by `theme`, with `virtualList`
    /// building only its visible rows.
    pub fn new(registry: Registry<RunnerState>, theme: Theme) -> Self {
        let fx = EffectView::new(registry, |s: &mut RunnerState| &mut s.fx)
            .with_reader(|s: &RunnerState| &s.fx)
            .with_unknown_hint(UNKNOWN_HINT)
            .with_theme(match theme {
                Theme::System => Kit::neutral,
                Theme::Light => |_| Kit::neutral(false),
                Theme::Dark => |_| Kit::neutral(true),
            });
        RunnerState {
            fx,
            js: None,
            launch: None,
        }
    }

    fn start(&mut self) {
        let Some(l) = &self.launch else { return };
        let js = EffectRuntime::spawn_with_options(
            l.script.clone(),
            l.options.clone(),
            l.handle.clone(),
            |s| &mut s.fx,
        );
        *l.reloader.lock().unwrap_or_else(|e| e.into_inner()) = Some(js.reloader());
        self.js = Some(js);
    }

    fn stop(&mut self) {
        if let Some(l) = &self.launch {
            *l.reloader.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        if let Some(js) = self.js.take() {
            js.shutdown();
        }
    }

    /// Stops the script, forgets its tree, and starts it again from the bundle on disk. The new
    /// start is a later update, so the commits the old script queued before it stopped apply
    /// (and are forgotten) first.
    fn restart(&mut self) {
        self.stop();
        if let Some(l) = &self.launch {
            l.handle.update(|s, _| {
                s.fx.reset();
                s.start();
            });
        }
    }
}

/// The runner's view: the surface, filling the window.
pub fn view(s: &RunnerState, cx: &mut Cx<RunnerState>) -> El {
    s.fx.view(cx)
}

/// The runner's window key handler: the script's shortcuts and menu items' keys, after the
/// focused field had its turn (docs/DESIGN.md section 4.8).
pub fn on_key(s: &mut RunnerState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.fx.on_key(ev, tx)
}

/// A runner: what to run, the window, and the host functions and native views it offers.
pub struct Runner {
    config: Config,
    host: HostFunctions,
    registry: fn() -> Registry<RunnerState>,
    services: bool,
    dirs_root: Option<std::path::PathBuf>,
    store: LiveStore,
}

impl Runner {
    pub fn new(config: Config) -> Self {
        Runner {
            config,
            host: HostFunctions::new(),
            registry: Registry::kit,
            services: true,
            dirs_root: None,
            store: LiveStore::new(),
        }
    }

    /// The runner the process's arguments describe ([`config`] has the format), after the
    /// `app.json` of a packaged app when the binary sits in one ([`config::packaged_dir`]). Prints the
    /// version or usage and exits for `--version` and `--help`, and exits 2 on bad arguments.
    pub fn from_args() -> Self {
        // macOS before 10.9 passed a `-psn_…` process serial number to an app Finder opened.
        let args = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_"));
        let packaged = std::env::current_exe()
            .ok()
            .and_then(|exe| config::packaged_dir(&exe));
        let parsed = match packaged {
            Some(dir) => config::packaged(&dir, args),
            None => config::parse(args),
        };
        match parsed {
            Ok(Command::Run(c)) => Runner::new(c),
            Ok(Command::Version) => {
                println!("{}", config::version_line());
                std::process::exit(0)
            }
            Ok(Command::Help) => {
                println!("{}", config::USAGE);
                std::process::exit(0)
            }
            Err(e) => {
                eprintln!("effect-rune-runner: {e}\n\n{}", config::USAGE);
                std::process::exit(2)
            }
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Adds host functions besides the standard services.
    pub fn host_functions(mut self, f: impl FnOnce(HostFunctions) -> HostFunctions) -> Self {
        self.host = f(self.host);
        self
    }

    /// The native views scripts may use; `Registry::kit` by default.
    pub fn registry(mut self, registry: fn() -> Registry<RunnerState>) -> Self {
        self.registry = registry;
        self
    }

    /// Leaves out the standard services (HTTP, preferences, files, shell).
    pub fn without_services(mut self) -> Self {
        self.services = false;
        self
    }

    /// Keeps the app's folders and preferences under `root` instead of the platform's (tests);
    /// see [`ServiceConfig::root`].
    pub fn dirs_root(mut self, root: impl Into<std::path::PathBuf>) -> Self {
        self.dirs_root = Some(root.into());
        self
    }

    /// The bundle: every part, in order.
    pub fn script(&self) -> Script {
        let mut parts = self.config.parts.iter().map(Script::file);
        let first = parts
            .next()
            .unwrap_or_else(|| Script::bytes("empty.js", &b""[..]));
        parts.fold(first, Script::then)
    }

    /// The app part alone (the last one), which a hot reload evaluates again.
    pub fn app_part(&self) -> Option<Script> {
        (self.config.parts.len() > 1)
            .then(|| self.config.parts.last().map(Script::file))
            .flatten()
    }

    /// Experimental: the snapshots every script this runner starts shares (`LiveStore` in TS).
    /// They live as long as the runner, so a restarted script starts from them.
    pub fn store(&self) -> LiveStore {
        self.store.clone()
    }

    /// The script's options: the host functions, the store, and `hot` under `--watch` and
    /// `--live-code`.
    pub fn options(&self) -> Options {
        let host = if self.services {
            services::install(
                self.host.clone(),
                &ServiceConfig {
                    app_id: self.config.app_id.clone(),
                    name: self.config.title.clone(),
                    icon: self.config.icon.clone(),
                    root: self.dirs_root.clone(),
                },
            )
        } else {
            self.host.clone()
        };
        Options {
            host,
            hot: self.config.watch || self.config.live_code.is_some(),
            store: self.store.clone(),
            ..Options::default()
        }
    }

    /// A fresh state, for a headless test (`Harness::start_with(runner.script(), ..)`).
    pub fn state(&self) -> RunnerState {
        RunnerState::new((self.registry)(), self.config.theme)
    }

    /// The Rune app: the window, the script started at init and shut down on quit, and under
    /// `--watch` a thread taking `reload`/`restart` lines from stdin, and under `--live-code` the
    /// `LiveCode` host functions.
    pub fn app(self) -> App<RunnerState> {
        if let Some(icon) = &self.config.icon {
            match std::fs::read(icon) {
                Ok(bytes) => {
                    if let Err(e) = rune::set_app_icon(bytes) {
                        eprintln!("effect-rune-runner: icon {}: {e}", icon.display());
                    }
                }
                Err(e) => eprintln!("effect-rune-runner: icon {}: {e}", icon.display()),
            }
        }
        let title: &'static str = Box::leak(self.config.title.clone().into_boxed_str());
        let mut spec = AppSpec::new(title, self.config.size, placeholder, view);
        spec.on_key = Some(on_key);
        let mut window = WindowOptions {
            resizable: self.config.resizable,
            ..WindowOptions::default()
        };
        window.min_size = self.config.min_size;
        let app = App::new(spec)
            .app_id(self.config.app_id.clone())
            .window_options(window)
            .args(self.config.rune_args.clone())
            // macOS: Edit (undo, clipboard, select all) and Window (minimize, close) menus that
            // keep text editing working beside the script's own menus.
            .standard_menus();
        let handle = app.handle();
        let mut options = self.options();
        if self.services {
            options.host = services::install_ui(options.host, handle.clone(), |s| &mut s.fx);
        }
        let reloader: Arc<Mutex<Option<Reloader>>> = Arc::default();
        if let Some(live) = &self.config.live_code {
            let (handle, reloader, app) = (handle.clone(), reloader.clone(), self.app_part());
            let code = LiveCode::new(live, move || reload(&handle, &reloader, app.as_ref()));
            options.host = code.install(options.host);
        }
        let launch = Launch {
            script: self.script(),
            options,
            handle,
            reloader,
        };
        if self.config.watch {
            watch(launch.clone(), self.app_part());
        }
        let state = self.state();
        app.init(move || {
            let mut s = state;
            // The script's menus go to the native menu bar (macOS); elsewhere their keys still
            // work through `on_key`.
            if cfg!(target_os = "macos") {
                let handle = launch.handle.clone();
                s.fx.set_menu_bar(move |items| {
                    if let Err(e) = handle.set_menu(items) {
                        eprintln!("effect-rune-runner: menu: {e}");
                    }
                });
            }
            s.launch = Some(launch);
            s.start();
            s
        })
        // Runs the app's finalizers (its `effect/ui` scope) before the process ends.
        .on_quit(|s, _| s.stop())
    }

    /// Opens the window and runs until it closes.
    pub fn run(self) {
        self.app().run();
    }
}

/// `AppSpec` wants an init function; `App::init` replaces it.
fn placeholder() -> RunnerState {
    RunnerState::new(Registry::kit(), Theme::System)
}

/// Stops the script and starts it again from the bundle on disk, on the UI thread.
fn restart(handle: &AppHandle<RunnerState>, why: &str) {
    eprintln!("effect-rune: restarting ({why})");
    handle.update(|s, _| s.restart());
}

/// Swaps the app part in (keeping the Models), or restarts the script when it cannot. Blocks
/// until the script answered the swap: call it off the UI thread.
fn reload(
    handle: &AppHandle<RunnerState>,
    reloader: &Mutex<Option<Reloader>>,
    app_part: Option<&Script>,
) {
    let running = reloader.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match (running, app_part) {
        (Some(r), Some(app)) => match r.hot(app.clone()) {
            Ok(true) => eprintln!("effect-rune: hot swapped, Models kept"),
            Ok(false) => restart(handle, "the change cannot hot swap"),
            Err(e) => restart(handle, &format!("the reload failed: {e}")),
        },
        (None, _) => restart(handle, "the script is not running"),
        (_, None) => restart(handle, "the bundle has no separate app part"),
    }
}

/// Takes `effect-rune run --watch`'s commands from stdin: `reload` swaps the app part in
/// (restarting when it cannot), `restart` starts the script again. Each prints its outcome on
/// stderr for the CLI to show.
fn watch(launch: Launch, app_part: Option<Script>) {
    let spawn = std::thread::Builder::new()
        .name("effect-rune-watch".into())
        .spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { return };
                match line.trim() {
                    "reload" => reload(&launch.handle, &launch.reloader, app_part.as_ref()),
                    "restart" => restart(&launch.handle, "asked"),
                    "" => {}
                    other => eprintln!("effect-rune-runner: unknown command {other:?}"),
                }
            }
        });
    if let Err(e) = spawn {
        eprintln!("effect-rune-runner: no watch thread: {e}");
    }
}
