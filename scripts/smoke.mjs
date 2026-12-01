#!/usr/bin/env node
// @ts-check
// The install smoke test (docs/DESIGN.md, "M5 as built"): installs the packed tarballs into an
// empty folder the way a user would, then runs `examples/todo-ts` with
// `npx effect-rune run main.ts` headless under a Rune `--script` that adds three todos and ticks
// one, and checks the element tree Rune writes (`--tree`) for the result.
//
// usage: node scripts/smoke.mjs [--tarballs dist/npm] [--snap out.png] [--keep]
//
// It installs `@just-be/effect-rune` and this machine's platform package from --tarballs, plus
// `effect` and `@effect/ui` from the registry (so it needs the network). Data folders go under
// the temp folder (RUNE_DIRS_ROOT), so it never touches the user's todos.
import { spawnSync } from "node:child_process"
import * as fs from "node:fs"
import * as os from "node:os"
import * as path from "node:path"
import { fileURLToPath } from "node:url"
import { hostPlatform } from "../packages/effect-rune/cli/platform.js"

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")
const libJson = JSON.parse(fs.readFileSync(path.join(root, "packages", "effect-rune", "package.json"), "utf8"))
const appJson = JSON.parse(fs.readFileSync(path.join(root, "examples", "todo-ts", "package.json"), "utf8"))
const version = libJson.version

const argv = process.argv.slice(2)
let tarballs = path.join(root, "dist", "npm")
/** @type {string | undefined} */
let snap
let keep = false
for (let i = 0; i < argv.length; i++) {
  const a = argv[i]
  if (a === "--tarballs") tarballs = path.resolve(argv[++i] ?? "")
  else if (a === "--snap") snap = path.resolve(argv[++i] ?? "")
  else if (a === "--keep") keep = true
  else throw new Error(`unknown argument ${a}`)
}

const platform = hostPlatform()
const lib = path.join(tarballs, `just-be-effect-rune-${version}.tgz`)
const runner = path.join(tarballs, `just-be-effect-rune-${platform}-${version}.tgz`)
for (const t of [lib, runner]) if (!fs.existsSync(t)) throw new Error(`no tarball ${t}; run scripts/pack.mjs first`)

/** Runs a command (npm and npx are `.cmd` files on Windows, which need a shell). */
const sh = (/** @type {string} */ cmd, /** @type {string[]} */ args, /** @type {string} */ cwd, env = {}) => {
  const win = process.platform === "win32"
  const quoted = win ? args.map(a => (/[\s&|<>^"]/.test(a) ? `"${a}"` : a)) : args
  process.stderr.write(`smoke: ${cmd} ${args.join(" ")}\n`)
  const r = spawnSync(cmd, quoted, { cwd, stdio: "inherit", shell: win, env: { ...process.env, ...env } })
  if (r.error) throw r.error
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} exited with ${r.status}`)
}

const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "effect-rune-smoke-")))
try {
  // The app: todo-ts's sources and window options, depending on the packed library.
  fs.writeFileSync(path.join(dir, "package.json"), `${JSON.stringify({
    name: "smoke",
    private: true,
    type: "module",
    effectRune: appJson.effectRune
  }, null, 2)}\n`)
  for (const f of ["main.ts", "app.ts"]) fs.copyFileSync(path.join(root, "examples", "todo-ts", f), path.join(dir, f))
  sh("npm", [
    "install",
    "--no-audit",
    "--no-fund",
    runner,
    lib,
    `effect@${libJson.devDependencies.effect}`,
    libJson.devDependencies["@effect/ui"]
  ], dir)
  if (!fs.existsSync(path.join(dir, "node_modules", "@just-be", `effect-rune-${platform}`))) {
    throw new Error(`npm did not install @just-be/effect-rune-${platform}`)
  }

  // Add three todos, tick the second. Times are virtual seconds; --realtime keeps the frames in
  // step with the JS thread, whose commits land in wall-clock time.
  const script = path.join(dir, "script.json")
  fs.writeFileSync(script, JSON.stringify([
    { t: 0.8, type: "click", key: "draft" },
    { t: 0.9, type: "type", text: "Pin the Rune revision", every: 0.01 },
    { t: 1.3, type: "key", name: "Enter" },
    { t: 1.6, type: "type", text: "Ship the runner to npm", every: 0.01 },
    { t: 2.0, type: "key", name: "Enter" },
    { t: 2.3, type: "type", text: "Write the M5 plan", every: 0.01 },
    { t: 2.7, type: "key", name: "Enter" },
    { t: 3.1, type: "click", key: "done-2", wait: 1.5 }
  ]))
  const tree = path.join(dir, "tree.json")
  sh("npx", [
    "--no-install",
    "effect-rune",
    "run",
    "main.ts",
    "--",
    "--script",
    script,
    "--realtime",
    "--tree",
    tree,
    ...(snap === undefined ? [] : ["--snap", snap])
  ], dir, { RUNE_DIRS_ROOT: path.join(dir, "dirs") })

  /** Every string in the tree, wherever Rune put it. */
  const strings = new Set()
  const walk = (/** @type {unknown} */ v) => {
    if (typeof v === "string") strings.add(v)
    else if (Array.isArray(v)) v.forEach(walk)
    else if (v !== null && typeof v === "object") Object.values(v).forEach(walk)
  }
  walk(JSON.parse(fs.readFileSync(tree, "utf8")))
  const want = [
    "Pin the Rune revision",
    "Ship the runner to npm",
    "Write the M5 plan",
    "2 items left",
    "Clear done (1)"
  ]
  const missing = want.filter(w => !strings.has(w))
  if (missing.length > 0) {
    throw new Error(`the tree lacks ${JSON.stringify(missing)}; see ${tree}${keep ? "" : " (rerun with --keep)"}`)
  }
  // The todos file the app persisted through RuneFiles, in the data folder.
  const saved = fs.readdirSync(path.join(dir, "dirs"), { recursive: true }).map(String)
    .filter(f => f.endsWith("todos.json"))
  if (saved.length !== 1) throw new Error(`expected one todos.json under ${path.join(dir, "dirs")}, found ${saved.length}`)
  const todos = JSON.parse(fs.readFileSync(path.join(dir, "dirs", /** @type {string} */ (saved[0])), "utf8"))
  process.stdout.write(`smoke: ok on ${platform}: ${want.join(" | ")}; todos.json ${JSON.stringify(todos)}\n`)
} finally {
  if (keep) process.stderr.write(`smoke: kept ${dir}\n`)
  else fs.rmSync(dir, { recursive: true, force: true })
}
