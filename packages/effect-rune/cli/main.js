#!/usr/bin/env node
// @ts-check
// The `effect-rune` command (docs/DESIGN.md section 6.2): `run`, `bundle`, `package` and `init`.
// Plain JS so it runs under Node or Bun with no build step.
import { spawn, spawnSync } from "node:child_process"
import { createHash } from "node:crypto"
import * as fs from "node:fs"
import { createRequire } from "node:module"
import * as os from "node:os"
import * as path from "node:path"
import { fileURLToPath } from "node:url"
import { bundle, devBundle } from "./bundle.js"
import { init } from "./init.js"
import { chooseRunner } from "./runner.js"
import { appMeta, FORMATS, packageApp } from "./package.js"
import { hostPlatform, PLATFORMS, runnerExe } from "./platform.js"

const here = path.dirname(fileURLToPath(import.meta.url))
const pkg = JSON.parse(fs.readFileSync(path.join(here, "..", "package.json"), "utf8"))
const require = createRequire(import.meta.url)

const USAGE = `usage: effect-rune <command>

  run <app.ts> [options] [-- <rune flags>]   bundle the app and open it in a window
      --watch                rebuild on save and reload the window (Models kept where they can)
      --prod                 production conditions, minified (no hot reload)
      --live                 experimental: the app may edit, type-check and reload its own
                             source from inside the window (LiveCode); checker: EFFECT_RUNE_CHECKER
                             (e.g. "tsrs --noEmit -p ."), else the app's TypeScript (tsgo in 7)
      --title <text>         window title       } default: "effectRune" in the app's
      --size <w>x<h>         window size        } package.json, then the runner's
      --min-size <w>x<h>     smallest size      } defaults
      --resizable <bool>
      --theme <name>         system | light | dark
      --app-id <id>          names the app's config and data folders
      --runner <path>        a custom runner binary, or its Cargo crate folder
  bundle <app.ts> -o <out.js> [--dev] [--no-sourcemap]
                             the bundle alone (one IIFE, source map alongside)
  bundle <app.ts> --split <dir>
                             the dev bundle's two parts, vendor.js and app.js
  package <app.ts> [options]  the app as this platform's installable: a signed .app (and .zip)
                             on macOS, an .msi on Windows, an .AppImage on Linux
      --out <dir>            where it goes (default: dist/ next to package.json)
      --runner <path>        a custom runner binary, or its Cargo crate folder
      --sign <identity>      macOS codesign identity (default APPLE_SIGN_IDENTITY, else ad hoc)
      --notarize             macOS: notarize and staple (Developer ID + notary credentials)
                             name, appId, version, icon: "effectRune" in package.json
  init [dir] [--rust]        a new app; --rust adds a custom runner crate next to it
  --version                  the CLI's and the runner's versions`

/** Fails the command with `message` (exit 1, or 2 for usage errors). */
class Exit extends Error {
  /** @param {string} message @param {number} [code] */
  constructor(message, code = 1) {
    super(message)
    this.code = code
  }
}

/**
 * Splits `argv` into flags (`--x v`, `--x=v`, booleans in `bools`), positionals, and what comes
 * after `--`.
 * @param {string[]} argv
 * @param {Set<string>} bools
 */
const parseArgs = (argv, bools) => {
  /** @type {Record<string, string | true>} */
  const flags = {}
  /** @type {string[]} */
  const positional = []
  /** @type {string[]} */
  let rest = []
  for (let i = 0; i < argv.length; i++) {
    const a = /** @type {string} */ (argv[i])
    if (a === "--") {
      rest = argv.slice(i + 1)
      break
    }
    if (a.startsWith("-") && a !== "-") {
      const eq = a.indexOf("=")
      const name = (eq < 0 ? a : a.slice(0, eq)).replace(/^-+/, "")
      if (eq >= 0) flags[name] = a.slice(eq + 1)
      else if (bools.has(name)) flags[name] = true
      else {
        const v = argv[++i]
        if (v === undefined) throw new Exit(`${a} needs a value`, 2)
        flags[name] = v
      }
    } else positional.push(a)
  }
  return { flags, positional, rest }
}

