//! The composer demo: `app.ts` (an `effect/ui` chat composer) rendered by Rune. The TS is bundled
//! by `build.rs` and compiled into the binary; it runs on the `effect-js` thread.

use effect_rune::{EffectView, Registry};
use effect_rune_js::{EffectRuntime, Script};
use rune::{App, AppSpec, Cx, El};

/// The bundled `main.ts`.
pub const BUNDLE: &[u8] = include_bytes!(env!("COMPOSER_BUNDLE"));

pub fn script() -> Script {
    Script::bytes("composer.js", BUNDLE)
}

pub struct State {
    pub fx: EffectView<State>,
    /// The script's thread; taken and shut down when the app quits.
    pub js: Option<EffectRuntime>,
}

impl State {
    pub fn new() -> Self {
        State {
            fx: EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx),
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

/// The window, with the script started and torn down with the app.
pub fn app() -> App<State> {
    let spec = AppSpec::new("Effect Rune composer", (520.0, 560.0), State::new, view);
    let app = App::new(spec);
    let handle = app.handle();
    app.init(move || {
        let mut s = State::new();
        s.js = Some(EffectRuntime::spawn(script(), handle, |s| &mut s.fx));
        s
    })
    // Runs the app's finalizers (its `effect/ui` scope) before the process ends.
    .on_quit(|s, _| {
        if let Some(js) = s.js.take() {
            js.shutdown();
        }
    })
}
