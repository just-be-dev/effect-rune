// @ts-check
// Which runner the CLI asks for (docs/DESIGN.md section 6.2). Pure, so the order is tested.
import * as path from "node:path"

/**
 * The explicit runner choice, strongest first: `--runner`, the `EFFECT_RUNE_RUNNER` environment
 * variable, then `"effectRune.runner"` in package.json. `undefined` means no choice was made, and
 * the installed platform package (then this repo's build) is used.
 * @param {{ flag?: unknown, env?: string | undefined, config?: unknown }} sources
 * @param {{ cwd: string, root: string }} bases the folders relative paths resolve against: flag
 *   and env against `cwd`, package.json against the app's folder
 * @returns {{ path: string, from: "--runner" | "EFFECT_RUNE_RUNNER" | "package.json" } | undefined}
 */
export const chooseRunner = ({ flag, env, config }, { cwd, root }) => {
  if (typeof flag === "string" && flag !== "") return { path: path.resolve(cwd, flag), from: "--runner" }
  if (typeof env === "string" && env !== "") return { path: path.resolve(cwd, env), from: "EFFECT_RUNE_RUNNER" }
  if (typeof config === "string" && config !== "") return { path: path.resolve(root, config), from: "package.json" }
  return undefined
}
