#!/usr/bin/env node
// @ts-check
// Builds the npm tarballs (docs/DESIGN.md section 6.2, "M4 as built"):
//
//   @just-be/effect-rune                 the library, the `effect-rune` CLI, and
//                                        optionalDependencies on the platform packages
//   @just-be/effect-rune-<platform>      the prebuilt `effect-rune-runner` for one platform
//
// usage: node scripts/pack.mjs [--runner <binary> --platform <platform>]... [--out dist/npm]
//        node scripts/pack.mjs --library-only
//
// <platform> is a name from packages/effect-rune/cli/platform.js (darwin-arm64, darwin-x64,
// linux-x64-gnu, linux-arm64-gnu, win32-x64-msvc). With no --runner, it packs this machine's
// `target/release/effect-rune-runner[.exe]`. A runner is checked with `--version` when it can
// run here (its platform is this machine's, or darwin-x64 under Rosetta). It never publishes;
// `npm publish dist/npm/*.tgz` does (the release workflow, by hand). See "M5 as built".
import { execFileSync } from "node:child_process"
import * as fs from "node:fs"
import * as path from "node:path"
import { fileURLToPath } from "node:url"
import { hostPlatform, PLATFORMS } from "../packages/effect-rune/cli/platform.js"

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")
const lib = path.join(root, "packages", "effect-rune")
const libJson = JSON.parse(fs.readFileSync(path.join(lib, "package.json"), "utf8"))
const version = libJson.version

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
  const exe = process.platform === "win32" ? ".exe" : ""
  runners.push({ binary: path.join(root, "target", "release", `effect-rune-runner${exe}`), platform: "" })
}
const names = PLATFORMS.map(p => p.name)
for (const r of runners) {
  if (r.platform === "") r.platform = hostPlatform()
  if (!names.includes(r.platform)) throw new Error(`no platform package for ${r.platform} (${names.join(", ")})`)
  if (!fs.existsSync(r.binary)) {
    throw new Error(`no runner at ${r.binary}; build it: cargo build --release -p effect-rune-runner --features tooling`)
  }
}

fs.mkdirSync(out, { recursive: true })
const stage = fs.mkdtempSync(path.join(out, ".stage-"))

/** `npm pack` of `dir` into `out`; returns the tarball's path. */
const pack = (/** @type {string} */ dir) => {
  // npm is npm.cmd on Windows, which only a shell runs.
  const name = execFileSync("npm", ["pack", "--silent", "--pack-destination", out], {
    cwd: dir,
    encoding: "utf8",
    shell: process.platform === "win32"
  })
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
    const p = /** @type {import("../packages/effect-rune/cli/platform.js").Platform} */ (
      PLATFORMS.find(p => p.name === r.platform)
    )
    const dir = path.join(stage, r.platform)
    fs.mkdirSync(path.join(dir, "bin"), { recursive: true })
    const bin = path.join(dir, "bin", `effect-rune-runner${p.exe}`)
    fs.copyFileSync(r.binary, bin)
    fs.chmodSync(bin, 0o755)
    copy(path.join(root, "LICENSE"), path.join(dir, "LICENSE"))
    // Runs here: this machine's platform, or the other macOS architecture (Rosetta).
    if (p.name === hostPlatform() || (p.os === "darwin" && process.platform === "darwin")) {
      const v = execFileSync(bin, ["--version"], { encoding: "utf8" }).trim()
      if (!v.startsWith(`effect-rune-runner ${version} `)) {
        throw new Error(`${r.binary} says ${JSON.stringify(v)}; want version ${version} (Cargo.toml and package.json agree)`)
      }
    } else {
      process.stderr.write(`pack: not running ${r.platform}'s runner here; its version is not checked\n`)
    }
    fs.writeFileSync(path.join(dir, "package.json"), `${JSON.stringify({
      name: `@just-be/effect-rune-${r.platform}`,
      version,
      description: `The prebuilt effect-rune runner for ${r.platform}.`,
      license: libJson.license,
      // npm provenance and trusted publishing match this against the publishing repository.
      repository: libJson.repository,
      os: [p.os],
      cpu: [p.cpu],
      ...(p.libc === undefined ? {} : { libc: [p.libc] }),
      files: ["bin", "LICENSE"],
      preferUnplugged: true
    }, null, 2)}\n`)
    made.push(pack(dir))
  }

  const dir = path.join(stage, "effect-rune")
  fs.mkdirSync(dir)
  for (const f of ["src", "cli"]) copy(path.join(lib, f), path.join(dir, f))
  const readme = path.join(lib, "README.md")
  copy(fs.existsSync(readme) ? readme : path.join(root, "README.md"), path.join(dir, "README.md"))
  copy(path.join(root, "LICENSE"), path.join(dir, "LICENSE"))
  const { devDependencies: _dev, scripts: _scripts, ...rest } = libJson
  fs.writeFileSync(path.join(dir, "package.json"), `${JSON.stringify({
    ...rest,
    files: ["src", "cli", "README.md", "LICENSE"],
    optionalDependencies: Object.fromEntries(PLATFORMS.map(p => [`@just-be/effect-rune-${p.name}`, version]))
  }, null, 2)}\n`)
  made.push(pack(dir))
} finally {
  fs.rmSync(stage, { recursive: true, force: true })
}
for (const m of made) process.stdout.write(`${path.relative(process.cwd(), m)}\n`)
