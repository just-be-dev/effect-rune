// @ts-check
// `effect-rune init [dir] [--rust]`: a new TS app, and with `--rust` a custom runner crate in
// `runner/` that `effect-rune run` builds (docs/DESIGN.md section 6.2).
import * as fs from "node:fs"
import * as path from "node:path"

/** The `@effect/ui` build this package is tested against (pkg.pr.new until it publishes). */
const EFFECT_UI = "https://pkg.pr.new/Effect-TS/ui/@effect/ui@82a1750"
/** The repo the runner crate comes from, for `--rust`. */
const REPO = "https://github.com/just-be-dev/effect-rune"

const appTs = `/** A counter: Model, Messages, update and a view of Rune tags and Kit controls. */
import * as UiSchema from "@effect/ui/UiSchema"
import { component } from "@just-be/effect-rune"
import * as Schema from "effect/Schema"

const Message = UiSchema.TaggedEnum({ Increment: {}, Reset: {} })

export const App = component({
  name: "App",
  model: Schema.Struct({ count: Schema.Number }),
  message: Message
}).make({
  init: () => ({ count: 0 }),
  update: {
    Increment: ({ model }) => ({ count: model.count + 1 }),
    Reset: () => ({ count: 0 })
  },
  view: (h, model) =>
    h.col.style({ w: "full", h: "full", gap: 16, align: "center", justify: "center" }).children(
      h.text.style({ size: 40, weight: "bold" }).children(String(model.count)),
      h.row.style({ gap: 8 }).children(
        h.kit.button.prop("label", "+1").prop("variant", "submit").on("press", Message.Increment()),
        h.kit.button.prop("label", "Reset").prop("variant", "ghost").on("press", Message.Reset())
      )
    )
})
`

const mainTs = `import { RuneApp } from "@just-be/effect-rune"
import { App } from "./app.ts"

RuneApp.run(App, {})
`

const tsconfig = {
  compilerOptions: {
    target: "es2022",
    module: "preserve",
    moduleResolution: "bundler",
    lib: ["es2022"],
    types: [],
    strict: true,
    exactOptionalPropertyTypes: true,
    skipLibCheck: true,
    allowImportingTsExtensions: true,
    verbatimModuleSyntax: true,
    noEmit: true
  },
  include: ["*.ts"]
}

/** @param {string} name @param {string} version */
const runnerCargo = (name, version) => `[package]
name = "${name}-runner"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
# The runner and Rune are git dependencies (neither is on crates.io yet). Keep the rev in step
# with @just-be/effect-rune ${version}.
effect-rune = { git = "${REPO}" }
# \`tooling\`: Rune's --snap/--tree/--script in release builds, as the prebuilt runner has.
effect-rune-runner = { git = "${REPO}", features = ["tooling"] }

# Rune patches these crates.io crates with its own copies, and a dependency's [patch] does not
# reach the workspace that depends on it, so every app that builds Rune repeats them.
[patch.crates-io]
${PATCHED.map(c => `${c} = { git = "https://github.com/anomalyco/rune", rev = "${RUNE_REV}" }`).join("\n")}

[profile.release]
lto = "thin"
strip = true
`

/** Rune's rev (the root Cargo.toml's) and the crates.io crates it patches. */
const RUNE_REV = "45e2375524e64ba4b45ea3f1800056c8a6774f91"
const PATCHED = [
  "wgpu-hal",
  "naga",
  "winit",
  "sctk-adwaita",
  "parley_engine",
  "accesskit_windows",
  "accesskit_atspi_common",
  "accesskit_macos"
]

const runnerMain = `//! A custom runner: the standard one plus what this app needs in Rust. \`effect-rune run\`
//! builds it (package.json's "effectRune.runner") and runs the app with it.
use effect_rune::Registry;
use effect_rune_runner::{Runner, RunnerState};

/// The native views the app may use: Kit and the layout tags, then your registrations.
fn registry() -> Registry<RunnerState> {
    Registry::kit()
}

fn main() {
    Runner::from_args()
        .registry(registry)
        .host_functions(|h| {
            h.add_blocking("hostname", |(): ()| {
                std::process::Command::new("hostname")
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                    .map_err(|e| e.to_string())
            })
        })
        .run();
}
`

const toolchain = `[toolchain]
# Rune's pinned toolchain.
channel = "1.99.1"
`

/** `p` relative to the working directory when it is inside it, else absolute. */
const shown = (/** @type {string} */ p) => {
  const r = path.relative(process.cwd(), p)
  return r.startsWith("..") || path.isAbsolute(r) ? p : r
}

/**
 * Writes the app into `dir`, leaving files that exist alone.
 * @param {string} dir
 * @param {{ rust: boolean, version: string }} options
 */
export const init = (dir, options) => {
  const root = path.resolve(dir)
  const name = path.basename(root).toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/^-+|-+$/g, "") || "app"
  /** @type {Record<string, unknown>} */
  const effectRune = { title: name, size: [640, 480] }
  if (options.rust) effectRune.runner = "runner"
  const packageJson = {
    name,
    private: true,
    type: "module",
    scripts: {
      start: "effect-rune run main.ts",
      dev: "effect-rune run main.ts --watch",
      check: "tsc --noEmit -p ."
    },
    effectRune,
    dependencies: {
      "@effect/ui": EFFECT_UI,
      "@just-be/effect-rune": `^${options.version}`,
      effect: "^4.1.7"
    },
    devDependencies: { typescript: "^5.9.0" }
  }
  /** @type {Array<[string, string]>} */
  const files = [
    ["package.json", `${JSON.stringify(packageJson, null, 2)}\n`],
    ["tsconfig.json", `${JSON.stringify(tsconfig, null, 2)}\n`],
    ["app.ts", appTs],
    ["main.ts", mainTs],
    [".gitignore", "node_modules/\nrunner/target/\n"]
  ]
  if (options.rust) {
    files.push(
      ["runner/Cargo.toml", runnerCargo(name, options.version)],
      ["runner/src/main.rs", runnerMain],
      ["runner/rust-toolchain.toml", toolchain]
    )
  }
  for (const [file, content] of files) {
    const p = path.join(root, file)
    if (fs.existsSync(p)) {
      process.stderr.write(`effect-rune: kept ${path.relative(process.cwd(), p)} (exists)\n`)
      continue
    }
    fs.mkdirSync(path.dirname(p), { recursive: true })
    fs.writeFileSync(p, content)
    process.stdout.write(`created ${shown(p)}\n`)
  }
  process.stdout.write(`\nnext: cd ${shown(root) || "."} && npm install && npx effect-rune run main.ts\n`)
}
