#!/usr/bin/env node
// @ts-check
// The package smoke test (docs/DESIGN.md, "M7 as built"): packages `examples/todo-ts` with
// `effect-rune package`, installs the result the way a user would (unzips the `.app`, runs
// `msiexec`, or marks the AppImage executable), then starts the installed app headless with a Rune
// `--script` that adds three todos and ticks one, and checks the element tree and the saved file.
// On Windows it uninstalls the MSI afterwards and checks the files went.
//
// usage: node scripts/package-smoke.mjs --runner <binary> [--out dir] [--snap out.png] [--keep]
//        node scripts/package-smoke.mjs --package <file> [--snap out.png] [--keep]
//
// --out keeps the package there (CI uploads it); by default it goes in the temp folder.
// --package skips the build and installs a package built elsewhere: CI's `installed` jobs do
// that on a fresh VM with no Rust, Bun or repo dependencies (only this script and Node).
//
// The runner must have Rune's tooling (`--script`, `--tree`): a debug build, or a release build
// with `--features tooling`. Data folders go under the temp folder (RUNE_DIRS_ROOT).
import { spawnSync } from "node:child_process"
import * as fs from "node:fs"
import * as os from "node:os"
import * as path from "node:path"
import { fileURLToPath } from "node:url"
import { check, WANT, writeScript } from "./todo-check.mjs"

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")
const appDir = path.join(root, "examples", "todo-ts")
const appJson = JSON.parse(fs.readFileSync(path.join(appDir, "package.json"), "utf8"))
const name = appJson.effectRune.title
const id = appJson.effectRune.appId
const slug = name.toLowerCase()

const argv = process.argv.slice(2)
/** @type {string | undefined} */
let runner
/** @type {string | undefined} */
let snap
/** @type {string | undefined} */
let outDir
/** @type {string | undefined} */
let prebuilt
let keep = false
for (let i = 0; i < argv.length; i++) {
  const a = argv[i]
  if (a === "--runner") runner = path.resolve(argv[++i] ?? "")
  else if (a === "--snap") snap = path.resolve(argv[++i] ?? "")
  else if (a === "--out") outDir = path.resolve(argv[++i] ?? "")
  else if (a === "--package") prebuilt = path.resolve(argv[++i] ?? "")
  else if (a === "--keep") keep = true
  else throw new Error(`unknown argument ${a}`)
}
if (prebuilt !== undefined) {
  if (!fs.existsSync(prebuilt)) throw new Error(`no package at ${prebuilt}`)
} else if (runner === undefined || !fs.existsSync(runner)) {
  throw new Error("--runner <binary> (a build with Rune's tooling) or --package <file> is required")
}

/**
 * Runs a command, failing on a non-zero exit; returns its stdout.
 * @param {string} cmd
 * @param {string[]} args
 * @param {{ cwd?: string, env?: Record<string, string>, capture?: boolean }} [o]
 */
