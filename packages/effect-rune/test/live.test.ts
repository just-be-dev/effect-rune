// `LiveStore` and `LiveCode` (experimental), TS side. Without the native runtime the store is
// in memory, which stands in for the host's: a second component of the same name is "the script
// after a restart". The Rust side: crates/effect-rune-js/src/store.rs and
// crates/effect-rune-runner/{src/live_code.rs,tests/malleable.rs}.
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import { UiSchema } from "effect/ui"
import { describe, expect, test } from "bun:test"
import { component, LiveCode, LiveStore, RuneHost } from "../src/index.ts"

const Message = UiSchema.TaggedEnum({ Inc: {} })

const counter = (name: string) =>
  LiveStore.persist(component({ name, model: Schema.Struct({ count: Schema.Number }), message: Message }).make({
    init: () => ({ count: 0 }),
    update: { Inc: ({ model }) => ({ count: model.count + 1 }) },
    view: (h, m) => h.text.children(String(m.count))
  }))

describe("LiveStore", () => {
  test("a restarted component starts from the last Model", () => {
    const a = counter("Restarted")
    let model = a.init({}).model
    model = a.update(model, Message.Inc(), {}).model
    model = a.update(model, Message.Inc(), {}).model
    expect(model).toEqual({ count: 2 })
    expect(LiveStore.get("Restarted", Schema.Struct({ count: Schema.Number }))).toEqual({ count: 2 })

    const b = counter("Restarted")
    expect(b.init({}).model).toEqual({ count: 2 })
  })

  test("a snapshot that no longer fits falls back to init, and comes back with its schema", () => {
    const a = counter("Breaking")
    a.update(a.init({}).model, Message.Inc(), {})

    // The Model's `count` became a string: the snapshot does not decode.
    const broken = LiveStore.persist(component({
      name: "Breaking",
      model: Schema.Struct({ count: Schema.String }),
      message: Message
    }).make({
      init: () => ({ count: "fresh" }),
      update: { Inc: ({ model }) => model },
      view: (h, m) => h.text.children(m.count)
    }))
    expect(broken.init({}).model).toEqual({ count: "fresh" })
    expect(LiveStore.fallbacks().map(f => f.key)).toContain("Breaking")
    expect(LiveStore.keys()).toContain("Breaking~stale")

    // Undo: the old schema again finds the stale snapshot.
    expect(counter("Breaking").init({}).model).toEqual({ count: 1 })
  })

  test("keys per instance", () => {
    const Row = LiveStore.persist(
      component({ name: "Row", props: Schema.Struct({ id: Schema.String }), model: Schema.Number, message: Message }).make({
        init: () => 0,
        update: { Inc: ({ model }) => model + 1 },
        view: (h, m) => h.text.children(String(m))
      }),
      { key: props => `row/${props.id}` }
    )
    Row.update(Row.init({ id: "a" }).model, Message.Inc(), { id: "a" })
    expect(Row.init({ id: "a" }).model).toBe(1)
    expect(Row.init({ id: "b" }).model).toBe(0)
    LiveStore.remove("row/a")
    expect(Row.init({ id: "a" }).model).toBe(0)
  })
})

describe("LiveCode", () => {
  const run = <A, E>(effect: Effect.Effect<A, E, RuneHost>, answer: (name: string, args: unknown) => unknown) => {
    const calls: Array<{ name: string; args: unknown }> = []
    const result = Effect.runPromise(
      Effect.provideService(effect, RuneHost, {
        request: () => {},
        setLive: () => {},
        call: (name, args, done) => {
          calls.push({ name, args })
          queueMicrotask(() => done(true, answer(name, args)))
          return () => {}
        }
      })
    )
    return { calls, result }
  }

  test("apply sends the file and source, and decodes a rejection", async () => {
    const timings = { writeMs: 0.1, checkMs: 590, bundleMs: 0 }
    const r = run(LiveCode.apply("counter.ts", "bad"), () => ({
      _tag: "Rejected",
      file: "counter.ts",
      diagnostics: [{ file: "counter.ts", line: 3, column: 7, code: "TS2322", message: "no" }],
      output: "counter.ts(3,7): error TS2322: no",
      timings
    }))
    const outcome = await r.result
    expect(r.calls).toEqual([{ name: "effect-rune/liveCode.apply", args: { file: "counter.ts", source: "bad" } }])
    expect(outcome._tag).toBe("Rejected")
    if (outcome._tag === "Rejected") expect(outcome.diagnostics[0]?.code).toBe("TS2322")
  })

  test("status decodes the last outcome and the reload time", async () => {
    const r = run(LiveCode.status(), () => ({
      files: ["app.ts", "counter.ts"],
      undoDepth: 1,
      last: { _tag: "Applied", file: "counter.ts", timings: { writeMs: 0, checkMs: 500, bundleMs: 90 }, undoDepth: 1 },
      reloadMs: 24.5
    }))
    const s = await r.result
    expect(r.calls[0]?.name).toBe("effect-rune/liveCode.status")
    expect(s.files).toEqual(["app.ts", "counter.ts"])
    expect(s.last?._tag).toBe("Applied")
    expect(s.reloadMs).toBe(24.5)
  })
})
