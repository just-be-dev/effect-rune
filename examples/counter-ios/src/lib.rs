//! The counter (`examples/counter`: `app.ts` and its Rust state) as an iOS app. This crate is the
//! static library the Xcode project in `ios/` links: it exports `effect_rune_app_new` for the
//! Swift `EffectRuneView`. The bundle is compiled in by `counter`'s `build.rs`, so the Xcode
//! project ships no JS file.
#![cfg(target_vendor = "apple")]

use counter::State;
use effect_rune_ios::IosApp;
use effect_rune_js::Options;
use rune::AppSpec;

pub fn app() -> IosApp<State> {
    IosApp {
        spec: AppSpec::new("Counter", (390.0, 844.0), State::new, counter::view),
        state: State::new(),
        script: counter::script(),
        options: Options::default(),
        lens: |s| &mut s.fx,
    }
}

effect_rune_ios::export!(app);