/** The nearest `package.json` at or above `dir`, and its folder. */
const findPackage = (/** @type {string} */ dir) => {
  for (let d = path.resolve(dir); ; d = path.dirname(d)) {
    const file = path.join(d, "package.json")
    if (fs.existsSync(file)) return { dir: d, json: JSON.parse(fs.readFileSync(file, "utf8")) }
    if (path.dirname(d) === d) return undefined
  }
}

/** `[w, h]`, `{ width, height }` or `"WxH"` as the runner's `WxH`. */
const sizeArg = (/** @type {unknown} */ v, /** @type {string} */ what) => {
  if (typeof v === "string") return v
  if (Array.isArray(v) && v.length === 2) return `${v[0]}x${v[1]}`
  if (v !== null && typeof v === "object" && "width" in v && "height" in v) return `${v.width}x${v.height}`
  throw new Exit(`package.json: effectRune.${what} should be [width, height] or "WxH"`)
}

/**
 * The runner's window flags: `"effectRune"` from `package.json`, then the CLI's flags.
 * @param {Record<string, unknown>} config
 * @param {Record<string, string | true>} flags
 */
const windowArgs = (config, flags) => {
  /** @type {string[]} */
  const out = []
  /** @param {string} flag @param {unknown} v */
  const add = (flag, v) => {
    if (v !== undefined) out.push(`--${flag}=${v}`)
  }
  add("title", flags.title ?? config.title)
  add("size", flags.size ?? (config.size === undefined ? undefined : sizeArg(config.size, "size")))
  add("min-size", flags["min-size"] ?? (config.minSize === undefined ? undefined : sizeArg(config.minSize, "minSize")))
  add("resizable", flags.resizable ?? config.resizable)
  add("theme", flags.theme ?? config.theme)
  add("app-id", flags["app-id"] ?? config.appId)
  return out
}

/** The runner binary's platform package, as `optionalDependencies` names it. */
const platformPackage = () => `@just-be/effect-rune-${hostPlatform()}`

/**
 * Which runner binary to start, in this order: `--runner`, the `EFFECT_RUNE_RUNNER` environment
 * variable (an explicit override, so it beats the app's own setting), `"effectRune.runner"` in
 * package.json (a binary, or a crate folder built with cargo), the platform package, or (in this
 * repo) the workspace build.
 * @param {unknown} flag the `--runner` value
 * @param {unknown} config `"effectRune.runner"`
 * @param {string} root the app's folder
 * @returns {{ path: string, checkVersion: boolean }}
 */
const findRunner = (flag, config, root) => {
  const chosen = chooseRunner({ flag, env: process.env.EFFECT_RUNE_RUNNER, config }, { cwd: process.cwd(), root })
  if (chosen !== undefined) {
    const p = chosen.path
    if (fs.existsSync(path.join(p, "Cargo.toml"))) return { path: cargoBuild(p), checkVersion: false }
    if (!fs.existsSync(p)) throw new Exit(`no runner at ${p}`)
    return { path: p, checkVersion: false }
  }
  try {
    const dir = path.dirname(require.resolve(`${platformPackage()}/package.json`))
    return { path: path.join(dir, "bin", runnerExe()), checkVersion: true }
  } catch {}
  // A checkout of this repo: the newest of target/{release,debug}.
  const repo = path.resolve(here, "..", "..", "..")
  const built = ["release", "debug"]
    .map(p => path.join(repo, "target", p, runnerExe()))
    .filter(p => fs.existsSync(p))
    .sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)
  if (built[0] !== undefined) return { path: built[0], checkVersion: false }
  throw new Exit(
    `no effect-rune runner for ${hostPlatform()}: ${platformPackage()} is not installed. ` +
      `Prebuilt runners exist for ${PLATFORMS.map(p => p.name).join(", ")}; elsewhere build one ` +
      `(cargo build --release -p effect-rune-runner) and set EFFECT_RUNE_RUNNER to it.`
  )
}

