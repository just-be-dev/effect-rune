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
the install smoke test (`scripts/smoke.mjs`, below) against each platform's debug runner, and
the init check (`scripts/init-check.mjs`, below). The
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

Each example has the same shape: `app.ts` is the `effect/ui` app, `main.ts` calls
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
another runner binary (the env var beats `effectRune.runner` in `package.json`). The runner's headless tests (`crates/effect-rune-runner/tests/todo.rs`)
call the CLI with `bun` (`BUN=/path/to/bun` to override).

### Packing and releasing

```sh
cargo build --release -p effect-rune-runner --features tooling   # ~34 MB, thin LTO, stripped
node scripts/pack.mjs          # dist/npm/just-be-effect-rune-<version>.tgz + -<platform>-<version>.tgz
node scripts/smoke.mjs         # install both in a temp folder, run todo-ts headless, check it
node scripts/init-check.mjs    # `effect-rune init` from the tarballs, npm install, npm run check
```

Platform names (`darwin-arm64`, `darwin-x64`, `linux-x64-gnu`, `linux-arm64-gnu`,
`win32-x64-msvc`) live in `packages/effect-rune/cli/platform.js`, which the CLI and `pack.mjs`
share. `pack.mjs --runner <binary> --platform <name>` packs another platform's binary; it runs
`--version` on it only when it can run here.

`scripts/smoke.mjs` is what a user does: in an empty temp folder it `npm install`s the library
and this machine's platform tarball (plus `effect` from the registry), copies
`examples/todo-ts/{app,main}.ts` in, and runs `npx effect-rune run main.ts -- --script ...
--realtime --tree ...` headless: three todos added, the second ticked. It checks the element
tree (`2 items left`, `Clear done (1)`) and the saved `todos.json` (data folders go under
`RUNE_DIRS_ROOT` in the temp folder). `--snap out.png` saves a picture, `--keep` the folder.

`scripts/init-check.mjs` checks the `effect-rune init` template the same way: it installs the
tarballs in an empty folder, runs `npx effect-rune init app`, points the new app's
`@just-be/effect-rune` at the tarball (that version is not on the registry yet), then runs
`npm install`, `npm run check` (`tsc`) and `effect-rune --version` in it. 0.1.0 shipped a
template that failed its own typecheck. Apps type-check the library's `.ts` sources with the
template's tsconfig (`lib: ["es2022"]`, `types: []`), so `src/` must not use DOM or Node
globals directly: `src/globals.ts` types the few it needs, and the library's `bun run check`
also runs `tsc -p tsconfig.bare.json` (those settings) so a new use fails before packing.

`.github/workflows/release.yml` is manual (Actions → release → Run workflow). It builds the
runner on `macos-15` (darwin-arm64), `macos-15-intel` (darwin-x64), `ubuntu-22.04`
(linux-x64-gnu), `ubuntu-22.04-arm` (linux-arm64-gnu) and `windows-2025` (win32-x64-msvc),
runs the smoke test on each, then packs all six tarballs and uploads them as an artifact.
Ubuntu 22.04 sets the Linux runners' glibc floor at 2.35. Publishing to npm happens only when
run with `publish` checked, in the `npm` environment (add required reviewers to gate it). Bump
the version in `Cargo.toml` and
`packages/effect-rune/package.json` together; `pack.mjs` refuses a runner whose version differs.

#### npm trusted publishing (no token)

