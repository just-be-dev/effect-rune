// @ts-check
// Bundling (docs/DESIGN.md section 6.2): esbuild, one IIFE per part, source maps alongside.
//
// A production bundle is one part. A dev bundle is two: `vendor.js` (every package the app
// imports, evaluated once) and `app.js` (the app's own modules), so a hot reload evaluates only
// `app.js` again. The app part reads packages from `globalThis.__runeVendor`, which keeps
// `effect` (with `effect/ui`) and `@just-be/effect-rune` one instance across reloads (hot swap needs the same
// element vocabulary), and each of its modules registers its exports with `__rune.hot`.
import * as esbuild from "esbuild"
import * as fs from "node:fs"
import * as path from "node:path"

const VENDOR_NS = "effect-rune-vendor"

/**
 * @typedef {object} BundleOptions
 * @property {boolean} [dev] Development conditions and `NODE_ENV`, not minified.
 * @property {boolean} [minify] Defaults to `!dev`.
 * @property {boolean} [sourcemap] Write `<out>.map` (default true).
 */

/** esbuild options both kinds of bundle share. */
const common = (/** @type {boolean} */ dev) => /** @type {const} */ ({
  bundle: true,
  format: "iife",
  target: "es2022",
  platform: "browser",
  // `effect/ui`'s `#ui/hot` import picks its hot reload runtime unless `production`.
  conditions: dev ? ["development"] : ["production"],
  define: { "process.env.NODE_ENV": JSON.stringify(dev ? "development" : "production") },
  sourcesContent: false,
  legalComments: "none",
  logLevel: "silent",
  write: true
})

/**
 * Bundles `entry` into one IIFE at `outfile` (with `outfile.map`). Throws with esbuild's
 * formatted errors when it fails.
 * @param {string} entry
 * @param {string} outfile
 * @param {BundleOptions} [options]
 */
export const bundle = async (entry, outfile, options = {}) => {
  const dev = options.dev === true
  try {
    await esbuild.build({
      ...common(dev),
      entryPoints: [entry],
      outfile,
      minify: options.minify ?? !dev,
      sourcemap: options.sourcemap === false ? false : "external"
    })
  } catch (e) {
    throw new Error(await formatError(e))
  }
  return [outfile]
}

/** Whether `spec` names a package (not a relative or absolute path). */
const isBare = (/** @type {string} */ spec) =>
  !spec.startsWith(".") && !spec.startsWith("/") && !path.isAbsolute(spec) && !spec.startsWith("data:")

const inNodeModules = (/** @type {string} */ file) => file.split(path.sep).includes("node_modules")

/**
 * The app part's plugin: package imports from the app's modules read `__runeVendor` (and are
 * collected in `specs`); the app's modules register themselves with `__rune.hot`.
 * @param {string} root Module ids are relative to it.
 * @param {Set<string>} specs
 * @returns {esbuild.Plugin}
 */
const appPlugin = (root, specs) => ({
  name: "effect-rune-app",
  setup(build) {
    build.onResolve({ filter: /.*/ }, args => {
      if (args.kind === "entry-point" || !isBare(args.path) || inNodeModules(args.importer)) return undefined
      if (args.namespace === VENDOR_NS) return undefined
      specs.add(args.path)
      return { path: args.path, namespace: VENDOR_NS }
    })
    build.onLoad({ filter: /.*/, namespace: VENDOR_NS }, args => ({
      // `__esModule` (set in vendor.js) makes esbuild's interop read `default` as the export.
      contents: `module.exports = globalThis.__runeVendor[${JSON.stringify(args.path)}]`,
      loader: "js"
    }))
    build.onLoad({ filter: /\.[cm]?[jt]sx?$/ }, async args => {
      if (inNodeModules(args.path)) return undefined
      const source = await fs.promises.readFile(args.path, "utf8")
      const id = path.relative(root, args.path).split(path.sep).join("/")
      const self = `./${path.basename(args.path)}`
      const ext = path.extname(args.path).slice(1)
      /** @type {esbuild.Loader} */
      const loader = ext === "tsx" || ext === "jsx" ? ext : ext.endsWith("ts") ? "ts" : "js"
      // A module may import its own namespace; the import runs no code twice.
      const footer = `\n;import * as __runeSelf from ${JSON.stringify(self)};\n` +
        `globalThis.__rune?.hot?.register(${JSON.stringify(id)}, __runeSelf);\n`
      return { contents: source + footer, loader, resolveDir: path.dirname(args.path) }
    })
  }
})

/** The vendor entry: every package `specs` names, under its specifier. */
const vendorEntry = (/** @type {Iterable<string>} */ specs) => {
  const list = [...specs].sort()
  return [
    ...list.map((s, i) => `import * as m${i} from ${JSON.stringify(s)}`),
    "const ns = m => Object.assign(Object.create(null), m, { __esModule: true })",
    "globalThis.__runeVendor = {",
    ...list.map((s, i) => `  ${JSON.stringify(s)}: ns(m${i}),`),
    "}",
    ""
  ].join("\n")
}

