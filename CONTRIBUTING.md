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

### Per platform

- **macOS**: Xcode command line tools. Rendering uses Metal.
- **Linux** (glibc): a C toolchain, `pkg-config`, and Rune's system packages. On Debian/Ubuntu:
  `sudo apt-get install build-essential pkg-config libxkbcommon-dev libvulkan1
  mesa-vulkan-drivers libfontconfig1`. Rendering is Vulkan (wgpu); without a GPU, Mesa's
  lavapipe (`mesa-vulkan-drivers`) renders headless runs and windows. The runner links only
  glibc and loads X11 or Wayland, `libxkbcommon`, `libvulkan` and fontconfig at run time.
- **Windows**: the MSVC toolchain (Visual Studio Build Tools, "Desktop development with C++"),
  `rustup`'s default `x86_64-pc-windows-msvc`. Rendering is D3D12, with WARP (software) when
  there is no GPU. Run the commands below from Git Bash or PowerShell; `.gitattributes` keeps
  LF line endings in the checkout.

- **iOS** (M6, from a Mac): Xcode 16+ with an iOS simulator runtime, and the Rust targets:
  `rustup target add aarch64-apple-ios-sim aarch64-apple-ios`. See "iOS" below.

No desktop platform needs libclang: `rquickjs-sys` ships pregenerated bindings for every
desktop target. iOS runs bindgen, with Xcode's libclang.

## Checks

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test                 # Rust unit tests, EffectView apply/view, examples' and the runner's headless tests
bun run test               # TS adapter tests (packages/effect-rune), then `cargo test --workspace`
bun run check              # tsc --noEmit for every TS workspace
```

CI (`.github/workflows/ci.yml`) runs the same on `macos-15`, `ubuntu-24.04` and `windows-2025`,
with `cargo clippy -- -D warnings`, a check that the generated protocol TS is committed, and
the install smoke test (`scripts/smoke.mjs`, below) against each platform's debug runner. The
workflows install Rust with `rustup` from `rust-toolchain.toml` and Bun from `package.json`'s
`packageManager`; keep those and `mise.toml` in step.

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
node scripts/pack.mjs          # dist/npm/just-be-effect-rune-0.1.0.tgz + -<platform>-0.1.0.tgz
node scripts/smoke.mjs         # install both in a temp folder, run todo-ts headless, check it
```

Platform names (`darwin-arm64`, `darwin-x64`, `linux-x64-gnu`, `linux-arm64-gnu`,
`win32-x64-msvc`) live in `packages/effect-rune/cli/platform.js`, which the CLI and `pack.mjs`
share. `pack.mjs --runner <binary> --platform <name>` packs another platform's binary; it runs
`--version` on it only when it can run here.

`scripts/smoke.mjs` is what a user does: in an empty temp folder it `npm install`s the library
and this machine's platform tarball (plus `effect` and `@effect/ui` from the registry), copies
`examples/todo-ts/{app,main}.ts` in, and runs `npx effect-rune run main.ts -- --script ...
--realtime --tree ...` headless: three todos added, the second ticked. It checks the element
tree (`2 items left`, `Clear done (1)`) and the saved `todos.json` (data folders go under
`RUNE_DIRS_ROOT` in the temp folder). `--snap out.png` saves a picture, `--keep` the folder.

`.github/workflows/release.yml` is manual (Actions → release → Run workflow). It builds the
runner on `macos-15` (darwin-arm64), `macos-15-intel` (darwin-x64), `ubuntu-22.04`
(linux-x64-gnu), `ubuntu-22.04-arm` (linux-arm64-gnu) and `windows-2025` (win32-x64-msvc),
runs the smoke test on each, then packs all six tarballs and uploads them as an artifact.
Ubuntu 22.04 sets the Linux runners' glibc floor at 2.35. Publishing to npm happens only when run with `publish` checked, and needs
an `npm` environment (add required reviewers to gate it) holding an `NPM_TOKEN` secret with
publish rights on the `@just-be` scope. Bump the version in `Cargo.toml` and
`packages/effect-rune/package.json` together; `pack.mjs` refuses a runner whose version differs.

A custom runner crate from `effect-rune init --rust` depends on this repo by git URL, so it
builds only once the runner is pushed; to try it before then, point its two dependencies at
`crates/effect-rune` and `crates/effect-rune-runner` by `path`.

### Linux in Docker (from a Mac)

`scripts/linux.Dockerfile` is an Ubuntu image with Rune's packages, lavapipe, Xvfb and the pinned
Rust, Bun and Node; `scripts/linux.sh` runs a command in it with this checkout at `/work` and
Linux's `target/`, `node_modules` and Cargo caches in Docker volumes (the Mac's are untouched).
On Apple silicon that is `linux-arm64-gnu`.

