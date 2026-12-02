// The standard services' TS side: what each call sends over the bridge and how it reads the
// answer. The Rust side has its own tests (crates/effect-rune-runner/src/services.rs).
import * as Effect from "effect/Effect"
import * as KeyValueStore from "effect/persistence/KeyValueStore"
import * as Schema from "effect/Schema"
import { describe, expect, test } from "bun:test"
import * as Stream from "effect/Stream"
import { HostCallError, RuneClipboard, RuneFiles, RuneHost, RuneHttp, RuneNotify, RunePrefs, RuneServices, RuneShell } from "../src/index.ts"

type Answer = { ok: true; value: unknown } | { ok: false; error: string }

/** A host that answers each call with `answer(name, args)` and records it. */
const host = (answer: (name: string, args: any) => Answer) => {
  const calls: Array<{ name: string; args: any }> = []
  const run = <A, E>(effect: Effect.Effect<A, E, RuneHost>) =>
    Effect.runPromise(
      Effect.provideService(effect, RuneHost, {
        request: () => {},
        setLive: () => {},
        call: (name, args, done) => {
          calls.push({ name, args })
          const a = answer(name, args)
          queueMicrotask(() => (a.ok ? done(true, a.value) : done(false, a.error)))
          return () => {}
        }
      })
    )
  return { calls, run }
}

const ok = (value: unknown): Answer => ({ ok: true, value })

describe("RuneHttp", () => {
  test("a JSON body is sent as text with a content-type; the response decodes", async () => {
    const h = host(() => ok({ status: 201, headers: [["X-Id", "7"]], body: "{\"id\":7}", bodyBase64: null }))
    const r = await h.run(RuneHttp.post("https://x.test/a", { json: { a: 1 } }, { headers: { auth: "t" }, timeoutMs: 50 }))
    expect(h.calls).toEqual([{
      name: "effect-rune/http.request",
      args: {
        method: "POST",
        url: "https://x.test/a",
        headers: [["auth", "t"], ["content-type", "application/json"]],
        body: "{\"a\":1}",
        timeoutMs: 50
      }
    }])
    expect(r.status).toBe(201)
    expect(RuneHttp.header(r, "x-id")).toBe("7")
  })

  test("bytes go as base64 both ways", async () => {
    const h = host(() => ok({ status: 200, headers: [], body: null, bodyBase64: "AP8=" }))
    const r = await h.run(RuneHttp.put("https://x.test/b", new Uint8Array([1, 2])))
    expect(h.calls[0]!.args.bodyBase64).toBe("AQI=")
    expect([...RuneHttp.bytes(r)]).toEqual([0, 255])
  })

  test("getJson fails on a non-2xx status and on a body that does not decode", async () => {
    const status = host(() => ok({ status: 404, headers: [], body: "nope", bodyBase64: null }))
    const e1 = await status.run(Effect.flip(RuneHttp.getJson("https://x.test", Schema.Number)))
    expect(e1).toBeInstanceOf(HostCallError)
    expect(e1.message).toContain("HTTP 404")
    const body = host(() => ok({ status: 200, headers: [], body: "\"str\"", bodyBase64: null }))
    const e2 = await body.run(Effect.flip(RuneHttp.getJson("https://x.test", Schema.Number)))
    expect(e2.name).toBe("effect-rune/http.request")
    const good = host(() => ok({ status: 200, headers: [], body: "[1,2]", bodyBase64: null }))
    expect(await good.run(RuneHttp.getJson("https://x.test", Schema.Array(Schema.Number)))).toEqual([1, 2])
  })
})

describe("RuneFiles", () => {
  test("readJson decodes; writeJson indents; a Rust error fails with its message", async () => {
    const files = new Map<string, string>([["~/t.json", "[{\"id\":1}]"]])
    const h = host((name, args) => {
      if (name === "effect-rune/files.readText") {
        const text = files.get(args.path)
        return text === undefined ? { ok: false, error: `reading ${args.path}: not found` } : ok(text)
      }
      if (name === "effect-rune/files.write") return files.set(args.path, args.text), ok(null)
      if (name === "effect-rune/files.stat") return ok(files.has(args.path) ? { isFile: true, isDir: false, size: 1, modifiedMs: 0 } : null)
      return { ok: false, error: `no host function ${name}` }
    })
    const Todo = Schema.Struct({ id: Schema.Number })
    expect(await h.run(RuneFiles.readJson("~/t.json", Schema.Array(Todo)))).toEqual([{ id: 1 }])
    await h.run(RuneFiles.writeJson("~/u.json", { a: 1 }))
    expect(files.get("~/u.json")).toBe("{\n  \"a\": 1\n}\n")
    expect(await h.run(RuneFiles.exists("~/u.json"))).toBe(true)
    expect(await h.run(RuneFiles.exists("~/v.json"))).toBe(false)
    const e = await h.run(Effect.flip(RuneFiles.readText("~/missing")))
    expect(e.message).toBe("reading ~/missing: not found")
  })

  test("dialogs send their options and read a cancel as null", async () => {
    const h = host(() => ok(null))
    expect(await h.run(RuneFiles.saveDialog({ fileName: "a.json", filters: [["JSON", ["json"]]] }))).toBe(null)
    expect(h.calls[0]).toEqual({
      name: "effect-rune/files.saveDialog",
      args: { fileName: "a.json", filters: [["JSON", ["json"]]] }
    })
  })
})

