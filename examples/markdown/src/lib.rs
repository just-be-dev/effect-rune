//! The rich-text demo: `app.ts` (`kit.markdown`, `kit.mermaid`, `kit.image`, links routed by the
//! model) rendered by Rune. The script gets the runner's standard services, so a confirmed web
//! link opens with `RuneShell.openUrl`.

use effect_rune::{EffectView, Registry};
use effect_rune_js::{EffectRuntime, HostFunctions, Options, Script};
use effect_rune_runner::services::{self, ServiceConfig};
use rune::{App, AppSpec, Cx, El};

/// The bundled `main.ts`.
pub const BUNDLE: &[u8] = include_bytes!(env!("MARKDOWN_BUNDLE"));

pub fn script() -> Script {
    Script::bytes("markdown.js", BUNDLE)
}

pub struct State {
    pub fx: EffectView<State>,
    /// The script's thread; taken and shut down when the app quits.
    pub js: Option<EffectRuntime>,
}

impl State {
    /// The Kit registry (with `kit.markdown`, `kit.mermaid`, `kit.image`), building only the
    /// thread's visible rows.
    pub fn new() -> Self {
        State {
            fx: EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx).with_reader(|s| &s.fx),
            js: None,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

/// The standard services (HTTP, prefs, files, shell): `RuneShell.openUrl` for web links.
pub fn options() -> Options {
    let config = ServiceConfig {
        app_id: "dev.effect-rune.markdown".into(),
        name: "Effect Rune rich text".into(),
        icon: None,
        root: None,
    };
    Options {
        host: services::install(HostFunctions::new(), &config),
        ..Options::default()
    }
}

/// The window, with the script started and torn down with the app.
pub fn app() -> App<State> {
    let mut spec = AppSpec::new("Effect Rune rich text", (960.0, 720.0), State::new, view);
    // Window shortcuts (⌘F opens the notes page's find bar).
    spec.on_key = Some(|s, ev, tx| s.fx.on_key(ev, tx));
    let app = App::new(spec);
    let handle = app.handle();
    app.init(move || {
        let mut s = State::new();
        s.js = Some(EffectRuntime::spawn_with_options(
            script(),
            options(),
            handle,
            |s| &mut s.fx,
        ));
        s
    })
    // Runs the app's finalizers (its `effect/ui` scope) before the process ends.
    .on_quit(|s, _| {
        if let Some(js) = s.js.take() {
            js.shutdown();
        }
    })
}