```sh
docker build -t effect-rune-linux -f scripts/linux.Dockerfile scripts
scripts/linux.sh bash -c 'bun install && cargo test'
scripts/linux.sh bash -c 'cargo build --release -p effect-rune-runner --features tooling &&
  node scripts/pack.mjs --out /tmp/pack && node scripts/smoke.mjs --tarballs /tmp/pack'
# a real window, on a virtual X display:
scripts/linux.sh xvfb-run -a node packages/effect-rune/cli/main.js run examples/todo-ts/main.ts
```

`--build-arg UBUNTU=22.04` (tag it `effect-rune-linux:22.04`) matches the release builds' glibc.

### Windows from a Mac

There is no local Windows run; CI is the check. `cargo clippy --target x86_64-pc-windows-gnu`
type-checks the `cfg(windows)` code (the same paths as MSVC) with [zig](https://ziglang.org) as
the C compiler for QuickJS: `rustup target add x86_64-pc-windows-gnu`, then point
`CC_x86_64_pc_windows_gnu` at a wrapper that runs `zig cc -target x86_64-windows-gnu` with the
`--target=` argument removed, and `AR_x86_64_pc_windows_gnu` at one running `zig ar`.

### iOS

`crates/effect-rune-ios` hosts an app in a UIKit view: Rune's `LayerHost` on the view's
`CAMetalLayer`, the `effect-js` thread, and a C ABI (`include/effect_rune.h`) that
`swift/EffectRuneView.swift` drives. `examples/counter-ios` is the counter as an iOS app: a
`staticlib` crate exporting `effect_rune_app_new`, and an Xcode project in `ios/` (generated
from `ios/project.yml` with XcodeGen and committed). The JS bundle is compiled into the Rust
library (`include_bytes!` in `examples/counter`), so the app ships no JS file.

```sh
bun install                                    # the bundle is built by counter's build.rs
open examples/counter-ios/ios/Counter.xcodeproj   # pick a simulator, Run

# or from the shell, with any iPhone simulator (`xcrun simctl list devices available`):
SIM='platform=iOS Simulator,name=iPhone 16'
cd examples/counter-ios/ios
xcrun simctl boot 'iPhone 16'
xcodebuild build -project Counter.xcodeproj -scheme Counter -sdk iphonesimulator \
  -destination "$SIM" -derivedDataPath ../../../target/xcode \
  CODE_SIGNING_ALLOWED=NO
xcrun simctl install booted ../../../target/xcode/Build/Products/Debug-iphonesimulator/Counter.app
xcrun simctl launch --console-pty booted dev.just-be.effect-rune.counter   # prints startup ms
xcrun simctl io booted screenshot counter.png

# the UI test: taps +1 twice and Reset through XCUITest, reads the count back
xcodebuild test -project Counter.xcodeproj -scheme Counter -sdk iphonesimulator \
  -destination "$SIM" -derivedDataPath ../../../target/xcode \
  CODE_SIGNING_ALLOWED=NO
```

The Xcode "Build Rust" phase runs `ios/build-rust.sh`: `cargo build -p counter-ios` for
`aarch64-apple-ios-sim` (simulator) or `aarch64-apple-ios` (device), `--release` for the
Release configuration, with `IPHONEOS_DEPLOYMENT_TARGET=17.0` and the iOS SDK as bindgen's
sysroot. It runs cargo in a clean environment: Xcode's exported build settings (`SDKROOT`, ...)
break host build scripts, and a `RUSTUP_TOOLCHAIN` from a global tool manager would override
`rust-toolchain.toml`. It finds `cargo` in `~/.cargo/bin` or mise's shims. After editing
`project.yml`, regenerate with `mise x xcodegen@2.46.0 -- xcodegen` in `ios/`. Device builds
need a `DEVELOPMENT_TEAM` for signing.

Without Xcode, `cargo test -p effect-rune-ios` runs the same host on macOS (a window-less
`CAMetalLayer`, touches in, the element tree read back), and
`cargo clippy -p effect-rune-ios -p counter-ios --lib --target aarch64-apple-ios-sim` checks the
iOS build (set `BINDGEN_EXTRA_CLANG_ARGS_aarch64_apple_ios_sim=--sysroot=$(xcrun --sdk
iphonesimulator --show-sdk-path)` and `IPHONEOS_DEPLOYMENT_TARGET=17.0` on a clean build).
CI's `ios-sim` job runs that clippy, the Xcode build, a `simctl` launch (log and screenshot) and
the UI test on `macos-15`. The launch and UI test steps are non-blocking for now: check the run
summary or the warning annotation for their outcome, not the step's green tick.

## Measurements

These are ignored tests; run them in release:

```sh
cargo test --release -p effect-rune --test virtual_bench -- --ignored --nocapture   # virtualList
cargo test --release -p feed --test startup -- --ignored --nocapture               # startup
```