const sh = (cmd, args, o = {}) => {
  process.stderr.write(`package-smoke: ${cmd} ${args.join(" ")}\n`)
  const r = spawnSync(cmd, args, {
    cwd: o.cwd,
    stdio: ["ignore", o.capture ? "pipe" : "inherit", "inherit"],
    encoding: "utf8",
    env: { ...process.env, ...o.env }
  })
  if (r.error) throw r.error
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} exited with ${r.status}`)
  return r.stdout ?? ""
}

const sizeMb = (/** @type {string} */ p) => `${(fs.statSync(p).size / 1024 / 1024).toFixed(1)} MB`

/**
 * Packages todo-ts into `dist` with `runner`; returns the file.
 * @param {string} dist
 * @param {string} runner
 */
const build = (dist, runner) => {
  const out = sh(process.execPath, [
    path.join(root, "packages", "effect-rune", "cli", "main.js"),
    "package",
    path.join(appDir, "main.ts"),
    "--out",
    dist,
    "--runner",
    runner
  ], { capture: true }).trim()
  const file = out.replace(/ \([\d.]+ MB\)$/, "")
  if (!fs.existsSync(file)) throw new Error(`package printed ${JSON.stringify(out)}, which is not a file`)
  process.stderr.write(`package-smoke: built ${file} (${sizeMb(file)})\n`)
  return file
}

/**
 * The DLLs a PE32+ executable imports (its import directory), lower case.
 * @param {string} file
 */
const peImports = file => {
  const b = fs.readFileSync(file)
  const pe = b.readUInt32LE(0x3c)
  if (b.readUInt32LE(pe) !== 0x4550) throw new Error(`${file} is not a PE file`)
  const sections = b.readUInt16LE(pe + 6)
  const optSize = b.readUInt16LE(pe + 20)
  const opt = pe + 24
  if (b.readUInt16LE(opt) !== 0x20b) throw new Error(`${file} is not PE32+`)
  const table = opt + optSize
  /** File offset of a relative virtual address. */
  const at = (/** @type {number} */ rva) => {
    for (let i = 0; i < sections; i++) {
      const s = table + i * 40
      const va = b.readUInt32LE(s + 12)
      const size = Math.max(b.readUInt32LE(s + 8), b.readUInt32LE(s + 16))
      if (rva >= va && rva < va + size) return rva - va + b.readUInt32LE(s + 20)
    }
    throw new Error(`RVA ${rva} is in no section of ${file}`)
  }
  const importRva = b.readUInt32LE(opt + 112 + 8)
  /** @type {string[]} */
  const dlls = []
  if (importRva === 0) return dlls
  for (let d = at(importRva); ; d += 20) {
    const nameRva = b.readUInt32LE(d + 12)
    if (nameRva === 0) break
    const n = at(nameRva)
    dlls.push(b.toString("latin1", n, b.indexOf(0, n)).toLowerCase())
  }
  return dlls
}

/** Total size of a folder. */
const duMb = (/** @type {string} */ dir) => {
  let n = 0
  for (const f of fs.readdirSync(dir, { recursive: true, withFileTypes: true })) {
    if (f.isFile()) n += fs.statSync(path.join(f.parentPath, f.name)).size
  }
  return `${(n / 1024 / 1024).toFixed(1)} MB`
}

const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "effect-rune-package-smoke-")))
/** @type {(() => void) | undefined} */
let uninstall
try {
  const file = prebuilt ?? build(outDir ?? path.join(dir, "dist"), /** @type {string} */ (runner))

  /** The installed executable, and what to report about the install. */
  let exe
  /** @type {Record<string, string>} */
  const env = { RUNE_DIRS_ROOT: path.join(dir, "dirs") }
  let installed = ""
  if (process.platform === "darwin") {
    const apps = path.join(dir, "Applications")
    sh("ditto", ["-x", "-k", file, apps])
    const app = path.join(apps, `${name}.app`)
    sh("codesign", ["--verify", "--strict", "--verbose=2", app])
    const bundleId = sh("plutil", ["-extract", "CFBundleIdentifier", "raw", path.join(app, "Contents", "Info.plist")], { capture: true }).trim()
    if (bundleId !== id) throw new Error(`CFBundleIdentifier is ${bundleId}, not ${id}`)
    exe = path.join(app, "Contents", "MacOS", slug)
    installed = `${app} (${duMb(app)})`
  } else if (process.platform === "win32") {
    const log = path.join(dir, "install.log")
    sh("msiexec", ["/i", file, "/qn", "/l*v", log])
    const folder = path.join(/** @type {string} */ (process.env.LOCALAPPDATA), "Programs", name)
    const shortcut = path.join(/** @type {string} */ (process.env.APPDATA), "Microsoft", "Windows", "Start Menu", "Programs", `${name}.lnk`)
    uninstall = () => {
      sh("msiexec", ["/x", file, "/qn", "/l*v", path.join(dir, "uninstall.log")])
      if (fs.existsSync(folder)) throw new Error(`the uninstall left ${folder}`)
      if (fs.existsSync(shortcut)) throw new Error(`the uninstall left ${shortcut}`)
    }
    if (!fs.existsSync(shortcut)) throw new Error(`the install made no Start menu shortcut at ${shortcut}`)
    exe = path.join(folder, `${slug}.exe`)
    // Hosted runners have the Visual C++ Redistributable; a clean machine may not. The runner
    // links the CRT statically (.cargo/config.toml), so it must not import it.
    const imports = peImports(exe)
    const crt = imports.filter(d => /^(vcruntime|msvcp|ucrtbase|api-ms-win-crt-)/.test(d))
    if (crt.length > 0) throw new Error(`${exe} imports the C runtime (${crt.join(", ")}); link it statically`)
    process.stderr.write(`package-smoke: ${slug}.exe imports ${imports.join(", ")}\n`)
    installed = `${folder} (${duMb(folder)})`
  } else {
    fs.chmodSync(file, 0o755)
    exe = file
    // CI runners have no FUSE to mount the image; the runtime extracts it instead.
    env.APPIMAGE_EXTRACT_AND_RUN = "1"
    installed = file
  }
  if (!fs.existsSync(exe)) throw new Error(`no executable at ${exe}`)

  const script = writeScript(dir)
  const tree = path.join(dir, "tree.json")
  sh(exe, [
    "--",
    "--script",
    script,
    "--realtime",
    "--tree",
    tree,
    ...(snap === undefined ? [] : ["--snap", snap])
  ], { cwd: dir, env })
  const todos = check(tree, path.join(dir, "dirs"))
  if (uninstall !== undefined) {
    const u = uninstall
    uninstall = undefined
    u()
  }
  process.stdout.write(
    `package-smoke: ok on ${process.platform}: ${path.basename(file)} ${sizeMb(file)}, installed ${installed}; ` +
      `${WANT.join(" | ")}; todos.json ${JSON.stringify(todos)}\n`
  )
} finally {
  try {
    uninstall?.()
  } catch (e) {
    process.stderr.write(`package-smoke: ${e instanceof Error ? e.message : e}\n`)
  }
  if (keep) process.stderr.write(`package-smoke: kept ${dir}\n`)
  else fs.rmSync(dir, { recursive: true, force: true })
}
