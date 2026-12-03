// Runner resolution order (docs/DESIGN.md section 6.2): --runner, EFFECT_RUNE_RUNNER, package.json.
import { describe, expect, test } from "bun:test"
import * as path from "node:path"
import { chooseRunner } from "../cli/runner.js"

const bases = { cwd: "/work", root: "/app" }

describe("chooseRunner", () => {
  test("the environment variable beats package.json", () => {
    const r = chooseRunner({ env: "/env/runner", config: "../crates/runner" }, bases)
    expect(r).toEqual({ path: path.resolve("/env/runner"), from: "EFFECT_RUNE_RUNNER" })
  })

  test("--runner beats both", () => {
    const r = chooseRunner({ flag: "bin/r", env: "/env/runner", config: "x" }, bases)
    expect(r).toEqual({ path: path.resolve("/work", "bin/r"), from: "--runner" })
  })

  test("package.json applies when nothing stronger is set, relative to the app", () => {
    expect(chooseRunner({ config: "../r" }, bases)).toEqual({ path: path.resolve("/app", "../r"), from: "package.json" })
    expect(chooseRunner({ env: "", config: "../r" }, bases)?.from).toBe("package.json")
  })

  test("a relative env value is relative to the working folder", () => {
    expect(chooseRunner({ env: "r" }, bases)?.path).toBe(path.resolve("/work", "r"))
  })

  test("no choice leaves the platform package to the caller", () => {
    expect(chooseRunner({}, bases)).toBeUndefined()
    expect(chooseRunner({ env: "", config: 3 }, bases)).toBeUndefined()
  })
})
