// @ts-check
// The platforms with a prebuilt runner (docs/DESIGN.md, "M5 as built"). Each is an npm package
// `@just-be/effect-rune-<name>` holding `bin/effect-rune-runner[.exe]`, and an optional
// dependency of `@just-be/effect-rune`; npm installs the one whose os/cpu/libc match.
// scripts/pack.mjs and the CLI both read this list.

/**
 * @typedef {{ name: string, os: string, cpu: string, libc?: string, target: string, exe: string }} Platform
 */

/** @type {ReadonlyArray<Platform>} */
export const PLATFORMS = [
  { name: "darwin-arm64", os: "darwin", cpu: "arm64", target: "aarch64-apple-darwin", exe: "" },
  { name: "darwin-x64", os: "darwin", cpu: "x64", target: "x86_64-apple-darwin", exe: "" },
  { name: "linux-x64-gnu", os: "linux", cpu: "x64", libc: "glibc", target: "x86_64-unknown-linux-gnu", exe: "" },
  { name: "linux-arm64-gnu", os: "linux", cpu: "arm64", libc: "glibc", target: "aarch64-unknown-linux-gnu", exe: "" },
  { name: "win32-x64-msvc", os: "win32", cpu: "x64", target: "x86_64-pc-windows-msvc", exe: ".exe" }
]

/** Whether this Node/Bun process runs on glibc (Linux only; musl has no glibc version). */
const isGlibc = () => {
  /** @type {any} */
  const report = process.report?.getReport?.()
  return typeof report?.header?.glibcVersionRuntime === "string"
}

/**
 * This machine's platform name, as the packages are named (`linux-x64-gnu`, `win32-x64-msvc`,
 * ...), whether or not a prebuilt runner exists for it.
 */
export const hostPlatform = () => {
  const base = `${process.platform}-${process.arch}`
  if (process.platform === "linux") return `${base}-${isGlibc() ? "gnu" : "musl"}`
  if (process.platform === "win32") return `${base}-msvc`
  return base
}

/** The runner binary's file name on this machine. */
export const runnerExe = () => `effect-rune-runner${process.platform === "win32" ? ".exe" : ""}`