describe("RunePrefs", () => {
  test("get decodes, missing is undefined, and the KeyValueStore layer reads the same file", async () => {
    const prefs = new Map<string, unknown>([["theme", "dark"], ["size", 3]])
    const h = host((name, args) => {
      switch (name) {
        case "effect-rune/prefs.get":
          return ok(prefs.get(args.key) ?? null)
        case "effect-rune/prefs.set":
          return prefs.set(args.key, args.value), ok(null)
        case "effect-rune/prefs.remove":
          return prefs.delete(args.key), ok(null)
        case "effect-rune/prefs.keys":
          return ok([...prefs.keys()])
      }
      return { ok: false, error: name }
    })
    expect(await h.run(RunePrefs.get("theme", Schema.String))).toBe("dark")
    expect(await h.run(RunePrefs.get("none", Schema.String))).toBe(undefined)
    expect((await h.run(Effect.flip(RunePrefs.get("theme", Schema.Number)))).message).toContain("theme")
    const viaStore = Effect.gen(function*() {
      const kv = yield* KeyValueStore.KeyValueStore
      yield* kv.set("k", "v")
      const size = yield* kv.size
      const n = yield* kv.get("size")
      yield* kv.clear
      return { size, n, after: yield* kv.size }
    }).pipe(Effect.provide(RuneServices.layerKeyValueStore))
    expect(await h.run(viaStore)).toEqual({ size: 3, n: "3", after: 0 })
  })
})

describe("RuneShell and RuneClipboard", () => {
  test("output succeeds with stdout on exit 0 and fails with stderr otherwise", async () => {
    let code = 0
    const h = host(() => ok({ code, stdout: "out", stderr: "bad\n" }))
    expect(await h.run(RuneShell.output("git", ["status"], { cwd: "~/x" }))).toBe("out")
    expect(h.calls[0]!.args).toEqual({ command: "git", args: ["status"], cwd: "~/x" })
    code = 2
    expect((await h.run(Effect.flip(RuneShell.output("git")))).message).toBe("git exited 2: bad")
  })

  test("clipboard and openUrl route to their functions", async () => {
    const h = host(name => ok(name === "effect-rune/clipboard.read" ? "copied" : null))
    await h.run(RuneClipboard.write("hi"))
    expect(await h.run(RuneClipboard.read())).toBe("copied")
    await h.run(RuneShell.openUrl("https://effect.website"))
    expect(h.calls.map(c => c.name)).toEqual([
      "effect-rune/clipboard.write",
      "effect-rune/clipboard.read",
      "effect-rune/shell.openUrl"
    ])
  })
})

describe("RuneNotify", () => {
  test("post sends info and actions as pairs; permission and clicks decode", async () => {
    let n = 0
    const h = host(name => {
      if (name === "effect-rune/notify.post") return ok(true)
      if (name === "effect-rune/notify.permission") return ok("notDetermined")
      if (name === "effect-rune/notify.nextClick") return ok({ id: `n${++n}`, action: n === 1 ? "open" : null, info: [["k", "v"]] })
      return ok(null)
    })
    expect(await h.run(RuneNotify.post({ id: "a", title: "Hi", info: { k: "v" }, actions: { open: "Open" } }))).toBe(true)
    expect(h.calls[0]).toEqual({
      name: "effect-rune/notify.post",
      args: { id: "a", title: "Hi", info: [["k", "v"]], actions: [["open", "Open"]] }
    })
    expect(await h.run(RuneNotify.permission())).toBe("notDetermined")
    await h.run(RuneNotify.remove("a", "b"))
    expect(h.calls.at(-1)).toEqual({ name: "effect-rune/notify.remove", args: { ids: ["a", "b"] } })
    const clicks = await h.run(Stream.runCollect(Stream.take(RuneNotify.clicks, 2)))
    expect(Array.from(clicks).map(c => [c.id, c.action])).toEqual([["n1", "open"], ["n2", null]])
  })
})
