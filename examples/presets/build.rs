fn main() {
    effect_rune_build::bundle("main.ts", "PRESETS_BUNDLE");
    // Fixtures for the headless lifetime and failure tests (tests/lifetimes.rs).
    effect_rune_build::bundle("fixtures/lifetime.ts", "LIFETIME_BUNDLE");
    effect_rune_build::bundle("fixtures/failures.ts", "FAILURES_BUNDLE");
}