The `publish` job uses [npm trusted publishing](https://docs.npmjs.com/trusted-publishers):
the job's GitHub OIDC token (`permissions: id-token: write`) is traded for a short-lived
publish token, and npm adds provenance on its own. There is no `NPM_TOKEN` secret; delete one
if it is still set. The job needs Node 22.14+ and npm 11.5.1+ (it runs `npm install -g
npm@latest`), and every published `package.json` needs `repository.url` set to
`git+https://github.com/just-be-dev/effect-rune.git` (the library's has it; `pack.mjs` copies it
into the platform packages), or provenance and the trust check fail.

npm can only trust a workflow for a package that already exists, so the six names
(`@just-be/effect-rune` and `@just-be/effect-rune-<platform>` for each platform in
`cli/platform.js`) need a one-time setup, from your machine:

```sh
npm install -g npm@latest        # `npm trust` needs npm 11.15.0+
npm login                        # an account with 2FA and publish rights on @just-be
scripts/npm-bootstrap.sh --dry-run   # what it would do; changes nothing
scripts/npm-bootstrap.sh
```

For each name not on the registry it publishes a placeholder `0.0.0` (a README saying
"placeholder, see 0.1.0+", MIT, the repository URL) with `--access public --tag bootstrap`.
Then for each name it runs `npm trust github <name> --file release.yml --repo
just-be-dev/effect-rune --env npm --allow-publish -y`, 2 seconds apart (npm's rate limit). It
is safe to run again: existing names are not republished, and names that already trust
`release.yml` are skipped. A name trusting some other publisher stops the script, since npm
allows one per package (`npm trust list <name>`, then `npm trust revoke <name> --id <id>`).
npm may ask for a 2FA code or browser confirmation along the way.

The placeholder is briefly `latest`: the registry gives a new package's first version
`latest` whatever `--tag` says, and `latest` cannot be removed. The release publishes without
`--tag`, so `latest` moves to 0.1.0, and the job's last step fails unless `npm dist-tag ls <name>`
shows `latest` at the version it just published within 15 minutes. The registry lags: after the
first release, dist-tags took minutes to update and the new tarballs 404'd for about 15
minutes, so `npm install` right after a release can silently skip a platform package (an
optional dependency) and `effect-rune` then reports no runner. Wait and retry. npm also created
a `0.0.0-stage` version per name ("Temporary package placeholder for staged publishing") when
the bootstrap created the package; it is harmless. `bootstrap` stays on 0.0.0, which is
harmless; `npm deprecate '<name>@0.0.0' "placeholder, use 0.1.0+"` hides it from installs that
ask for a range including it.

A custom runner crate from `effect-rune init --rust` depends on this repo by git URL, so it
builds only once the runner is pushed; to try it before then, point its two dependencies at
`crates/effect-rune` and `crates/effect-rune-runner` by `path`.

### Packaging apps

`effect-rune package app.ts` (`packages/effect-rune/cli/package.js`, icons in `icon.js`) builds
this platform's format from a runner binary and the production bundle. Every format holds an
`app` folder next to the runner (`app.json` with the runner's arguments, `app.js` and its source
map, `icon.png`), which the runner finds from its own path: `Contents/Resources/app` in a `.app`,
`<install dir>\app` from the MSI, `usr/share/<slug>/app` in an AppImage.

Tools, per platform:

- **macOS**: Xcode command line tools (`codesign`, `ditto`, `xcrun notarytool`/`stapler`).
- **Windows**: the WiX Toolset 6, `dotnet tool install --global wix --version 6.0.2` (or
  `WIX=<path>`). WiX 4 to 6 work; WiX 7 is refused because it needs its OSMF EULA accepted
  (`-acceptEula`), which is the user's call, not ours. `signtool` (Windows SDK) only to sign.
- **Linux**: `appimagetool` (`APPIMAGETOOL=<path>` or on `PATH`), from
  https://github.com/AppImage/appimagetool/releases/tag/continuous, and the `file` command,
  which appimagetool calls. Where there is no FUSE (CI, Docker), set
  `APPIMAGE_EXTRACT_AND_RUN=1` for both appimagetool and the AppImage it builds.

```sh
cargo build --release -p effect-rune-runner          # what users get; add --features tooling for --script
cd examples/todo-ts && node ../../packages/effect-rune/cli/main.js package main.ts \
  --runner ../../target/release/effect-rune-runner   # dist/Todos-0.1.0-macos-arm64.zip and dist/Todos.app
open dist/Todos.app

# the smoke test CI runs: package, install (unzip / msiexec / chmod), run headless, check
cargo build -p effect-rune-runner
node scripts/package-smoke.mjs --runner target/debug/effect-rune-runner [--snap out.png]
node scripts/package-smoke.mjs --package dist/Todos-0.1.0-x64.msi    # a package built elsewhere
```

The smoke test drives the app with Rune's `--script`/`--tree`, so the package must hold a
runner with Rune's tooling (debug, or `--features tooling`); a release package does not
answer those flags. On Windows it installs per user with `msiexec /qn`, checks the Start menu
shortcut, and uninstalls at the end. CI's `installed-*` jobs repeat the install and run on a
fresh VM that has only Node and the downloaded package.

#### Signing and credentials

Nothing is needed for a local or CI build: macOS packages are signed ad hoc (they pass
`codesign --verify --strict` and run on the machine that built them; on another Mac Gatekeeper
refuses a downloaded ad hoc app until the user allows it in System Settings → Privacy &
Security), and MSI/AppImage are unsigned. For releases the user provides:

| What | Where it goes | Used for |
| --- | --- | --- |
| A **Developer ID Application** certificate (Apple Developer Program, $99/yr), in the login keychain, or in CI a base64 `.p12` + password imported into a temp keychain | `--sign "Developer ID Application: Name (TEAMID)"` or `APPLE_SIGN_IDENTITY` | `codesign` with the hardened runtime and a secure timestamp |
| Notary credentials, one of: a keychain profile from `xcrun notarytool store-credentials <name>`; an App Store Connect API key (`.p8`, key id, issuer id); an Apple ID + app-specific password + team id | `APPLE_NOTARY_PROFILE`; or `APPLE_API_KEY_PATH` + `APPLE_API_KEY_ID` + `APPLE_API_ISSUER`; or `APPLE_ID` + `APPLE_APP_PASSWORD` + `APPLE_TEAM_ID` | `--notarize`: `notarytool submit --wait`, then `stapler staple` and `validate` |
| Optional: a Windows code-signing certificate (`.pfx`; OV, or EV/Azure Trusted Signing for immediate SmartScreen reputation) | `WINDOWS_CERTIFICATE_PATH`, `WINDOWS_CERTIFICATE_PASSWORD`, `WINDOWS_TIMESTAMP_URL` (default DigiCert), `SIGNTOOL` | `signtool sign` on the `.exe` and the `.msi` |

The API key is the one to use in CI (no 2FA). `--notarize` refuses an ad hoc identity. The
runtime needs no entitlements: QuickJS interprets, there is no JIT. None of the notarize or
Windows-signing paths has run yet (no credentials); see docs/DESIGN.md, "M7 as built".

**Notifications on macOS** need an installed app: on macOS 27 an app started from a temp or
build folder (ad hoc signed) gets "Notifications are not allowed for this application"
without a prompt, so `RuneNotify.permission()` is `denied` and posts are dropped. Copied to
`/Applications` or `~/Applications` (registered with Launch Services), the same ad hoc signed
kind of app got the system's permission prompt. A Developer ID app should behave the same
(not yet checked). Once denied, re-allow it in System Settings → Notifications.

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
the UI test on `macos-15`; all of them fail the job. The launch log, screenshot and `.xcresult`
are in the run's `counter-ios` artifact.

## Measurements

These are ignored tests; run them in release:

```sh
cargo test --release -p effect-rune --test virtual_bench -- --ignored --nocapture   # virtualList
cargo test --release -p feed --test startup -- --ignored --nocapture               # startup
```
