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
cargo clippy --all-targets -- -D warnings
cargo test                 # Rust unit tests, EffectView apply/view, examples' and the runner's headless tests
bun run test               # TS adapter tests (packages/effect-rune), then `cargo test --workspace`
bun run check              # tsc --noEmit for every TS workspace
```

CI (`.github/workflows/ci.yml`, macOS) runs the same, with `cargo clippy -- -D warnings` and a
check that the generated protocol TS is committed.

Headless tests drive a real bundle on the `effect-js` thread against a headless Rune runtime
through `effect_rune_js::testing::Harness` (dev-dependency with `features = ["testing"]`). The
lifetime and failure-isolation fixtures are `examples/presets/fixtures/*.ts`, bundled by that
example's `build.rs`.

Prefix with `mise exec --` if the pinned tools are not on your `PATH`.

## Protocol types

The wire types are defined once in `crates/effect-rune/src/protocol.rs` (serde + ts-rs). The TS
files in `packages/effect-rune/src/protocol/` are generated; after changing the Rust types run
`cargo test -p effect-rune` (ts-rs exports on test) and commit the regenerated files.

## The demos

```sh
cargo run -p counter --release      # M1: buttons, toggle, slider, a timer
cargo run -p presets --release      # M2: app registrations, Kit token styles, scoped child
cargo run -p form --release         # M2: controlled text fields, validation, focus/scroll
cargo run -p feed --release         # M3: host functions, virtualList, Kit list, motion, Live
```

Each example has the same shape: `app.ts` is the `@effect/ui` app, `main.ts` calls
`RuneApp.run`, and `src/lib.rs` is the Rust host (`EffectView` + `EffectRuntime`). Rune's headless tooling works on
debug builds:

```sh
cargo run -p counter -- --script examples/counter/snap.json --snap counter.png --at 2 --scale 2
cargo run -p form -- --script examples/form/snap.json --snap form.png --at 2.2 --scale 2
cargo run -p presets -- --script examples/presets/snap.json --snap presets.png --at 1.6 --scale 2
cargo run -p feed -- --script examples/feed/snap.json --snap feed.png --at 2.4 --scale 2
cargo run -p counter -- --tree tree.json
```

## The runner (TS-only apps)

```sh
cargo build -p effect-rune-runner                 # the CLI finds target/{release,debug} in this repo
cd examples/todo-ts && bun run dev                # effect-rune run main.ts --watch
bun ../../packages/effect-rune/cli/main.js run main.ts -- --snap todo.png --realtime --at 2 --scale 2
```

`--realtime` matters for `--snap` here: on Rune's virtual clock the snapshot can be taken
before the JS thread's first commit. `EFFECT_RUNE_RUNNER=/path/to/binary` or `--runner` picks
another runner binary. The runner's headless tests (`crates/effect-rune-runner/tests/todo.rs`)
call the CLI with `bun` (`BUN=/path/to/bun` to override).

### Packing and releasing

```sh
cargo build --release -p effect-rune-runner --features tooling   # ~34 MB, thin LTO, stripped
node scripts/pack.mjs          # dist/npm/just-be-effect-rune-0.1.0.tgz + -darwin-<cpu>-0.1.0.tgz
```

To try them as a user would: in an empty folder, `npm init -y`, then
`npm i <repo>/dist/npm/just-be-effect-rune-darwin-arm64-0.1.0.tgz <repo>/dist/npm/just-be-effect-rune-0.1.0.tgz effect@4.1.7 https://pkg.pr.new/Effect-TS/ui/@effect/ui@82a1750`,
copy `examples/todo-ts/{app,main}.ts` in, and `npx effect-rune run main.ts`.

`.github/workflows/release.yml` is manual (Actions → release → Run workflow). It builds the
runner on `macos-15` (arm64) and `macos-15-intel` (x64), packs all three tarballs and uploads
them as an artifact. Publishing to npm happens only when run with `publish` checked, and needs
an `npm` environment (add required reviewers to gate it) holding an `NPM_TOKEN` secret with
publish rights on the `@just-be` scope. Bump the version in `Cargo.toml` and
`packages/effect-rune/package.json` together; `pack.mjs` refuses a runner whose version differs.

A custom runner crate from `effect-rune init --rust` depends on this repo by git URL, so it
builds only once the runner is pushed; to try it before then, point its two dependencies at
`crates/effect-rune` and `crates/effect-rune-runner` by `path`.

## Measurements

These are ignored tests; run them in release:

```sh
cargo test --release -p effect-rune --test virtual_bench -- --ignored --nocapture   # virtualList
cargo test --release -p feed --test startup -- --ignored --nocapture               # startup
```