/**
 * A dev bundle in `outdir`: `vendor.js` and `app.js`, each with a source map. With `watch`, it
 * rebuilds on changes and calls `onChange("reload")` when only the app changed, or
 * `onChange("restart")` when the packages it uses changed (or `onError` when a build fails).
 *
 * @param {string} entry
 * @param {string} outdir
 * @param {{
 *   root?: string,
 *   watch?: { onChange: (what: "reload" | "restart") => void, onError: (message: string) => void }
 * }} [options]
 * @returns {Promise<{ parts: string[], dispose: () => Promise<void> }>}
 */
export const devBundle = async (entry, outdir, options = {}) => {
  const root = options.root ?? path.dirname(path.resolve(entry))
  const appFile = path.join(outdir, "app.js")
  const vendorFile = path.join(outdir, "vendor.js")
  const vendorSource = path.join(outdir, "vendor-entry.js")
  fs.mkdirSync(outdir, { recursive: true })
  /** @type {Set<string>} */
  const specs = new Set()
  /** @type {Set<string>} */
  let vendored = new Set()

  const vendor = await esbuild.context({
    ...common(true),
    entryPoints: [vendorSource],
    outfile: vendorFile,
    sourcemap: "external",
    // Packages resolve from the app, not from the cache folder the entry is in.
    nodePaths: nodePaths(root)
  })
  const buildVendor = async () => {
    vendored = new Set(specs)
    fs.writeFileSync(vendorSource, vendorEntry(vendored))
    await vendor.rebuild()
  }

  let first = true
  let skip = false
  /** @type {esbuild.Plugin} */
  const after = {
    name: "effect-rune-after",
    setup(build) {
      build.onStart(() => {
        specs.clear()
      })
      build.onEnd(async result => {
        if (first || options.watch === undefined) return
        // `watch()` starts with a build of what is already running.
        if (skip) return void (skip = false)
        if (result.errors.length > 0) {
          options.watch.onError(await formatMessages(result.errors))
          return
        }
        if ([...specs].every(s => vendored.has(s))) {
          options.watch.onChange("reload")
          return
        }
        try {
          await buildVendor()
          options.watch.onChange("restart")
        } catch (e) {
          options.watch.onError(await formatError(e))
        }
      })
    }
  }
  const app = await esbuild.context({
    ...common(true),
    entryPoints: [entry],
    outfile: appFile,
    sourcemap: "external",
    plugins: [appPlugin(root, specs), after]
  })
  const dispose = async () => {
    await Promise.allSettled([app.dispose(), vendor.dispose()])
  }
  try {
    await app.rebuild()
    await buildVendor()
  } catch (e) {
    await dispose()
    throw new Error(await formatError(e))
  }
  first = false
  if (options.watch !== undefined) {
    skip = true
    await app.watch()
    // The vendor part changes with node_modules (an install, a `bun link`): start afresh.
    await vendor.dispose()
    const watcher = await esbuild.context({
      ...common(true),
      entryPoints: [vendorSource],
      outfile: vendorFile,
      sourcemap: "external",
      nodePaths: nodePaths(root),
      plugins: [{
        name: "effect-rune-vendor-watch",
        setup(build) {
          let initial = true
          build.onEnd(async result => {
            if (initial) return void (initial = false)
            if (result.errors.length > 0) options.watch?.onError(await formatMessages(result.errors))
            else options.watch?.onChange("restart")
          })
        }
      }]
    })
    await watcher.watch()
    return {
      parts: [vendorFile, appFile],
      dispose: async () => {
        await Promise.allSettled([app.dispose(), watcher.dispose()])
      }
    }
  }
  return { parts: [vendorFile, appFile], dispose }
}

/** The `node_modules` folders from `dir` up, for an entry outside the app's tree. */
const nodePaths = (/** @type {string} */ dir) => {
  /** @type {string[]} */
  const out = []
  for (let d = path.resolve(dir); ; d = path.dirname(d)) {
    const nm = path.join(d, "node_modules")
    if (fs.existsSync(nm)) out.push(nm)
    if (path.dirname(d) === d) return out
  }
}

/** @param {unknown} e */
const formatError = async e => {
  const errors = /** @type {{ errors?: esbuild.Message[] }} */ (e)?.errors
  if (Array.isArray(errors) && errors.length > 0) return formatMessages(errors)
  return e instanceof Error ? e.message : String(e)
}

/** @param {esbuild.Message[]} messages */
const formatMessages = async messages =>
  (await esbuild.formatMessages(messages, { kind: "error", color: process.stderr.isTTY === true })).join("\n")
