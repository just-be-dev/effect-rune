# Contributing

## Setup (a fresh clone or worktree)

Toolchains are pinned in `mise.toml` (Rust 1.99.1, Rune's pin, also in `rust-toolchain.toml`;
Bun 1.3.14).

```sh
mise install          # or: rustup + bun at those versions
bun install           # JS deps for packages/* and examples/* (needed by cargo builds too)
```

`bun install` must run before any `cargo build`: each example's `build.rs` bundles its TS with
`bun build` through `effect-rune-build` and fails with a hint when `node_modules` is missing.
Set `BUN=/path/to/bun` if `bun` is not on `PATH`.

The first `cargo build` compiles Rune from git (rev pinned in `Cargo.toml`, with the crates-io
patches Rune itself uses); expect about 5 minutes. Nothing else is needed: no `.env`, no services.

## Checks

```sh
cargo fmt --all --check
cargo clippy --all-targets
cargo test                 # Rust unit tests, EffectView apply/view, headless counter tests
bun run test               # TS adapter tests (packages/effect-rune) + `cargo test -p counter`
bun run check              # tsc --noEmit for every TS workspace
```

Prefix with `mise exec --` if the pinned tools are not on your `PATH`.

## Protocol types

The wire types are defined once in `crates/effect-rune/src/protocol.rs` (serde + ts-rs). The TS
files in `packages/effect-rune/src/protocol/` are generated; after changing the Rust types run
`cargo test -p effect-rune` (ts-rs exports on test) and commit the regenerated files.

## The counter demo

```sh
cargo run -p counter --release      # opens the window
```

`examples/counter/app.ts` is the `@effect/ui` app, `main.ts` calls `RuneApp.run`, and
`src/lib.rs` is the Rust host (`EffectView` + `EffectRuntime`). Rune's headless tooling works on
debug builds:

```sh
cargo run -p counter -- --script examples/counter/snap.json --snap counter.png --at 2 --scale 2
cargo run -p counter -- --tree tree.json
```
