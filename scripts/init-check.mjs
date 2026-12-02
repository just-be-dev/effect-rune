#!/usr/bin/env node
// @ts-check
// The `effect-rune init` check: a new app, made the way a user makes one, must install and
// type-check. 0.1.0 shipped a template whose `npm run check` failed (`RuneApp.run(App)` without
// props, and library sources using globals the template's `lib: ["es2022"]` lacks); this keeps
// that from happening again.
//
// usage: node scripts/init-check.mjs [--tarballs dist/npm] [--keep]
//
// Installs the packed `@just-be/effect-rune` and this machine's runner package into an empty
// folder, runs `npx effect-rune init app` from there, points the new app's dependency at the same
// tarballs (the version is not on the registry yet), then `npm install` and `npm run check` in
// it, and `effect-rune --version` (the runner is found and matches). Needs the network for
// `effect`, `@effect/ui` and `typescript`.
import { spawnSync } from "node:child_process"
import * as fs from "node:fs"
import * as os from "node:os"
import * as path from "node:path"
import { fileURLToPath } from "node:url"
import { hostPlatform } from "../packages/effect-rune/cli/platform.js"

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")
const libJson = JSON.parse(fs.readFileSync(path.join(root, "packages", "effect-rune", "package.json"), "utf8"))
const version = libJson.version

const argv = process.argv.slice(2)
let tarballs = path.join(root, "dist", "npm")
let keep = false
for (let i = 0; i < argv.length; i++) {
  const a = argv[i]
  if (a === "--tarballs") tarballs = path.resolve(argv[++i] ?? "")
  else if (a === "--keep") keep = true
  else throw new Error(`unknown argument ${a}`)
}

const platform = hostPlatform()
const lib = path.join(tarballs, `just-be-effect-rune-${version}.tgz`)
const runner = path.join(tarballs, `just-be-effect-rune-${platform}-${version}.tgz`)
for (const t of [lib, runner]) if (!fs.existsSync(t)) throw new Error(`no tarball ${t}; run scripts/pack.mjs first`)

/** Runs a command (npm and npx are `.cmd` files on Windows, which need a shell). */
const sh = (/** @type {string} */ cmd, /** @type {string[]} */ args, /** @type {string} */ cwd) => {
  const win = process.platform === "win32"
  const quoted = win ? args.map(a => (/[\s&|<>^"]/.test(a) ? `"${a}"` : a)) : args
  process.stderr.write(`init-check: ${cmd} ${args.join(" ")}\n`)
  const r = spawnSync(cmd, quoted, { cwd, stdio: "inherit", shell: win })
  if (r.error) throw r.error
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} in ${cwd} exited with ${r.status}`)
}

const npmArgs = ["--no-audit", "--no-fund"]
const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "effect-rune-init-")))
try {
  // The CLI, installed from the tarballs as a user would install it.
  fs.writeFileSync(path.join(dir, "package.json"), "{\n  \"private\": true\n}\n")
  sh("npm", ["install", ...npmArgs, runner, lib], dir)
  sh("npx", ["--no-install", "effect-rune", "init", "app"], dir)

  // The new app, depending on the packed library (and runner) instead of the registry's.
  const app = path.join(dir, "app")
  const pkgFile = path.join(app, "package.json")
  const pkg = JSON.parse(fs.readFileSync(pkgFile, "utf8"))
  const wanted = pkg.dependencies?.["@just-be/effect-rune"]
  if (wanted !== `^${version}`) throw new Error(`init wrote @just-be/effect-rune ${JSON.stringify(wanted)}, want ^${version}`)
  pkg.dependencies["@just-be/effect-rune"] = `file:${lib}`
  pkg.dependencies[`@just-be/effect-rune-${platform}`] = `file:${runner}`
  // The library's optionalDependencies name this version of every runner package; until it is
  // published those are not on the registry, so point them at the tarball (this platform) and
  // let npm skip the rest.
  pkg.overrides = { [`@just-be/effect-rune-${platform}`]: `file:${runner}` }
  fs.writeFileSync(pkgFile, `${JSON.stringify(pkg, null, 2)}\n`)

  sh("npm", ["install", ...npmArgs], app)
  sh("npm", ["run", "check"], app)
  sh("npx", ["--no-install", "effect-rune", "--version"], app)
  process.stdout.write(`init-check: ok on ${platform}: effect-rune init, npm install, npm run check\n`)
} finally {
  if (keep) process.stderr.write(`init-check: kept ${dir}\n`)
  else fs.rmSync(dir, { recursive: true, force: true })
}
