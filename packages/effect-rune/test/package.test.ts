// `effect-rune package`'s pure parts (docs/DESIGN.md, "M7 as built"): the metadata from
// package.json, the icon codecs, and the files each format writes. scripts/package-smoke.mjs
// builds and installs the real thing on each platform.
import { describe, expect, test } from "bun:test"
import * as fs from "node:fs"
import * as path from "node:path"
import { decodePng, defaultIcon, encodePng, icns, ico, linuxPng, readIcon, resize } from "../cli/icon.js"
import { appMeta, desktopEntry, infoPlist, notaryArgs, stableGuid, wxs } from "../cli/package.js"

const todo = path.resolve(import.meta.dir, "../../../examples/todo-ts")

describe("appMeta", () => {
  test("todo-ts: effectRune wins over the package's own fields", () => {
    const json = JSON.parse(fs.readFileSync(path.join(todo, "package.json"), "utf8"))
    const meta = appMeta(json, todo)
    expect(meta).toMatchObject({
      name: "Todos",
      id: "dev.effect-rune.todo",
      version: "0.1.0",
      slug: "todos",
      icon: path.join(todo, "icon.png")
    })
  })

  test("defaults from the package name, and versions cut to three numbers", () => {
    const meta = appMeta({ name: "@acme/My Cool App", version: "2.5.1-beta.3", author: "Acme Inc <hi@acme.dev>" }, "/x")
    expect(meta.name).toBe("My Cool App")
    expect(meta.slug).toBe("my-cool-app")
    expect(meta.id).toBe("dev.effect-rune.my-cool-app")
    expect(meta.version).toBe("2.5.1")
    expect(meta.publisher).toBe("Acme Inc")
    expect(meta.icon).toBeUndefined()
    expect(appMeta({ version: "3" }, "/x").version).toBe("3.0.0")
  })

  test("rejects an id that is not reverse-DNS, and a version with no number", () => {
    expect(() => appMeta({ effectRune: { appId: "todo" } }, "/x")).toThrow(/reverse-DNS/)
    expect(() => appMeta({ effectRune: { appId: "dev.x_y.app" } }, "/x")).toThrow(/reverse-DNS/)
    expect(() => appMeta({ version: "next" }, "/x")).toThrow(/number/)
  })
})

describe("icons", () => {
  const img = defaultIcon(64)

  test("PNG round-trips", () => {
    const back = decodePng(encodePng(img))
    expect(back.width).toBe(64)
    expect(back.height).toBe(64)
    expect(Buffer.from(back.rgba).equals(Buffer.from(img.rgba))).toBe(true)
  })

  test("todo-ts's icon decodes, and resizes", () => {
    const icon = readIcon(fs.readFileSync(path.join(todo, "icon.png")), "icon.png")
    expect(icon.width).toBe(icon.height)
    const small = resize(icon, 16)
    expect([small.width, small.height, small.rgba.length]).toEqual([16, 16, 16 * 16 * 4])
  })

  test("ICNS: the header, the length, and every size as PNG", () => {
    const bytes = Buffer.from(icns(defaultIcon(256)))
    expect(bytes.subarray(0, 4).toString("latin1")).toBe("icns")
    expect(bytes.readUInt32BE(4)).toBe(bytes.length)
    const types: Array<string> = []
    for (let at = 8; at < bytes.length; at += bytes.readUInt32BE(at + 4)) {
      types.push(bytes.subarray(at, at + 4).toString("latin1"))
      expect(bytes.subarray(at + 8, at + 12).toString("latin1")).toBe("\x89PNG")
    }
    expect(types).toContain("ic10")
    expect(types).toContain("icp4")
  })

  test("ICO: a directory of PNG images, 16 to 256 px", () => {
    const bytes = Buffer.from(ico(defaultIcon(256)))
    expect([bytes.readUInt16LE(0), bytes.readUInt16LE(2)]).toEqual([0, 1])
    const count = bytes.readUInt16LE(4)
    const sizes = Array.from({ length: count }, (_, i) => bytes[6 + i * 16] || 256)
    expect(sizes).toEqual([16, 24, 32, 48, 64, 256])
    for (let i = 0; i < count; i++) {
      const offset = bytes.readUInt32LE(6 + i * 16 + 12)
      expect(bytes.subarray(offset + 1, offset + 4).toString("latin1")).toBe("PNG")
    }
  })

  test("Linux: one 256 px PNG", () => {
    const png = decodePng(linuxPng(img))
    expect([png.width, png.height]).toEqual([256, 256])
  })
})

describe("formats", () => {
  const meta = appMeta({ name: "todo", effectRune: { title: "Todos & Co", appId: "dev.effect-rune.todo" }, version: "1.2.3" }, "/x")

  test("Info.plist: the bundle id, version and executable, escaped", () => {
    const plist = infoPlist(meta)
    expect(plist).toContain("<key>CFBundleIdentifier</key>\n\t<string>dev.effect-rune.todo</string>")
    expect(plist).toContain("<key>CFBundleShortVersionString</key>\n\t<string>1.2.3</string>")
    expect(plist).toContain("<key>CFBundleExecutable</key>\n\t<string>todos-co</string>")
    expect(plist).toContain("<string>Todos &amp; Co</string>")
    expect(plist).toContain("<key>NSHighResolutionCapable</key>\n\t<true/>")
  })

  test("WiX: a per-user package with a stable UpgradeCode and the AppUserModelID", () => {
    const source = wxs(meta, ["app.js", "app.json", "icon.png"])
    expect(source).toContain(`UpgradeCode="${stableGuid("dev.effect-rune.todo")}"`)
    expect(source).toContain('Scope="perUser"')
    expect(source).toContain('Version="1.2.3"')
    expect(source).toContain('<ShortcutProperty Key="System.AppUserModel.ID" Value="dev.effect-rune.todo" />')
    expect(source).toContain('<File Source="app\\app.json" />')
    expect(source).toContain('Name="Todos &amp; Co"')
    expect(source).toContain(`Guid="${stableGuid("dev.effect-rune.todo:app")}"`)
    expect(source).not.toContain('Guid="*"')
    expect(stableGuid("a")).toBe(stableGuid("a"))
    expect(stableGuid("a")).not.toBe(stableGuid("b"))
    expect(stableGuid("a")).toMatch(/^[0-9A-F]{8}-[0-9A-F]{4}-5[0-9A-F]{3}-[89AB][0-9A-F]{3}-[0-9A-F]{12}$/)
  })

  test("desktop entry: named by the app id", () => {
    const entry = desktopEntry(meta)
    expect(entry).toContain("Exec=todos-co\n")
    expect(entry).toContain("Icon=dev.effect-rune.todo\n")
    expect(entry).toContain("StartupWMClass=dev.effect-rune.todo\n")
  })

  test("notary credentials: a keychain profile, an API key, or an Apple ID", () => {
    expect(notaryArgs({})).toBeUndefined()
    expect(notaryArgs({ APPLE_NOTARY_PROFILE: "p" })).toEqual(["--keychain-profile", "p"])
    expect(notaryArgs({ APPLE_API_KEY_PATH: "k.p8", APPLE_API_KEY_ID: "K", APPLE_API_ISSUER: "I" })).toEqual([
      "--key",
      "k.p8",
      "--key-id",
      "K",
      "--issuer",
      "I"
    ])
    expect(notaryArgs({ APPLE_ID: "a@b", APPLE_TEAM_ID: "T", APPLE_APP_PASSWORD: "pw" })).toEqual([
      "--apple-id",
      "a@b",
      "--team-id",
      "T",
      "--password",
      "pw"
    ])
  })
})
