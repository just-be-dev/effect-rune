// @ts-check
// `effect-rune package` (docs/DESIGN.md, "M7 as built"): the runner binary and the app's
// production bundle as an app people install. One format per platform, built on that platform
// (the runner is a native binary): a macOS `.app` (and a `.zip` of it), a Windows `.msi`, a Linux
// `.AppImage`.
//
// Every format holds the same `app` folder next to the runner: `app.json` (the runner's
// arguments, as `effect-rune run` passes them), `app.js` and its source map, and `icon.png`. The
// runner finds it from its own path (crates/effect-rune-runner/src/config.rs, `packaged_dir`).
import { spawnSync } from "node:child_process"
import { createHash } from "node:crypto"
import * as fs from "node:fs"
import * as path from "node:path"
import { defaultIcon, encodePng, icns, ico, linuxPng, readIcon } from "./icon.js"

/**
 * What the package says about the app: `"effectRune"` in its package.json, then the package's
 * own fields.
 * @typedef {object} AppMeta
 * @property {string} name shown in the Dock, Start menu, launcher and notifications
 * @property {string} id reverse-DNS id: the bundle id, AppUserModelID, desktop entry
 * @property {string} version dotted numbers, at most three (MSI's limit)
 * @property {string} slug the executable's file name
 * @property {string} publisher MSI's Manufacturer
 * @property {string | undefined} description
 * @property {string | undefined} category macOS `LSApplicationCategoryType`
 * @property {string} linuxCategories the desktop entry's `Categories`
 * @property {string} copyright
 * @property {string | undefined} icon the square PNG, absolute
 */

/** The bundle id's characters (`CFBundleIdentifier`: letters, digits, `-`, `.`). */
const ID = /^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+$/

/**
 * The app's metadata from its package.json (`json`, in `root`).
 * @param {Record<string, any>} json
 * @param {string} root
 * @returns {AppMeta}
 */
