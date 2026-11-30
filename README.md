# effect-rune

Render Effect UI components in native Rust apps with [Rune](https://github.com/anomalyco/rune). The Rune counterpart of [effect-swiftui](https://github.com/tanvesh01/effect-swiftui).

Status: M1 (counter, library, macOS). See [docs/DESIGN.md](docs/DESIGN.md) for the design and
plan, and [CONTRIBUTING.md](CONTRIBUTING.md) for setup and checks.

![The counter example](docs/screenshots/m1-counter.png)

```sh
mise install && bun install
cargo run -p counter --release
```

The TS app (`examples/counter/app.ts`) is plain `@effect/ui`, written with the
`@just-be/effect-rune` vocabulary (`h.col`, `h.text`, `h.kit.button`, ...). It runs in QuickJS on
its own thread; Rune draws it natively.

| Path | What |
| --- | --- |
| `crates/effect-rune` | Protocol types, `EffectView` (apply commits, memoized view), registrations, Kit controls |
| `crates/effect-rune-js` | `EffectRuntime`: the `effect-js` thread (rquickjs), prelude, timers, teardown |
| `crates/effect-rune-build` | `build.rs` helper that bundles an app's TS |
| `packages/effect-rune` | npm `@just-be/effect-rune`: adapter (`Host` → `Commit`), vocabulary, `RuneApp.run` |
| `examples/counter` | The M1 demo and its headless tests |
