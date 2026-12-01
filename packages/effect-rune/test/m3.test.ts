/**
 * M3 against a fake transport and a fake native host: commit motion from `$.viewTransition`,
 * per-node motion styles, `Live` bindings and values, `virtualList`, Kit `list`, and host
 * function calls with their cancellation.
 */
import * as UiSchema from "@effect/ui/UiSchema"
import * as Effect from "effect/Effect"
import * as Fiber from "effect/Fiber"
import * as Schema from "effect/Schema"
import * as Stream from "effect/Stream"
import { describe, expect, test } from "bun:test"
import {
  type Commit,
  component,
  type Event,
  HostCallError,
  type LiveValue,
  motionOf,
  type NativeHost,
  type NodeRecord,
  RuneApp,
  RuneHost,
  RuneHostFn,
  RuneLive
} from "../src/index.ts"

/** The Rust side in miniature, plus a native host that records `Live` sets and host calls. */
class Fake {
  readonly commits: Array<Commit> = []
  readonly nodes = new Map<number, NodeRecord>()
  readonly lives: Array<[string, LiveValue]> = []
  readonly calls: Array<{ name: string; args: unknown; done: (ok: boolean, v: unknown) => void; cancelled: boolean }> =
    []
  readonly transport = {
    hello: () => {},
    commit: (c: Commit) => {
      const commit = JSON.parse(JSON.stringify(c)) as Commit
      this.commits.push(commit)
      for (const id of commit.drop) this.nodes.delete(id)
      for (const rec of commit.upsert) this.nodes.set(rec.id, rec)
    }
  }
  readonly native: NativeHost = {
    setLive: (name, value) => void this.lives.push([name, value]),
    call: (name, args, done) => {
      const call = { name, args, done, cancelled: false }
      this.calls.push(call)
      return () => {
        call.cancelled = true
      }
    }
  }
  readonly bridge: { dispatch: ((e: Event) => void) | undefined; close: (() => Promise<void>) | undefined } = {
    dispatch: undefined,
    close: undefined
  }
  private nextEvent = 1

  byKey(key: string): NodeRecord {
    for (const rec of this.nodes.values()) if (rec.key === key) return rec
    throw new Error(`no node with key ${key}`)
  }

  send(node: number, name: string, payload: unknown = null) {
    this.bridge.dispatch!({ id: this.nextEvent++, node, name, payload, rev: 0 })
  }
}

const settle = async (ms = 0) => {
  for (let i = 0; i < 5; i++) await new Promise(r => setTimeout(r, ms))
}

describe("motionOf", () => {
  test("maps viewTransition types to commit motion", () => {
    expect(motionOf([])).toEqual({ _tag: "Animated" })
    expect(motionOf(["layout-change"])).toEqual({ _tag: "Animated" })
    expect(motionOf(["instant"])).toEqual({ _tag: "Instant" })
    expect(motionOf(["spring:0.3"])).toEqual({ _tag: "Spring", duration: 0.3, bounce: 0 })
    expect(motionOf(["x", "spring:0.5:0.2"])).toEqual({ _tag: "Spring", duration: 0.5, bounce: 0.2 })
    expect(motionOf(["spring:nope"])).toEqual({ _tag: "Animated" })
  })
})

const Message = UiSchema.TaggedEnum({
  Add: {},
  AddInstant: {},
  Picked: { index: Schema.Number },
  Searched: { text: Schema.String }
})

const Feed = component({
  name: "Feed",
  model: Schema.Struct({
    items: Schema.Array(Schema.String),
    picked: Schema.Number,
    query: Schema.String
  }),
  message: Message
}).make({
  init: () => ({ items: ["a", "b"], picked: -1, query: "" }),
  update: {
    Add: $ => $.evolve({ items: [...$.model.items, `n${$.model.items.length}`] }).viewTransition(["spring:0.4:0.1"]),
    AddInstant: $ => $.evolve({ items: [...$.model.items, "i"] }).viewTransition(["instant"]),
    Picked: ({ model }, { index }) => ({ ...model, picked: index }),
    Searched: ({ model }, { text }) => ({ ...model, query: text })
  },
  view: (h, model) =>
    h.col.children(
      h.box.key("badge").live("opacity", "pulse").live("offset", "nudge", { duration: 0.2, bounce: 0 }),
      h.virtualList.key("rows").rowHeight(40).children(
        ...model.items.map(i => h.row.key(`row-${i}`).style({ enter: "slide-up", exit: "fade", layout: true }).children(i))
      ),
      h.kit.list
        .key("list")
        .prop("items", model.items.map((label, i) => ({ label, selected: i === model.picked })))
        .prop("value", model.query)
        .prop("searchPlaceholder", "Search")
        .on("select", index => Message.Picked({ index }))
        .on("change", text => Message.Searched({ text })),
      h.kit.button.key("add").prop("label", "Add").on("press", Message.Add()),
      h.kit.button.key("instant").prop("label", "Add now").on("press", Message.AddInstant())
    )
})

const start = async () => {
  const fake = new Fake()
  const close = RuneApp.runWith(fake.transport, Feed, {}, fake.bridge, fake.native)
  await settle()
  return { fake, close }
}

