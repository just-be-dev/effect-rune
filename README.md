# effect-rune

Write an app as an Effect UI component in TypeScript and have [Rune](https://github.com/anomalyco/rune) draw it natively. The TypeScript runs in an embedded QuickJS engine (rquickjs) inside a Rust app, on its own thread.

There are two ways to use it:

- **TypeScript only.** `npx effect-rune run app.ts` opens a window. No Rust toolchain needed. It runs on macOS (arm64, x64), Linux (x64, arm64; glibc 2.35+) and Windows (x64), with `--watch` hot reload.
- **Rust app.** Embed the library and register your own views and host functions. The same library runs in iOS apps.

HTTP, preferences, files, shell, clipboard and dialogs are available as Effect services. `npx effect-rune package` builds a signed macOS `.app`, a Windows MSI or a Linux AppImage. CI builds on all three desktop systems and the iOS simulator.

For the design, see [docs/DESIGN.md](docs/DESIGN.md). For setup and checks, see [CONTRIBUTING.md](CONTRIBUTING.md).

![The todo-ts example, after a hot reload kept its Model](docs/screenshots/m4-todo-hot-reload.png)

## TypeScript only: the runner

```sh
npx @just-be/effect-rune init my-app   # app.ts, main.ts, package.json, tsconfig.json
cd my-app && npm install
npx effect-rune run main.ts            # bundle with esbuild, open a window
npx effect-rune run main.ts --watch    # rebuild on save; Models are kept where they can be
```

`@just-be/effect-rune` is on npm. It pulls in the prebuilt runner for your machine as an optional dependency, `@just-be/effect-rune-<platform>`. The platforms are `darwin-arm64`, `darwin-x64`, `linux-x64-gnu`, `linux-arm64-gnu` and `win32-x64-msvc`.

To try an unreleased build, run `cargo build --release -p effect-rune-runner --features tooling`, then `node scripts/pack.mjs`. Install `dist/npm/just-be-effect-rune-<version>.tgz` and the platform tarball.

On Linux the runner needs Vulkan (`libvulkan1`, plus `mesa-vulkan-drivers` if there's no GPU driver), `libxkbcommon`, and X11 or Wayland.

Window options go under `"effectRune"` in `package.json`: `title`, `size`, `minSize`, `resizable`, `theme` and `appId`. You can also pass flags such as `--title` and `--size 520x640`.

Services are Effects exported from `@just-be/effect-rune`: `RuneHttp`, `RunePrefs` (and a `KeyValueStore` layer), `RuneFiles`, `RuneShell` and `RuneClipboard`.

If the app needs its own Rust view or host function, run `npx effect-rune init --rust` to get a custom runner crate, and set `effectRune.runner` so `run` uses it. The runner is picked in this order: `--runner`, the `EFFECT_RUNE_RUNNER` env var (an explicit override, so it beats `package.json`), `effectRune.runner`, then the installed platform package.

To run an example against the locally built runner:

```sh
cargo build -p effect-rune-runner && cd examples/todo-ts && bun run dev
```

### Text and colors

`h.text` wraps at its container's width. `style({ wrap })` is `"word"` (the default), `"anywhere"` (also breaks inside long URLs, paths and hashes) or `"none"` (one line). `lines: n` clamps to n lines with an ellipsis. `truncate: true` is one line with an ellipsis.

Colors (`color`, `fill`, `borderColor`) are Kit tokens such as `"text"`, `"muted"`, `"accent"`, `"card"` and `"layer02"`, or `#rrggbb` hex. The `ColorToken` type is generated from Rust, so an unknown token is a type error.

### Packaging an app

```sh
npx effect-rune package main.ts     # dist/<Name>-<version>-macos-arm64.zip (a signed .app)
                                    # Windows: dist/<Name>-<version>-x64.msi
                                    # Linux:   dist/<Name>-<version>-x86_64.AppImage
```

Each platform builds its own format, because the runner is a native binary.

Metadata comes from `package.json`: its `version` and `description`, plus `"effectRune": { "title", "appId", "icon", "publisher", "category" }`. The icon is a square PNG (1024 px is best). It's converted to `.icns`, `.ico` and a 256 px PNG without any image tools. With no icon, the app gets a default one.

- macOS: the `.app` is signed ad hoc. For a Developer ID, pass `--sign` (or set `APPLE_SIGN_IDENTITY`), and add `--notarize` to notarize.
- Windows: needs the WiX Toolset 6 (`dotnet tool install --global wix --version 6.0.2`).
- Linux: needs `appimagetool`.

Signing and credentials are covered in [CONTRIBUTING.md, "Packaging apps"](CONTRIBUTING.md#packaging-apps).

Packaged apps can post notifications with `RuneNotify` (`post`, `remove`, `permission`, `clicks`).

`RuneSocket` reads a daemon's Unix or TCP socket as a `Stream` of lines or decoded NDJSON events, without polling:

```ts
import { RuneSocket } from "@just-be/effect-rune/services"

Subscription.make("daemon", RuneSocket.json({ unix: "~/.myapp/daemon.sock" }, Event, { send: "subscribe\n" })
  .pipe(Stream.map(event => Message.Event({ event }))))
```

## Rust apps: the library

```sh
mise install && bun install
cargo run -p feed --release      # or: counter, form, presets, composer, markdown, app-shell
```

The TS app (`examples/counter/app.ts`) is plain `effect/ui`, written with the `@just-be/effect-rune` vocabulary (`h.col`, `h.text`, `h.kit.button`, ...). It runs in QuickJS on its own thread, and Rune draws it.

### Menus and shortcuts

App menus and keyboard shortcuts are elements: `h.menu`, `h.menuItem`, `h.menuSeparator` and `h.shortcut`. Chords are typed: `"mod+shift+f"` is ⌘ on macOS and Ctrl elsewhere. See docs/DESIGN.md section 4.8.

### Text areas and popovers

`h.kit.textArea` is a multi-line editor. It grows from `rows` to `maxRows` lines. Return types a newline, and ⌘↩ (or `submitKeys`) sends `submit`. It also reports:

- the caret and selection (`selection`, as UTF-16 offsets, the way JS counts them)
- image pastes (`paste`, base64 PNG)
- copied and dropped files

`RuneCommand.setSelection` and `RuneCommand.insertText` edit it from `update`.

`h.popover` floats its children by an element or by a text input's caret. It can take ↑ ↓ ↩ ⇥ Esc from the focused field, which is what an @-mention list needs. See docs/DESIGN.md section 4.5 and `examples/composer`.

### Selection and highlights

Read-only text has ranges too. `h.text.selectable()` and `h.kit.markdown` send `selection` (`{ start, end, text, rect }`, UTF-16 offsets into the text or the Markdown `source`). They paint `highlights` (`{ start, end, id?, tone?, current? }`) and send `highlightPress` with the pressed highlight's id. `kit.markdown`'s `find` paints a query's matches.

`h.popover.selection()` hangs a Comment button over the selected words. `.highlight(id)` hangs a thread from a comment. `RuneCommand.scrollToHighlight` is find next. See docs/DESIGN.md section 4.9 and the notes page of `examples/markdown`.

### Rich text

| Tag | Props | Events |
| --- | --- | --- |
| `h.kit.markdown` | `source`, `size` (`small`/`regular`/`large`), `color`, `mutedColor`, `linkColor`, `headingColor`, `selectable`, `copySource`, `wrapCode`, `copyButton`, `highlight`, `streaming`, `hardBreaks`, `autolink`, `proseWidth`, `imageBase`, `highlights`, `find: { query, caseSensitive?, current? }` | `link: { href, text? }`, `copy: { text, language? }`, `imageError`, `selection`, `highlightPress: { id }`, `find: { query, count }` |
| `h.text` | `.selectable()`, `.highlights([{ start, end, id?, tone?, current? }])` | `selection: { start, end, text, rect, backward }` (or `undefined` when cleared), `highlightPress: { id }` |
| `h.kit.mermaid` | `source`, `maxWidth`, `showSource` | `error: { kind, message, line? }` |
| `h.kit.image` | `src` (path, `file:`, `http(s):`, `data:`) or `.bytes(data, mime)`, `alt`, `width`, `height`, `fit` (`contain`/`cover`/`fill`) | `load: { src, width, height }`, `error: { src, message, notFound }` |

Links never open by themselves. `link` hands the model the `href` and the link's words, and the app decides: route `app:` links itself, and open the rest with `RuneShell.openUrl`. A bad diagram or a missing picture shows an error in place and arrives as a typed event, once per value.

```ts
h.kit.markdown.key("doc").prop("source", text)
  .on("link", e => Message.Linked({ href: e.href, text: e.text ?? null }))
```

## Repo layout

| Path | What |
| --- | --- |
| `crates/effect-rune` | Protocol types, `EffectView` (apply commits, memoized view), registrations, Kit controls |
| `crates/effect-rune-js` | `EffectRuntime`: the `effect-js` thread (rquickjs), prelude, timers, teardown; `testing::Harness` |
| `crates/effect-rune-runner` | `Runner` builder, standard services, the prebuilt `effect-rune-runner` binary |
| `crates/effect-rune-build` | `build.rs` helper that bundles an app's TS |
| `crates/effect-rune-ios` | iOS host: Rune's `LayerHost` + the `effect-js` thread, a C ABI (`include/effect_rune.h`) and the Swift `EffectRuneView` |
| `packages/effect-rune` | npm `@just-be/effect-rune`: adapter (`Host` → `Commit`), vocabulary, `RuneApp.run`, services, the `effect-rune` CLI |
| `scripts/pack.mjs` | npm tarballs: the library and `@just-be/effect-rune-<platform>` |
| `scripts/smoke.mjs` | Installs the tarballs in a temp folder and runs todo-ts headless (CI, release) |
| `scripts/init-check.mjs` | Runs `effect-rune init` from the tarballs, then `npm install` and `npm run check` in the new app (CI) |
| `scripts/package-smoke.mjs` | Packages todo-ts (`effect-rune package`), installs it as a user would and runs it headless (CI) |
| `scripts/linux.sh` | Runs a command in the Linux Docker image (`scripts/linux.Dockerfile`) |

## Examples

| Path | What |
| --- | --- |
| `examples/counter` | The first demo and its headless tests |
| `examples/counter-ios` | The counter as an iOS app: `staticlib` crate + Xcode project (`ios/`) with an XCUITest |
| `examples/presets` | App registrations (leaf + container), Kit token styles; lifetime, failure and host stream fixtures |
| `examples/form` | Controlled text fields, validation, focus and scroll requests |
| `examples/composer` | A chat composer: `kit.textArea`, @-mention completion in a caret popover, image and file paste, ⌘↩ to send |
| `examples/app-shell` | Kit breadth: split view, rich rows in a `virtualList`, tabs, checkbox, settings sheet with segmented, select and a secure field |
| `examples/feed` | Host functions (fetch) and a host stream (live stories), `virtualList`, Kit list, enter/exit motion, `Live` values |
| `examples/markdown` | `kit.markdown` (links, code copy, inline diagrams), `kit.mermaid`, `kit.image`; links routed by the model; a 500-message `virtualList`; ⌘F find and comments on selected text |
| `examples/notes` | TS only, run by the runner: a Markdown notes app. `splitView` with a `listRow` sidebar and a comments inspector, `textArea` editor beside a `markdown` preview (mermaid, images, links), ⌘F find, comments on selected text (selection and highlight popovers), menu bar, delete `sheet`, notes persisted with `RuneFiles` |
| `examples/todo-ts` | TS only, run by the runner: files service, motion, hot reload, app menus and shortcuts |

## iOS

```sh
rustup target add aarch64-apple-ios-sim && bun install
open examples/counter-ios/ios/Counter.xcodeproj    # choose a simulator, Run
```

Swift is only used for the view (`EffectRuneView`, a `CAMetalLayer`-backed `UIView`). The `effect/ui` app and its JS bundle are compiled into the Rust static library. CONTRIBUTING.md has the command-line build, the UI test and the details.

<img src="docs/screenshots/m6-counter-ios-after.png" alt="The counter on the iOS simulator after two taps on +1" width="300">

## License

[MIT](LICENSE) © 2026 Justin Bennett
