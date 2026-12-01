#!/usr/bin/env node
// @ts-check
// Builds the npm tarballs (docs/DESIGN.md section 6.2, "M4 as built"):
//
//   @just-be/effect-rune                 the library, the `effect-rune` CLI, and
//                                        optionalDependencies on the platform packages
//   @just-be/effect-rune-<os>-<cpu>      the prebuilt `effect-rune-runner` for one platform
//
// usage: node scripts/pack.mjs [--runner <binary> --platform <os>-<cpu>]... [--out dist/npm]
//        node scripts/pack.mjs --library-only
//
// With no --runner, it packs the host's `target/release/effect-rune-runner`. It never publishes;
// `npm publish dist/npm/*.tgz` does (the release workflow, by hand).
import { execFileSync } from "node:child_process"
import * as fs from "node:fs"
import * as path from "node:path"
import { fileURLToPath } from "node:url"

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")
const lib = path.join(root, "packages", "effect-rune")
const libJson = JSON.parse(fs.readFileSync(path.join(lib, "package.json"), "utf8"))
const version = libJson.version
/** The platforms the release workflow builds; each is an optional dependency. */
const PLATFORMS = ["darwin-arm64", "darwin-x64"]

const argv = process.argv.slice(2)
/** @type {Array<{ binary: string, platform: string }>} */
const runners = []
let out = path.join(root, "dist", "npm")
let libraryOnly = false
for (let i = 0; i < argv.length; i++) {
  const a = argv[i]
  if (a === "--runner") runners.push({ binary: path.resolve(argv[++i] ?? ""), platform: "" })
  else if (a === "--platform") {
    const last = runners.at(-1)
    if (last === undefined) throw new Error("--platform follows --runner")
    last.platform = argv[++i] ?? ""
  } else if (a === "--out") out = path.resolve(argv[++i] ?? "")
  else if (a === "--library-only") libraryOnly = true
  else throw new Error(`unknown argument ${a}`)
}
if (runners.length === 0 && !libraryOnly) {
  runners.push({ binary: path.join(root, "target", "release", "effect-rune-runner"), platform: "" })
}
for (const r of runners) {
  if (r.platform === "") r.platform = `${process.platform}-${process.arch}`
  if (!PLATFORMS.includes(r.platform)) throw new Error(`no platform package for ${r.platform} (${PLATFORMS.join(", ")})`)
  if (!fs.existsSync(r.binary)) {
    throw new Error(`no runner at ${r.binary}; build it: cargo build --release -p effect-rune-runner --features tooling`)
  }
}

fs.mkdirSync(out, { recursive: true })
const stage = fs.mkdtempSync(path.join(out, ".stage-"))

/** `npm pack` of `dir` into `out`; returns the tarball's path. */
const pack = (/** @type {string} */ dir) => {
  const name = execFileSync("npm", ["pack", "--silent", "--pack-destination", out], { cwd: dir, encoding: "utf8" })
    .trim()
    .split("\n")
    .at(-1)
  return path.join(out, /** @type {string} */ (name))
}

const copy = (/** @type {string} */ from, /** @type {string} */ to) => fs.cpSync(from, to, { recursive: true })

/** @type {string[]} */
const made = []
try {
  for (const r of runners) {
    const [os, cpu] = r.platform.split("-")
    const dir = path.join(stage, r.platform)
    fs.mkdirSync(path.join(dir, "bin"), { recursive: true })
    const bin = path.join(dir, "bin", "effect-rune-runner")
    fs.copyFileSync(r.binary, bin)
    fs.chmodSync(bin, 0o755)
    const v = execFileSync(bin, ["--version"], { encoding: "utf8" }).trim()
    if (!v.startsWith(`effect-rune-runner ${version} `)) {
      throw new Error(`${r.binary} says ${JSON.stringify(v)}; want version ${version} (Cargo.toml and package.json agree)`)
    }
    fs.writeFileSync(path.join(dir, "package.json"), `${JSON.stringify({
      name: `@just-be/effect-rune-${r.platform}`,
      version,
      description: `The prebuilt effect-rune runner for ${r.platform}.`,
      license: libJson.license,
      os: [os],
      cpu: [cpu],
      files: ["bin"],
      preferUnplugged: true
    }, null, 2)}\n`)
    made.push(pack(dir))
  }

  const dir = path.join(stage, "effect-rune")
  fs.mkdirSync(dir)
  for (const f of ["src", "cli"]) copy(path.join(lib, f), path.join(dir, f))
  const readme = path.join(lib, "README.md")
  copy(fs.existsSync(readme) ? readme : path.join(root, "README.md"), path.join(dir, "README.md"))
  const { devDependencies: _dev, scripts: _scripts, ...rest } = libJson
  fs.writeFileSync(path.join(dir, "package.json"), `${JSON.stringify({
    ...rest,
    files: ["src", "cli", "README.md"],
    optionalDependencies: Object.fromEntries(PLATFORMS.map(p => [`@just-be/effect-rune-${p}`, version]))
  }, null, 2)}\n`)
  made.push(pack(dir))
} finally {
  fs.rmSync(stage, { recursive: true, force: true })
}
for (const m of made) process.stdout.write(`${path.relative(process.cwd(), m)}\n`)