export const appMeta = (json, root) => {
  /** @type {Record<string, any>} */
  const c = json.effectRune ?? {}
  const pkgName = typeof json.name === "string" ? json.name.replace(/^@[^/]+\//, "") : undefined
  const name = String(c.name ?? c.title ?? pkgName ?? "App")
  const slug = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "app"
  const id = String(c.appId ?? `dev.effect-rune.${slug}`)
  if (!ID.test(id)) throw new Error(`package.json: effectRune.appId ${JSON.stringify(id)} is not a reverse-DNS id like com.example.app`)
  const rawVersion = String(c.version ?? json.version ?? "0.1.0")
  const m = /^(\d+)(?:\.(\d+))?(?:\.(\d+))?/.exec(rawVersion)
  if (m === null) throw new Error(`package.json: version ${JSON.stringify(rawVersion)} does not start with a number`)
  const version = [m[1], m[2] ?? "0", m[3] ?? "0"].map(Number).join(".")
  const publisher = String(c.publisher ?? (typeof json.author === "string" ? json.author.replace(/\s*[<(].*$/, "") : json.author?.name) ?? name)
  return {
    name,
    id,
    version,
    slug,
    publisher,
    description: typeof json.description === "string" ? json.description : undefined,
    category: typeof c.category === "string" ? c.category : undefined,
    linuxCategories: typeof c.linuxCategories === "string" ? c.linuxCategories : "Utility;",
    copyright: String(c.copyright ?? `© ${new Date().getFullYear()} ${publisher}`),
    icon: typeof c.icon === "string" ? path.resolve(root, c.icon) : undefined
  }
}

/** The formats, by the platform that builds them. */
export const FORMATS = /** @type {const} */ ({ darwin: "app", win32: "msi", linux: "appimage" })

/** @typedef {"app" | "msi" | "appimage"} Format */

/**
 * @typedef {object} PackageInput
 * @property {AppMeta} meta
 * @property {string} runner the runner binary
 * @property {string[]} parts the production bundle (one file, its `.map` alongside)
 * @property {string[]} args the runner's window arguments (`--title=...`), without parts
 * @property {string} out the output folder
 * @property {Format} format
 * @property {SignOptions} [sign]
 * @property {(line: string) => void} [log]
 */

/**
 * @typedef {object} SignOptions
 * @property {string} [identity] macOS: a codesign identity; `-` (the default) signs ad hoc
 * @property {boolean} [notarize] macOS: notarize and staple (needs a Developer ID identity)
 */

/**
 * @typedef {object} PackageResult
 * @property {string} app the installed layout (`.app`, the MSI's staging folder, the AppDir)
 * @property {string} file the file to ship (`.zip`, `.msi`, `.AppImage`)
 * @property {string} exe the executable inside `app`, which a smoke test can start directly
 */

/**
 * Runs `cmd`, failing with its output when it exits non-zero.
 * @param {string} cmd
 * @param {string[]} args
 * @param {{ cwd?: string, env?: Record<string, string>, log?: ((line: string) => void) | undefined }} [o]
 */
const exec = (cmd, args, o = {}) => {
  o.log?.(`${cmd} ${args.map(a => (/\s/.test(a) ? JSON.stringify(a) : a)).join(" ")}`)
  const r = spawnSync(cmd, args, {
    cwd: o.cwd,
    env: { ...process.env, ...o.env },
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024
  })
  if (r.error) throw new Error(`could not run ${cmd}: ${r.error.message}`)
  if (r.status !== 0) {
    throw new Error(`${cmd} ${args[0] ?? ""} exited with ${r.status}\n${r.stdout ?? ""}${r.stderr ?? ""}`.trim())
  }
  return r.stdout
}

/** Whether `cmd` runs (`--version` or `args`). */
const has = (/** @type {string} */ cmd, args = ["--version"]) => {
  const r = spawnSync(cmd, args, { encoding: "utf8" })
  return r.error === undefined && r.status === 0 ? r.stdout : undefined
}

const escapeXml = (/** @type {string} */ s) =>
  s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;")

/**
 * Writes the `app` folder into `dir`: the bundle, the icon, and `app.json` with the arguments.
 * @param {string} dir
 * @param {PackageInput} input
 * @param {Uint8Array} iconPng
 * @param {{ icon: boolean }} o pass the icon to the runner (not on macOS, whose bundle has it)
 */
const writeAppFolder = (dir, input, iconPng, o) => {
  fs.mkdirSync(dir, { recursive: true })
  /** @type {string[]} */
  const parts = []
  for (const part of input.parts) {
    const name = path.basename(part)
    fs.copyFileSync(part, path.join(dir, name))
    if (fs.existsSync(`${part}.map`)) fs.copyFileSync(`${part}.map`, path.join(dir, `${name}.map`))
    parts.push(name)
  }
  fs.writeFileSync(path.join(dir, "icon.png"), iconPng)
  const args = [...input.args, ...(o.icon ? ["--icon=icon.png"] : []), ...parts]
  fs.writeFileSync(path.join(dir, "app.json"), `${JSON.stringify({ args }, null, 2)}\n`)
}

/**
 * The app's icon as a decoded image: `effectRune.icon`, or the default.
 * @param {AppMeta} meta
 */
const loadIcon = meta =>
  meta.icon === undefined ? defaultIcon() : readIcon(fs.readFileSync(meta.icon), meta.icon)

/**
 * Packages the app as `input.format` into `input.out`.
 * @param {PackageInput} input
 * @returns {PackageResult}
 */
export const packageApp = input => {
  fs.mkdirSync(input.out, { recursive: true })
  switch (input.format) {
    case "app":
      return macApp(input)
    case "msi":
      return msi(input)
    case "appimage":
      return appImage(input)
  }
}

// ---------------------------------------------------------------------------------------------
// macOS

/**
 * The `.app`'s Info.plist.
 * @param {AppMeta} meta
 */
export const infoPlist = meta => {
  /** @type {Array<[string, string | boolean]>} */
  const keys = [
    ["CFBundleDevelopmentRegion", "en"],
    ["CFBundleDisplayName", meta.name],
    ["CFBundleExecutable", meta.slug],
    ["CFBundleIconFile", "AppIcon"],
    ["CFBundleIdentifier", meta.id],
    ["CFBundleInfoDictionaryVersion", "6.0"],
    ["CFBundleName", meta.name],
    ["CFBundlePackageType", "APPL"],
    ["CFBundleShortVersionString", meta.version],
    ["CFBundleVersion", meta.version],
    ...(meta.category === undefined ? [] : /** @type {Array<[string, string]>} */ ([["LSApplicationCategoryType", meta.category]])),
    // Rune's minimum (winit's, wgpu's Metal backend).
    ["LSMinimumSystemVersion", "11.0"],
    ["NSHighResolutionCapable", true],
    ["NSHumanReadableCopyright", meta.copyright],
    ["NSPrincipalClass", "NSApplication"],
    ["NSSupportsAutomaticGraphicsSwitching", true]
  ]
  const body = keys
    .map(([k, v]) => `\t<key>${k}</key>\n\t${typeof v === "boolean" ? `<${v}/>` : `<string>${escapeXml(v)}</string>`}`)
    .join("\n")
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
${body}
</dict>
</plist>
`
}

/**
 * Notary credentials from the environment, as `notarytool` flags: a keychain profile
 * (`xcrun notarytool store-credentials`), an App Store Connect API key, or an Apple ID with an
 * app-specific password.
 * @param {NodeJS.ProcessEnv} env
 */
export const notaryArgs = env => {
  if (env.APPLE_NOTARY_PROFILE) return ["--keychain-profile", env.APPLE_NOTARY_PROFILE]
  if (env.APPLE_API_KEY_PATH && env.APPLE_API_KEY_ID && env.APPLE_API_ISSUER) {
    return ["--key", env.APPLE_API_KEY_PATH, "--key-id", env.APPLE_API_KEY_ID, "--issuer", env.APPLE_API_ISSUER]
  }
  if (env.APPLE_ID && env.APPLE_TEAM_ID && env.APPLE_APP_PASSWORD) {
    return ["--apple-id", env.APPLE_ID, "--team-id", env.APPLE_TEAM_ID, "--password", env.APPLE_APP_PASSWORD]
  }
  return undefined
}

/** @param {PackageInput} input @returns {PackageResult} */
const macApp = input => {
  const { meta, log } = input
  const arch = process.arch === "arm64" ? "arm64" : "x64"
  const app = path.join(input.out, `${meta.name}.app`)
  fs.rmSync(app, { recursive: true, force: true })
  const contents = path.join(app, "Contents")
  const macos = path.join(contents, "MacOS")
  const resources = path.join(contents, "Resources")
  fs.mkdirSync(macos, { recursive: true })
  fs.mkdirSync(resources, { recursive: true })
  const exe = path.join(macos, meta.slug)
  fs.copyFileSync(input.runner, exe)
  fs.chmodSync(exe, 0o755)
  const icon = loadIcon(meta)
  fs.writeFileSync(path.join(resources, "AppIcon.icns"), icns(icon))
  writeAppFolder(path.join(resources, "app"), input, encodePng(icon), { icon: false })
  fs.writeFileSync(path.join(contents, "Info.plist"), infoPlist(meta))
  fs.writeFileSync(path.join(contents, "PkgInfo"), "APPL????")

  const identity = input.sign?.identity ?? "-"
  const notarize = input.sign?.notarize === true
  if (notarize && identity === "-") {
    throw new Error("--notarize needs a Developer ID identity (--sign or APPLE_SIGN_IDENTITY); ad hoc signatures cannot be notarized")
  }
  // Ad hoc: the bundle sealed with no identity (runs on this Mac; Gatekeeper rejects it
  // elsewhere). Developer ID: the hardened runtime and a secure timestamp, which notarization
  // requires. QuickJS interprets (no JIT), so the runtime needs no entitlements.
  exec("codesign", identity === "-"
    ? ["--force", "--sign", "-", app]
    : ["--force", "--options", "runtime", "--timestamp", "--sign", identity, app], { log })
  exec("codesign", ["--verify", "--strict", "--verbose=2", app], { log })

  const zip = path.join(input.out, `${meta.name}-${meta.version}-macos-${arch}.zip`)
  const zipApp = () => {
    fs.rmSync(zip, { force: true })
    exec("ditto", ["-c", "-k", "--sequesterRsrc", "--keepParent", app, zip], { log })
  }
  zipApp()
  if (notarize) {
    const creds = notaryArgs(process.env)
    if (creds === undefined) {
      throw new Error(
        "--notarize needs notary credentials: APPLE_NOTARY_PROFILE, or APPLE_API_KEY_PATH + " +
          "APPLE_API_KEY_ID + APPLE_API_ISSUER, or APPLE_ID + APPLE_TEAM_ID + APPLE_APP_PASSWORD"
      )
    }
    const outText = exec("xcrun", ["notarytool", "submit", zip, "--wait", ...creds], { log })
    if (!/status:\s*Accepted/i.test(outText)) {
      throw new Error(`notarization did not succeed:\n${outText}\n(xcrun notarytool log <id> ... shows why)`)
    }
    exec("xcrun", ["stapler", "staple", app], { log })
    exec("xcrun", ["stapler", "validate", app], { log })
    zipApp()
  }
  return { app, file: zip, exe }
}

// ---------------------------------------------------------------------------------------------
// Windows

/**
 * A GUID derived from `name` (a UUID v5-style hash), so every build of an app has the same
 * UpgradeCode and a new version replaces the old one.
 * @param {string} name
 */
export const stableGuid = name => {
  const h = createHash("sha1").update(`effect-rune:${name}`).digest()
  h[6] = ((h[6] ?? 0) & 0x0f) | 0x50
  h[8] = ((h[8] ?? 0) & 0x3f) | 0x80
  const x = h.subarray(0, 16).toString("hex").toUpperCase()
  return `${x.slice(0, 8)}-${x.slice(8, 12)}-${x.slice(12, 16)}-${x.slice(16, 20)}-${x.slice(20)}`
}

/**
 * The WiX source for a per-user MSI (no UAC prompt): the files under
 * `%LOCALAPPDATA%\Programs\<name>`, a Start menu shortcut carrying the AppUserModelID (so toasts
 * and the taskbar group under the app), and an entry in Apps & features. WiX v4 schema, which
 * WiX 4 to 6 build.
 * @param {AppMeta} meta
 * @param {string[]} appFiles the `app` folder's file names
 */
export const wxs = (meta, appFiles) => {
  const e = escapeXml
  const key = `Software\\${e(meta.publisher)}\\${e(meta.name)}`
  const files = appFiles.map(f => `        <File Source="app\\${e(f)}" />`).join("\n")
  return `<?xml version="1.0" encoding="UTF-8"?>
<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">
  <Package Name="${e(meta.name)}" Manufacturer="${e(meta.publisher)}" Version="${meta.version}"
           UpgradeCode="${stableGuid(meta.id)}" Scope="perUser" Compressed="yes">
    <MajorUpgrade DowngradeErrorMessage="A newer version of ${e(meta.name)} is already installed." />
    <MediaTemplate EmbedCab="yes" />
    <Icon Id="AppIcon.ico" SourceFile="icon.ico" />
    <Property Id="ARPPRODUCTICON" Value="AppIcon.ico" />
    <Property Id="ARPNOMODIFY" Value="1" />

    <StandardDirectory Id="LocalAppDataFolder">
      <Directory Id="ProgramsDir" Name="Programs">
        <Directory Id="INSTALLFOLDER" Name="${e(meta.name)}">
          <Directory Id="AppDir" Name="app" />
        </Directory>
      </Directory>
    </StandardDirectory>
    <StandardDirectory Id="ProgramMenuFolder" />

    <Feature Id="Main">
      <!-- Per-user components keep a registry value as their key path (ICE38), so WiX cannot
           derive their GUIDs; these come from the app id, the same in every build. -->
      <Component Directory="INSTALLFOLDER" Guid="${stableGuid(`${meta.id}:exe`)}">
        <File Id="MainExe" Source="${e(meta.slug)}.exe" />
        <RegistryValue Root="HKCU" Key="${key}" Name="exe" Type="integer" Value="1" KeyPath="yes" />
        <RemoveFolder Id="RemoveInstallFolder" Directory="INSTALLFOLDER" On="uninstall" />
        <RemoveFolder Id="RemoveProgramsDir" Directory="ProgramsDir" On="uninstall" />
      </Component>
      <Component Directory="AppDir" Guid="${stableGuid(`${meta.id}:app`)}">
${files}
        <RegistryValue Root="HKCU" Key="${key}" Name="app" Type="integer" Value="1" KeyPath="yes" />
        <RemoveFolder Id="RemoveAppDir" Directory="AppDir" On="uninstall" />
      </Component>
      <Component Directory="ProgramMenuFolder" Guid="${stableGuid(`${meta.id}:shortcut`)}">
        <Shortcut Id="StartMenuShortcut" Name="${e(meta.name)}" Target="[INSTALLFOLDER]${e(meta.slug)}.exe"
                  WorkingDirectory="INSTALLFOLDER" Icon="AppIcon.ico"${meta.description === undefined ? "" : ` Description="${e(meta.description)}"`}>
          <ShortcutProperty Key="System.AppUserModel.ID" Value="${e(meta.id)}" />
        </Shortcut>
        <RegistryValue Root="HKCU" Key="${key}" Name="shortcut" Type="integer" Value="1" KeyPath="yes" />
      </Component>
    </Feature>
  </Package>
</Wix>
`
}

/** The WiX toolset's `wix`, checked to be a version that needs no EULA acceptance (4 to 6). */
const findWix = () => {
  const wix = process.env.WIX ?? "wix"
  const r = spawnSync(wix, ["--version"], { encoding: "utf8" })
  const v = r.error === undefined && r.status === 0 ? r.stdout : undefined
  if (v === undefined) {
    const why = r.error?.message ?? `exit ${r.status}: ${r.stderr.trim()}`
    throw new Error(
      `building an MSI needs the WiX Toolset 6 (\`wix\` on PATH, or WIX=<path>; \`${wix} --version\`: ${why}): ` +
        "dotnet tool install --global wix --version 6.0.2"
    )
  }
  const major = Number(/^(\d+)/.exec(v.trim())?.[1])
  if (major < 4 || major > 6) {
    throw new Error(`wix ${v.trim()}: effect-rune builds MSIs with WiX 4 to 6 (WiX 7 asks to accept its EULA); install 6.0.2`)
  }
  return wix
}

/** @param {PackageInput} input @returns {PackageResult} */
const msi = input => {
  const { meta, log } = input
  const wix = findWix()
  const stage = path.join(input.out, `${meta.slug}-msi`)
  fs.rmSync(stage, { recursive: true, force: true })
  fs.mkdirSync(stage, { recursive: true })
  const exe = path.join(stage, `${meta.slug}.exe`)
  fs.copyFileSync(input.runner, exe)
  const icon = loadIcon(meta)
  fs.writeFileSync(path.join(stage, "icon.ico"), ico(icon))
  writeAppFolder(path.join(stage, "app"), input, linuxPng(icon), { icon: true })
  signWindows(exe, log)
  const source = path.join(stage, `${meta.slug}.wxs`)
  fs.writeFileSync(source, wxs(meta, fs.readdirSync(path.join(stage, "app")).sort()))
  const file = path.join(input.out, `${meta.name}-${meta.version}-x64.msi`)
  fs.rmSync(file, { force: true })
  exec(wix, ["build", "-arch", "x64", "-o", file, source], { cwd: stage, log })
  signWindows(file, log)
  return { app: stage, file, exe }
}

/**
 * Signs `file` with signtool when `WINDOWS_CERTIFICATE_PATH` (a .pfx) is set, with
 * `WINDOWS_CERTIFICATE_PASSWORD` and a timestamp from `WINDOWS_TIMESTAMP_URL` (default DigiCert's).
 * @param {string} file
 * @param {((line: string) => void) | undefined} log
 */
const signWindows = (file, log) => {
  const cert = process.env.WINDOWS_CERTIFICATE_PATH
  if (!cert) return
  const signtool = process.env.SIGNTOOL ?? findSigntool()
  exec(signtool, [
    "sign",
    "/f",
    cert,
    ...(process.env.WINDOWS_CERTIFICATE_PASSWORD ? ["/p", process.env.WINDOWS_CERTIFICATE_PASSWORD] : []),
    "/fd",
    "SHA256",
    "/tr",
    process.env.WINDOWS_TIMESTAMP_URL ?? "http://timestamp.digicert.com",
    "/td",
    "SHA256",
    file
  ], { log: line => log?.(line.replace(/\/p \S+/, "/p ***")) })
}

/** The newest Windows SDK's x64 signtool. */
const findSigntool = () => {
  if (has("signtool", ["/?"]) !== undefined) return "signtool"
  const kits = path.join(process.env["ProgramFiles(x86)"] ?? "C:\\Program Files (x86)", "Windows Kits", "10", "bin")
  const found = fs.existsSync(kits)
    ? fs.readdirSync(kits).filter(d => /^10\./.test(d)).sort().reverse()
      .map(d => path.join(kits, d, "x64", "signtool.exe")).find(p => fs.existsSync(p))
    : undefined
  if (found === undefined) throw new Error("WINDOWS_CERTIFICATE_PATH is set but no signtool.exe was found (set SIGNTOOL)")
  return found
}

// ---------------------------------------------------------------------------------------------
// Linux

/**
 * The desktop entry (the launcher's menu item, and where the notification server finds the
 * app's icon: `<id>.desktop`).
 * @param {AppMeta} meta
 */
export const desktopEntry = meta =>
  [
    "[Desktop Entry]",
    "Type=Application",
    `Name=${meta.name}`,
    ...(meta.description === undefined ? [] : [`Comment=${meta.description}`]),
    `Exec=${meta.slug}`,
    `Icon=${meta.id}`,
    `Categories=${meta.linuxCategories}`,
    `StartupWMClass=${meta.id}`,
    "Terminal=false",
    ""
  ].join("\n")

/** appimagetool: `APPIMAGETOOL`, or on PATH. */
const findAppImageTool = () => {
  for (const c of [process.env.APPIMAGETOOL, "appimagetool"]) {
    if (c && has(c, ["--version"]) !== undefined) return c
  }
  const arch = process.arch === "arm64" ? "aarch64" : "x86_64"
  throw new Error(
    "building an AppImage needs appimagetool (on PATH, or APPIMAGETOOL=<path>): download " +
      `https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${arch}.AppImage ` +
      "and chmod +x it (set APPIMAGE_EXTRACT_AND_RUN=1 where FUSE is missing)"
  )
}

/** @param {PackageInput} input @returns {PackageResult} */
const appImage = input => {
  const { meta, log } = input
  const tool = findAppImageTool()
  const arch = process.arch === "arm64" ? "aarch64" : "x86_64"
  const dir = path.join(input.out, `${meta.slug}.AppDir`)
  fs.rmSync(dir, { recursive: true, force: true })
  const bin = path.join(dir, "usr", "bin")
  fs.mkdirSync(bin, { recursive: true })
  const exe = path.join(bin, meta.slug)
  fs.copyFileSync(input.runner, exe)
  fs.chmodSync(exe, 0o755)
  const icon = loadIcon(meta)
  const png = linuxPng(icon)
  writeAppFolder(path.join(dir, "usr", "share", meta.slug, "app"), input, png, { icon: true })
  const desktop = desktopEntry(meta)
  const apps = path.join(dir, "usr", "share", "applications")
  const icons = path.join(dir, "usr", "share", "icons", "hicolor", "256x256", "apps")
  fs.mkdirSync(apps, { recursive: true })
  fs.mkdirSync(icons, { recursive: true })
  fs.writeFileSync(path.join(apps, `${meta.id}.desktop`), desktop)
  fs.writeFileSync(path.join(icons, `${meta.id}.png`), png)
  fs.writeFileSync(path.join(dir, `${meta.id}.desktop`), desktop)
  fs.writeFileSync(path.join(dir, `${meta.id}.png`), png)
  fs.symlinkSync(`${meta.id}.png`, path.join(dir, ".DirIcon"))
  fs.symlinkSync(path.join("usr", "bin", meta.slug), path.join(dir, "AppRun"))
  const file = path.join(input.out, `${meta.name}-${meta.version}-${arch}.AppImage`)
  fs.rmSync(file, { force: true })
  exec(tool, ["--no-appstream", dir, file], { env: { ARCH: arch }, log })
  return { app: dir, file, exe }
}