/** Builds the custom runner crate in `dir` and returns its binary. */
const cargoBuild = (/** @type {string} */ dir) => {
  process.stderr.write(`effect-rune: building the runner in ${dir}\n`)
  // The crate's rust-toolchain.toml pins Rune's toolchain. Version managers (mise) put a shim
  // first on PATH that sets RUSTUP_TOOLCHAIN, which beats the file, so name the channel
  // explicitly: rustup's `+channel` wins over both.
  const toolchain = path.join(dir, "rust-toolchain.toml")
  const channel = fs.existsSync(toolchain)
    ? /^\s*channel\s*=\s*"([^"]+)"/m.exec(fs.readFileSync(toolchain, "utf8"))?.[1]
    : undefined
  const args = ["build", "--release", "--message-format=json-render-diagnostics"]
  const r = spawnSync("cargo", channel === undefined ? args : [`+${channel}`, ...args], {
    cwd: dir,
    stdio: ["ignore", "pipe", "inherit"],
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024
  })
  if (r.error) throw new Exit(`could not run cargo (${r.error.message}); install Rust (https://rustup.rs)`)
  if (r.status !== 0) throw new Exit(`cargo build failed in ${dir}`)
  /** @type {string | undefined} */
  let bin
  for (const line of r.stdout.split("\n")) {
    if (!line.startsWith("{")) continue
    const m = JSON.parse(line)
    if (m.reason === "compiler-artifact" && typeof m.executable === "string" &&
      path.resolve(path.dirname(m.manifest_path)) === path.resolve(dir)) bin = m.executable
  }
  if (bin === undefined) throw new Exit(`cargo built no binary in ${dir}`)
  return bin
}

/** `effect-rune-runner X protocol N` from the binary. */
const runnerVersion = (/** @type {string} */ bin) => {
  const r = spawnSync(bin, ["--version"], { encoding: "utf8" })
  if (r.error) throw new Exit(`could not start the runner ${bin}: ${r.error.message}`)
  const m = /effect-rune-runner (\S+) protocol (\d+)/.exec(r.stdout)
  if (m === null) throw new Exit(`${bin} is not an effect-rune runner (--version said ${JSON.stringify(r.stdout.trim())})`)
  return { version: /** @type {string} */ (m[1]), protocol: Number(m[2]) }
}

/** Where `run` writes its bundle: the app's `node_modules/.cache`, else the temp folder. */
const cacheDir = (/** @type {string} */ root, /** @type {string} */ entry) => {
  const id = createHash("sha256").update(path.resolve(entry)).digest("hex").slice(0, 12)
  const nm = path.join(root, "node_modules")
  const base = fs.existsSync(nm) ? path.join(nm, ".cache", "effect-rune") : path.join(os.tmpdir(), "effect-rune")
  return path.join(base, id)
}

/**
 * The type checker `--live` runs after each edit: `EFFECT_RUNE_CHECKER` split on spaces, else
 * the app's own TypeScript (`tsc` of TypeScript 7 is tsgo) through this JS runtime, so it runs
 * the same on every platform. Empty when there is neither: edits are not checked.
 * @param {string} root
 * @returns {string[]}
 */
const checker = root => {
  const env = process.env.EFFECT_RUNE_CHECKER?.trim()
  if (env) return env.split(/\s+/)
  try {
    // The package's `exports` hide `bin/`: find it from package.json's `bin`.
    const manifest = createRequire(path.join(root, "package.json")).resolve("typescript/package.json")
    const bin = JSON.parse(fs.readFileSync(manifest, "utf8")).bin
    const tsc = path.join(path.dirname(manifest), typeof bin === "string" ? bin : bin.tsc)
    return [process.execPath, tsc, "--noEmit", "--pretty", "false", "-p", root]
  } catch {
    process.stderr.write("effect-rune: no TypeScript in the app, so --live edits are not type-checked\n")
    return []
  }
}

/**
 * `--live`'s runner config: the source root, how to rebuild the parts the runner runs (this CLI's
 * `bundle --split` into the same folder), and the checker.
 * @param {string} entry @param {string} out @param {string} root
 */
const liveCode = (entry, out, root) => ({
  root,
  bundle: [process.execPath, path.join(here, "main.js"), "bundle", path.resolve(entry), "--split", out],
  check: checker(root)
})

