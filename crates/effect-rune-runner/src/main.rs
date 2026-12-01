//! `effect-rune-runner`: the prebuilt runner `effect-rune run` starts. See the crate docs.

fn main() {
    effect_rune_runner::Runner::from_args().run();
}
