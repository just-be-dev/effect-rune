# effect-rune

effect-rune runs Effect UI apps written in TypeScript and draws them natively with [Rune](https://github.com/anomalyco/rune). The TypeScript runs in an embedded QuickJS engine (rquickjs) inside a Rust app, on its own thread. You can run an app with no Rust at all, or embed the library in your own Rust or iOS app.

![The todo-ts example, after a hot reload kept its Model](docs/screenshots/m4-todo-hot-reload.png)

## Quick start

```sh
npx @just-be/effect-rune init my-app   # app.ts, main.ts, package.json, tsconfig.json
cd my-app && npm install
npx effect-rune run main.ts            # bundle with esbuild, open a window
npx effect-rune run main.ts --watch    # rebuild on save; Models are kept where they can be
```

`@just-be/effect-rune` is on npm. It pulls in a prebuilt runner for your machine (`@just-be/effect-rune-<platform>`) as an optional dependency. Platforms:

- macOS: arm64, x64
- Linux: x64, arm64 (glibc 2.35+). Needs Vulkan (`libvulkan1`, plus `mesa-vulkan-drivers` if there's no GPU driver), `libxkbcommon`, and X11 or Wayland.
- Windows: x64

Window options (`title`, `size`, `minSize`, `resizable`, `theme`, `appId`) go under `"effectRune"` in `package.json`, or on the command line (`--title`, `--size 520x640`).

To try an unreleased build, run `cargo build --release -p effect-rune-runner --features tooling`, then `node scripts/pack.mjs`. Install `dist/npm/just-be-effect-rune-<version>.tgz` and the platform tarball.

## How it works

An app is plain `effect/ui`. Only the view's tags come from the `@just-be/effect-rune` vocabulary (`h.col`, `h.text`, `h.kit.button`, ...). This is an excerpt from `examples/counter/app.ts`:

```ts
view: (h, model) =>
  h.col.style({ gap: 20, align: "center" }).children(
    h.text.style({ size: 48, weight: "bold" }).key("count").children(String(model.count)),
    h.kit.button.key("increment").prop("label", `+${model.step}`)
      .prop("variant", "submit").on("press", Message.Increment())
  )
```

The adapter turns each update into a commit, and Rust applies the commit to a Rune view. Events come back to `update` as typed messages. [docs/DESIGN.md](docs/DESIGN.md) has the full design.

Services are Effects you import from `@just-be/effect-rune`: `RuneHttp`, `RunePrefs` (and a `KeyValueStore` layer), `RuneFiles`, `RuneShell`, `RuneClipboard`, `RuneNotify` and `RuneSocket`. `RuneNotify` posts notifications from packaged apps. `RuneSocket` reads a Unix or TCP socket as a `Stream` of lines or NDJSON events.

To add your own Rust view or host function, run `npx effect-rune init --rust`. That creates a custom runner crate, and `effectRune.runner` makes `run` use it.

## What's in the vocabulary

Details are in [docs/DESIGN.md](docs/DESIGN.md).

- Text wrapping, truncation and typed color tokens (section 4.5).
- App menus and keyboard shortcuts as elements, with typed chords such as `"mod+shift+f"` (section 4.8).
- `h.kit.textArea`, a multi-line editor, and `h.popover`, which floats over an element or a text caret (section 4.5).
- Selection, highlights and find in `h.text` and `h.kit.markdown`. `.highlight(id)` on a popover anchors it to a highlighted range (section 4.9).
- `h.kit.markdown`, `h.kit.mermaid` and `h.kit.image`. Links never open by themselves: the app gets a `link` event and decides what to do.
- Experimental: `LiveStore` keeps component Models across script restarts, and `LiveCode` (`effect-rune run --live`) lets an app edit, type-check and reload its own source (section 8, "Malleable apps").

## Examples

Run a Rust-hosted example with `mise install && bun install`, then `cargo run -p feed --release`. The others are `counter`, `form`, `presets`, `composer`, `markdown` and `app-shell`.

- `counter`: the first demo, with headless tests.
- `counter-ios`: the counter as an iOS app.
- `form`: controlled text fields, validation, focus.
- `composer`: a chat composer with @-mention completion and image paste.
- `app-shell`: split view, tabs, a settings sheet.
- `feed`: host functions, a live host stream, `virtualList`.
- `markdown`: Markdown, diagrams, images, find and comments.
- `presets`: custom registrations and Kit token styles.
- `todo-ts`: TypeScript only. Files service, motion, hot reload.
- `notes`: TypeScript only. A Markdown notes app with a split view, find and comments.
- `malleable`: TypeScript only. Edit the app's source from inside the window: Apply type-checks, rebuilds and hot swaps, and the state survives restarts and schema changes (`LiveStore`, `LiveCode`, experimental).

Run the TypeScript-only ones against a locally built runner:

```sh
cargo build -p effect-rune-runner && cd examples/todo-ts && bun run dev
```

## Packaging

```sh
npx effect-rune package main.ts     # dist/<Name>-<version>-macos-arm64.zip (a signed .app)
                                    # Windows: dist/<Name>-<version>-x64.msi
                                    # Linux:   dist/<Name>-<version>-x86_64.AppImage
```

Each platform builds its own format. Metadata comes from `package.json` (`version`, `description` and `"effectRune": { "title", "appId", "icon", "publisher", "category" }`). The icon is a square PNG (1024 px is best). It's converted to `.icns`, `.ico` and a 256 px PNG, and without one the app gets a default icon.

- macOS: signed ad hoc. For a Developer ID, pass `--sign` (or set `APPLE_SIGN_IDENTITY`), and add `--notarize` to notarize.
- Windows: needs the WiX Toolset 6 (`dotnet tool install --global wix --version 6.0.2`).
- Linux: needs `appimagetool`.

Signing and credentials: [CONTRIBUTING.md, "Packaging apps"](CONTRIBUTING.md#packaging-apps).

## iOS

```sh
rustup target add aarch64-apple-ios-sim && bun install
open examples/counter-ios/ios/Counter.xcodeproj    # choose a simulator, Run
```

Swift is only used for the view (`EffectRuneView`). The `effect/ui` app and its JS bundle are compiled into the Rust static library. See CONTRIBUTING.md for the command-line build and the UI test.

<img src="docs/screenshots/m6-counter-ios-after.png" alt="The counter on the iOS simulator after two taps on +1" width="300">

## Repo layout

- `crates/effect-rune`: protocol types, `EffectView`, Kit controls
- `crates/effect-rune-js`: the `effect-js` thread and `testing::Harness`
- `crates/effect-rune-runner`: the `Runner` builder and the prebuilt binary
- `crates/effect-rune-build`: `build.rs` helper that bundles an app's TypeScript
- `crates/effect-rune-ios`: the iOS host
- `packages/effect-rune`: the npm package: adapter, vocabulary, services and the CLI

Setup and checks are in [CONTRIBUTING.md](CONTRIBUTING.md). CI runs the checks on macOS, Linux and Windows, and builds and UI-tests the counter on the iOS simulator.

## License

[MIT](LICENSE) © 2026 Justin Bennett