/** @param {string[]} argv */
const run = async argv => {
  const { flags, positional, rest } = parseArgs(argv, new Set(["watch", "prod", "live"]))
  const entry = positional[0]
  if (entry === undefined || positional.length > 1) throw new Exit(`run takes one entry file\n\n${USAGE}`, 2)
  if (!fs.existsSync(entry)) throw new Exit(`no such file: ${entry}`)
  const app = findPackage(path.dirname(path.resolve(entry)))
  const root = app?.dir ?? path.dirname(path.resolve(entry))
  const config = /** @type {Record<string, unknown>} */ (app?.json?.effectRune ?? {})
  const watch = flags.watch === true
  if (watch && flags.prod === true) throw new Exit("--watch and --prod do not go together", 2)
  const live = flags.live === true
  if (live && (watch || flags.prod === true)) throw new Exit("--live goes without --watch and --prod", 2)

  const runner = findRunner(flags.runner, config.runner, root)
  if (runner.checkVersion) {
    const v = runnerVersion(runner.path)
    if (v.version !== pkg.version) {
      throw new Exit(
        `the runner is ${v.version} but @just-be/effect-rune is ${pkg.version}; reinstall so they match`
      )
    }
  }

  const out = cacheDir(root, entry)
  const started = performance.now()
  /** @type {(what: "reload" | "restart") => void} */
  let send = () => {}
  /** @type {string[]} */
  let parts
  /** @type {() => Promise<void>} */
  let dispose = async () => {}
  if (watch) {
    const b = await devBundle(entry, out, {
      root,
      watch: {
        onChange: what => {
          process.stderr.write(`effect-rune: rebuilt, ${what === "reload" ? "reloading" : "restarting"}\n`)
          send(what)
        },
        onError: message => process.stderr.write(`effect-rune: the rebuild failed\n${message}\n`)
      }
    })
    parts = b.parts
    dispose = b.dispose
  } else if (live) {
    // The runner rebuilds these two parts itself, with this CLI, after each edit.
    const b = await devBundle(entry, out, { root })
    await b.dispose()
    parts = b.parts
  } else {
    parts = await bundle(entry, path.join(out, "app.js"), { dev: flags.prod !== true })
  }
  if (process.env.EFFECT_RUNE_DEBUG) {
    process.stderr.write(`effect-rune: bundled in ${Math.round(performance.now() - started)} ms: ${parts.join(" ")}\n`)
  }

  const args = [...windowArgs(config, flags), ...(watch ? ["--watch"] : []), ...parts]
  if (live) args.unshift("--live-code", JSON.stringify(liveCode(entry, out, root)))
  if (rest.length > 0) args.push("--", ...rest)
  const child = spawn(runner.path, args, { stdio: [watch ? "pipe" : "ignore", "inherit", "inherit"] })
  send = what => child.stdin?.write(`${what}\n`)
  for (const sig of /** @type {const} */ (["SIGINT", "SIGTERM"])) {
    process.on(sig, () => child.kill(sig))
  }
  const code = await new Promise(resolve => {
    child.on("error", e => {
      process.stderr.write(`effect-rune: could not start ${runner.path}: ${e.message}\n`)
      resolve(1)
    })
    child.on("exit", (c, signal) => resolve(c ?? (signal === null ? 1 : 128 + (os.constants.signals[signal] ?? 0))))
  })
  await dispose()
  return /** @type {number} */ (code)
}

/** @param {string[]} argv */
const bundleCommand = async argv => {
  const { flags, positional } = parseArgs(argv, new Set(["dev", "no-sourcemap", "minify"]))
  const entry = positional[0]
  if (entry !== undefined && typeof flags.split === "string") {
    // `run --watch`'s two parts, for a custom runner's dev loop and the runner's tests.
    const b = await devBundle(entry, flags.split)
    await b.dispose()
    process.stdout.write(`${b.parts.join("\n")}\n`)
    return 0
  }
  const outfile = flags.o ?? flags.out ?? flags.outfile
  if (entry === undefined || typeof outfile !== "string") throw new Exit(`bundle needs <entry> -o <out.js>\n\n${USAGE}`, 2)
  const dev = flags.dev === true
  await bundle(entry, outfile, {
    dev,
    minify: flags.minify === true || !dev,
    sourcemap: flags["no-sourcemap"] !== true
  })
  return 0
}

