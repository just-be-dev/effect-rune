# effect-rune

Render Effect UI components in native Rust apps with [Rune](https://github.com/anomalyco/rune). The Rune counterpart of [effect-swiftui](https://github.com/tanvesh01/effect-swiftui).

Status: M4 (the macOS runner): TS-only apps run with `npx effect-rune run app.ts`, no Rust
needed, with `--watch` hot reload and standard services (HTTP, preferences, files, shell,
clipboard, dialogs). The macOS library (M1–M3) is complete. See [docs/DESIGN.md](docs/DESIGN.md)
for the design and plan, and [CONTRIBUTING.md](CONTRIBUTING.md) for setup and checks.

![The todo-ts example, after a hot reload kept its Model](docs/screenshots/m4-todo-hot-reload.png)

## TS only: the runner

```sh
npx @just-be/effect-rune init my-app   # app.ts, main.ts, package.json, tsconfig.json
cd my-app && npm install
npx effect-rune run main.ts            # bundle with esbuild, open a window
npx effect-rune run main.ts --watch    # rebuild on save; Models are kept where they can be
```

Not on npm yet: build the tarballs with `node scripts/pack.mjs` (after
`cargo build --release -p effect-rune-runner --features tooling`) and install
`dist/npm/just-be-effect-rune-0.1.0.tgz` plus the platform tarball. Window options come from
`"effectRune": { "title", "size", "minSize", "resizable", "theme", "appId" }` in `package.json`
(or `--title`, `--size 520x640`, ...). Services are Effects from `@just-be/effect-rune`:
`RuneHttp`, `RunePrefs` (and a `KeyValueStore` layer), `RuneFiles`, `RuneShell`,
`RuneClipboard`. An app that needs its own Rust view or host function adds a custom runner with
`npx effect-rune init --rust` (`effectRune.runner` points `run` at the crate).

```sh
# in this repo, against the locally built runner:
cargo build -p effect-rune-runner && cd examples/todo-ts && bun run dev
```

## Rust apps: the library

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
| `crates/effect-rune-runner` | `Runner` builder, standard services, the prebuilt `effect-rune-runner` binary |
| `crates/effect-rune-build` | `build.rs` helper that bundles an app's TS |
| `packages/effect-rune` | npm `@just-be/effect-rune`: adapter (`Host` → `Commit`), vocabulary, `RuneApp.run`, services, the `effect-rune` CLI |
| `examples/counter` | The M1 demo and its headless tests |
| `examples/presets` | App registrations (leaf + container), Kit token styles; lifetime and failure fixtures |
| `examples/form` | Controlled text fields, validation, focus and scroll requests |
| `examples/feed` | Host functions (fetch, poll), `virtualList`, Kit list, enter/exit motion, `Live` values |
| `examples/todo-ts` | TS only, run by the runner: files service, motion, hot reload |
| `scripts/pack.mjs` | npm tarballs: the library and `@just-be/effect-rune-<os>-<cpu>` |