describe("M3 records", () => {
  test("live bindings, virtualList and per-node motion go out in records", async () => {
    const { fake, close } = await start()
    expect(fake.commits[0]!.motion).toEqual({ _tag: "Default" })
    expect(fake.byKey("badge").live).toEqual([
      { prop: "opacity", live: "pulse" },
      { prop: "offset", live: "nudge", smooth: { duration: 0.2, bounce: 0 } }
    ])
    const rows = fake.byKey("rows")
    expect(rows.kind).toEqual({ _tag: "VirtualList" })
    expect(rows.props).toEqual({ rowHeight: 40 })
    expect(rows.children.length).toBe(2)
    expect(fake.byKey("row-a").style).toEqual({ enter: "slide-up", exit: "fade", layout: true })
    expect(fake.byKey("row-a").live).toEqual([])
    await close()
  })

  test("$.viewTransition sets the commit's motion, for that commit only", async () => {
    const { fake, close } = await start()
    fake.send(fake.byKey("add").id, "press")
    await settle()
    const c = fake.commits.at(-1)!
    expect(c.motion).toEqual({ _tag: "Spring", duration: 0.4, bounce: 0.1 })
    expect(fake.byKey("rows").children.length).toBe(3)
    fake.send(fake.byKey("instant").id, "press")
    await settle()
    expect(fake.commits.at(-1)!.motion).toEqual({ _tag: "Instant" })
    // A plain update goes back to Default.
    fake.send(fake.byKey("list").id, "select", 1)
    await settle()
    expect(fake.commits.at(-1)!.motion).toEqual({ _tag: "Default" })
    await close()
  })

  test("Kit list: props, select and controlled search", async () => {
    const { fake, close } = await start()
    const list = fake.byKey("list")
    expect(list.kind).toEqual({ _tag: "Registered", name: "kit.list" })
    expect(list.on).toEqual(["change", "select"])
    expect(list.props).toEqual({
      items: [{ label: "a", selected: false }, { label: "b", selected: false }],
      value: "",
      searchPlaceholder: "Search"
    })
    fake.send(list.id, "select", 1)
    await settle()
    expect((fake.byKey("list").props as { items: Array<{ selected: boolean }> }).items[1]!.selected).toBe(true)
    fake.bridge.dispatch!({ id: 99, node: list.id, name: "change", payload: "b", rev: 1 })
    await settle()
    const after = fake.byKey("list")
    expect((after.props as { value: string }).value).toBe("b")
    expect(after.rev).toBe(1)
    await close()
  })
})

const Story = Schema.Struct({ id: Schema.Number, title: Schema.String })
const fetchStories = RuneHostFn.make("fetchStories", {
  args: Schema.Struct({ page: Schema.Number }),
  success: Schema.Array(Story)
})

/** Runs `effect` with a `RuneHost` backed by `fake`. */
const withHost = <A, E>(fake: Fake, effect: Effect.Effect<A, E, RuneHost>) =>
  Effect.provideService(effect, RuneHost, { request: () => {}, ...fake.native })

describe("RuneHostFn", () => {
  test("a call succeeds with its decoded result", async () => {
    const fake = new Fake()
    const p = Effect.runPromise(withHost(fake, fetchStories({ page: 2 })))
    await settle()
    expect(fake.calls.map(c => [c.name, c.args])).toEqual([["fetchStories", { page: 2 }]])
    fake.calls[0]!.done(true, [{ id: 1, title: "hi" }])
    expect(await p).toEqual([{ id: 1, title: "hi" }])
  })

  test("Err and undecodable results fail with HostCallError", async () => {
    const fake = new Fake()
    const failed = Effect.runPromise(Effect.flip(withHost(fake, fetchStories({ page: 1 }))))
    const bad = Effect.runPromise(Effect.flip(withHost(fake, fetchStories({ page: 1 }))))
    await settle()
    fake.calls[0]!.done(false, "offline")
    fake.calls[1]!.done(true, [{ id: "x" }])
    const e1 = await failed
    expect(e1).toBeInstanceOf(HostCallError)
    expect(e1.message).toBe("offline")
    expect((await bad).message).toContain("did not decode")
  })

  test("interrupting the fiber cancels the call", async () => {
    const fake = new Fake()
    const fiber = Effect.runFork(withHost(fake, RuneHostFn.call("slow")))
    await settle()
    expect(fake.calls[0]!.cancelled).toBe(false)
    await Effect.runPromise(Fiber.interrupt(fiber))
    expect(fake.calls[0]!.cancelled).toBe(true)
  })
})

describe("RuneLive", () => {
  test("setLive and drive set values without a commit", async () => {
    const fake = new Fake()
    await Effect.runPromise(withHost(fake, RuneLive.set("pulse", 0.5)))
    await Effect.runPromise(
      withHost(
        fake,
        Stream.runDrain(Stream.mapEffect(Stream.make(1, 2, 3), v => RuneLive.set("spin", v)))
      )
    )
    await Effect.runPromise(withHost(fake, RuneLive.set("nudge", [4, 5])))
    expect(fake.lives).toEqual([["pulse", 0.5], ["spin", 1], ["spin", 2], ["spin", 3], ["nudge", [4, 5]]])
    expect(fake.commits).toEqual([])
  })
})
