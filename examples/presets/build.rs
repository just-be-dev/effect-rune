fn main() {
    effect_rune_build::bundle("main.ts", "PRESETS_BUNDLE");
    // Fixtures for the headless tests (tests/lifetimes.rs, failures.rs, streams.rs).
    effect_rune_build::bundle("fixtures/lifetime.ts", "LIFETIME_BUNDLE");
    effect_rune_build::bundle("fixtures/failures.ts", "FAILURES_BUNDLE");
    // Host streams through RuneHostFn.stream and RuneSocket (tests/streams.rs).
    effect_rune_build::bundle("fixtures/streams.ts", "STREAMS_BUNDLE");
}
