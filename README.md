# effect-rune

Render Effect UI components in native Rust apps with [Rune](https://github.com/anomalyco/rune). The Rune counterpart of [effect-swiftui](https://github.com/tanvesh01/effect-swiftui).

Status: M3 (the macOS library is complete): host functions, virtual lists, Kit list, motion and
`Live` bindings, on top of M2's text fields, app registrations, focus and scroll. See [docs/DESIGN.md](docs/DESIGN.md) for the design and
plan, and [CONTRIBUTING.md](CONTRIBUTING.md) for setup and checks.

![The feed example](docs/screenshots/m3-feed.png)

```sh
mise install && bun install
cargo run -p feed --release      # or: counter, form, presets
```

The TS app (`examples/counter/app.ts`) is plain `@effect/ui`, written with the
`@just-be/effect-rune` vocabulary (`h.col`, `h.text`, `h.kit.button`, ...). It runs in QuickJS on
its own thread; Rune draws it natively.

| Path | What |
| --- | --- |
| `crates/effect-rune` | Protocol types, `EffectView` (apply commits, memoized view), registrations, Kit controls |
| `crates/effect-rune-js` | `EffectRuntime`: the `effect-js` thread (rquickjs), prelude, timers, teardown; `testing::Harness` |
| `crates/effect-rune-build` | `build.rs` helper that bundles an app's TS |
| `packages/effect-rune` | npm `@just-be/effect-rune`: adapter (`Host` → `Commit`), vocabulary, `RuneApp.run` |
| `examples/counter` | The M1 demo and its headless tests |
| `examples/presets` | App registrations (leaf + container), Kit token styles; lifetime and failure fixtures |
| `examples/form` | Controlled text fields, validation, focus and scroll requests |
| `examples/feed` | Host functions (fetch, poll), `virtualList`, Kit list, enter/exit motion, `Live` values |