/** @param {string[]} argv */
const packageCommand = async argv => {
  const { flags, positional } = parseArgs(argv, new Set(["notarize"]))
  const entry = positional[0]
  if (entry === undefined || positional.length > 1) throw new Exit(`package takes one entry file\n\n${USAGE}`, 2)
  if (!fs.existsSync(entry)) throw new Exit(`no such file: ${entry}`)
  const format = FORMATS[/** @type {keyof typeof FORMATS} */ (process.platform)]
  if (format === undefined) throw new Exit(`effect-rune package does not support ${process.platform}`)
  const app = findPackage(path.dirname(path.resolve(entry)))
  const root = app?.dir ?? path.dirname(path.resolve(entry))
  const json = /** @type {Record<string, any>} */ (app?.json ?? {})
  const config = /** @type {Record<string, unknown>} */ (json.effectRune ?? {})
  let meta
  try {
    meta = appMeta(json, root)
  } catch (e) {
    throw new Exit(e instanceof Error ? e.message : String(e))
  }
  const runner = findRunner(flags.runner, config.runner, root)
  if (runner.checkVersion) {
    const v = runnerVersion(runner.path)
    if (v.version !== pkg.version) throw new Exit(`the runner is ${v.version} but @just-be/effect-rune is ${pkg.version}; reinstall so they match`)
  }
  const out = path.resolve(typeof flags.out === "string" ? flags.out : path.join(root, "dist"))
  const work = path.join(cacheDir(root, entry), "package")
  fs.rmSync(work, { recursive: true, force: true })
  const parts = await bundle(entry, path.join(work, "app.js"), { dev: false })
  // The app id names the data folders and the notification identity; packaged, it is the id.
  const args = windowArgs({ ...config, title: config.title ?? meta.name, appId: meta.id }, {})
  const log = (/** @type {string} */ line) => process.stderr.write(`effect-rune: ${line}\n`)
  const identity = typeof flags.sign === "string" ? flags.sign : process.env.APPLE_SIGN_IDENTITY || "-"
  try {
    const r = packageApp({
      meta,
      runner: runner.path,
      parts,
      args,
      out,
      format,
      sign: { identity, notarize: flags.notarize === true },
      log
    })
    const size = (fs.statSync(r.file).size / 1024 / 1024).toFixed(1)
    process.stdout.write(`${r.file} (${size} MB)\n`)
  } catch (e) {
    throw new Exit(e instanceof Error ? e.message : String(e))
  }
  return 0
}

/** @param {string[]} argv */
const main = async argv => {
  const [command, ...rest] = argv
  switch (command) {
    case "run":
      return run(rest)
    case "bundle":
      return bundleCommand(rest)
    case "package":
      return packageCommand(rest)
    case "init": {
      const { flags, positional } = parseArgs(rest, new Set(["rust"]))
      init(positional[0] ?? ".", { rust: flags.rust === true, version: pkg.version })
      return 0
    }
    case "--version":
    case "-V":
    case "version": {
      process.stdout.write(`@just-be/effect-rune ${pkg.version}\n`)
      try {
        const r = findRunner(undefined, undefined, process.cwd())
        const v = runnerVersion(r.path)
        process.stdout.write(`runner ${v.version} (protocol ${v.protocol}) at ${r.path}\n`)
      } catch (e) {
        process.stdout.write(`runner: ${e instanceof Error ? e.message : e}\n`)
      }
      return 0
    }
    case undefined:
    case "help":
    case "--help":
    case "-h":
      process.stdout.write(`${USAGE}\n`)
      return command === undefined ? 2 : 0
    default:
      throw new Exit(`unknown command ${command}\n\n${USAGE}`, 2)
  }
}

main(process.argv.slice(2)).then(
  code => process.exit(code),
  e => {
    process.stderr.write(`effect-rune: ${e instanceof Error ? e.message : String(e)}\n`)
    process.exit(e instanceof Exit ? e.code : 1)
  }
)
