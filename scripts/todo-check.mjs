// @ts-check
// The todo-ts run both smoke tests drive (scripts/smoke.mjs, scripts/package-smoke.mjs): a Rune
// `--script` that adds three todos and ticks one, and the checks on the element tree it writes
// (`--tree`) and the todos file the app saves in its data folder.
import * as fs from "node:fs"
import * as path from "node:path"

/**
 * Writes the Rune script into `dir` and returns its path. Times are virtual seconds; run it with
 * `--realtime` so the frames keep step with the JS thread, whose commits land in wall-clock time.
 * @param {string} dir
 */
export const writeScript = dir => {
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
  return script
}

/** What the tree must show after the script. */
export const WANT = ["Pin the Rune revision", "Ship the runner to npm", "Write the M5 plan", "2 items left", "Clear done (1)"]

/**
 * Checks the tree Rune wrote to `tree` and the one `todos.json` under `dirs` (RUNE_DIRS_ROOT);
 * returns the saved todos.
 * @param {string} tree
 * @param {string} dirs
 */
export const check = (tree, dirs) => {
  /** Every string in the tree, wherever Rune put it. */
  const strings = new Set()
  const walk = (/** @type {unknown} */ v) => {
    if (typeof v === "string") strings.add(v)
    else if (Array.isArray(v)) v.forEach(walk)
    else if (v !== null && typeof v === "object") Object.values(v).forEach(walk)
  }
  walk(JSON.parse(fs.readFileSync(tree, "utf8")))
  const missing = WANT.filter(w => !strings.has(w))
  if (missing.length > 0) throw new Error(`the tree lacks ${JSON.stringify(missing)}; see ${tree}`)
  const saved = fs.readdirSync(dirs, { recursive: true }).map(String).filter(f => f.endsWith("todos.json"))
  if (saved.length !== 1) throw new Error(`expected one todos.json under ${dirs}, found ${saved.length}`)
  return JSON.parse(fs.readFileSync(path.join(dirs, /** @type {string} */ (saved[0])), "utf8"))
}
