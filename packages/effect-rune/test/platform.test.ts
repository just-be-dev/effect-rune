// The prebuilt-runner platform list the CLI and scripts/pack.mjs share (docs/DESIGN.md,
// "M5 as built").
import { describe, expect, test } from "bun:test"
import { hostPlatform, PLATFORMS, runnerExe } from "../cli/platform.js"

describe("platforms", () => {
  test("the five release targets, named like their packages", () => {
    expect(PLATFORMS.map(p => p.name)).toEqual([
      "darwin-arm64",
      "darwin-x64",
      "linux-x64-gnu",
      "linux-arm64-gnu",
      "win32-x64-msvc"
    ])
    for (const p of PLATFORMS) {
      // The name is npm's os-cpu, plus the libc/ABI where there is a choice.
      expect(p.name.startsWith(`${p.os}-${p.cpu}`)).toBe(true)
      expect(p.libc === undefined).toBe(p.os !== "linux")
      expect(p.exe).toBe(p.os === "win32" ? ".exe" : "")
      const arch = p.cpu === "arm64" ? "aarch64" : "x86_64"
      expect(p.target.startsWith(`${arch}-`)).toBe(true)
    }
  })

  test("this machine's name and runner file", () => {
    const host = hostPlatform()
    expect(host.startsWith(`${process.platform}-${process.arch}`)).toBe(true)
    if (process.platform === "linux") expect(host).toMatch(/-(gnu|musl)$/)
    if (process.platform === "win32") expect(host).toBe(`win32-${process.arch}-msvc`)
    if (process.platform === "darwin") expect(host).toBe(`darwin-${process.arch}`)
    expect(runnerExe()).toBe(process.platform === "win32" ? "effect-rune-runner.exe" : "effect-rune-runner")
  })
})
