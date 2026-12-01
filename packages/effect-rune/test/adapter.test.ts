/**
 * The adapter against a fake transport: what a real `@effect/ui` mount sends, and how events
 * come back. Plays the Rust side: keeps a mirror of the node table built from commits.
 */
import * as Command from "@effect/ui/Command"
import * as UiSchema from "@effect/ui/UiSchema"
import * as Duration from "effect/Duration"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import { describe, expect, test } from "bun:test"
import {
  type Commit,
  component,
  type Event,
  type Hello,
  makeAdapter,
  type NodeRecord,
  PROTOCOL_VERSION,
  RuneApp
} from "../src/index.ts"

const Message = UiSchema.TaggedEnum({
  Increment: {},
  Toggle: { on: Schema.Boolean },
  Later: {},
  Hide: {}
})

const Later = Command.make(
  "test/Later",
  { args: {} },
  // Long enough that `settle()` is done before it fires: Windows timers tick at ~15.6 ms, so
  // settle's five `setTimeout(0)`s can take ~80 ms there.
  () => Effect.sleep(Duration.millis(250)).pipe(Effect.as(Message.Increment()))
)

const Counter = component({
  name: "Counter",
  model: Schema.Struct({ count: Schema.Number, on: Schema.Boolean, shown: Schema.Boolean }),
  message: Message
}).make({
  init: () => ({ count: 0, on: false, shown: true }),
  update: {
    Increment: ({ model }) => ({ ...model, count: model.count + 1 }),
    Toggle: ({ model }, { on }) => ({ ...model, on }),
    Later: $ => $.run(Later.make({})),
    Hide: ({ model }) => ({ ...model, shown: false })
  },
  view: (h, model) =>
    h.col.style({ gap: 8 }).children(
      h.text.key("count").children(`Count: ${model.count}`),
      h.kit.button.key("inc").prop("label", "Add").on("press", Message.Increment()),
      h.kit.button.key("later").prop("label", "Later").on("press", Message.Later()),
      h.kit.toggle.key("on").prop("checked", model.on).on("change", on => Message.Toggle({ on })),
      model.shown
        ? h.row.key("extra").children(h.text("a"), h.spacer, h.kit.button.key("hide").prop("label", "Hide").on("press", Message.Hide()))
        : null
    )
})

/** The Rust side, in miniature: applies commits to a node table, as `EffectView::apply` does. */
class FakeRust {
  readonly hellos: Array<Hello> = []
  readonly commits: Array<Commit> = []
  readonly nodes = new Map<number, NodeRecord>()
  readonly transport = {
    hello: (h: Hello) => void this.hellos.push(h),
    commit: (c: Commit) => {
      // Through JSON, as the real bridge goes through serde.
      const commit = JSON.parse(JSON.stringify(c)) as Commit
      this.commits.push(commit)
      for (const id of commit.drop) this.nodes.delete(id)
      for (const rec of commit.upsert) this.nodes.set(rec.id, rec)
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

  /** The text a node shows: its own, or its text children's joined. */
  textOf(rec: NodeRecord): string {
    return rec.text ?? rec.children.map(c => this.nodes.get(c)?.text ?? "").join("")
  }

  send(node: number, name: string, payload: unknown = null): number {
    const id = this.nextEvent++
    this.bridge.dispatch!({ id, node, name, payload, rev: 0 })
    return id
  }

  /** Every node reachable from the root has a record, and nothing else does. */
  assertConsistent() {
    const seen = new Set<number>()
    const walk = (id: number) => {
      const rec = this.nodes.get(id)
      expect(rec).toBeDefined()
      seen.add(id)
      for (const c of rec!.children) walk(c)
    }
    walk(0)
    expect([...this.nodes.keys()].sort()).toEqual([...seen].sort())
  }
}

const settle = async (ms = 0) => {
  for (let i = 0; i < 5; i++) await new Promise(r => setTimeout(r, ms))
}

const start = async () => {
  const rust = new FakeRust()
  const close = RuneApp.runWith(rust.transport, Counter, {}, rust.bridge)
  await settle()
  return { rust, close }
}

describe("adapter", () => {
  test("hello comes first, then one commit with the whole tree", async () => {
    const { rust, close } = await start()
    expect(rust.hellos).toEqual([{ protocol: PROTOCOL_VERSION, adapter: "0.0.0" }])
    expect(rust.commits.length).toBe(1)
    const first = rust.commits[0]!
    expect(first.seq).toBe(1)
    expect(first.drop).toEqual([])
    expect(first.repliesTo).toBeUndefined()
    rust.assertConsistent()
    const root = rust.nodes.get(0)!
    expect(root.kind).toEqual({ _tag: "Root" })
    const col = rust.nodes.get(root.children[0]!)!
    expect(col.kind).toEqual({ _tag: "Col" })
    expect(col.style).toEqual({ gap: 8 })
    expect(rust.textOf(rust.byKey("count"))).toBe("Count: 0")
    const inc = rust.byKey("inc")
    expect(inc.kind).toEqual({ _tag: "Registered", name: "kit.button" })
    expect(inc.props).toEqual({ label: "Add" })
    expect(inc.on).toEqual(["press"])
    // Layout nodes carry no props.
    expect(col.props).toBeNull()
    await close()
  })

  test("a press sends a commit that replies to it and holds only what changed", async () => {
    const { rust, close } = await start()
    const count = rust.byKey("count")
    const textNode = count.children[0]!
    const id = rust.send(rust.byKey("inc").id, "press")
    await settle()
    expect(rust.commits.length).toBe(2)
    const c = rust.commits[1]!
    expect(c.seq).toBe(2)
    expect(c.repliesTo).toBe(id)
    expect(c.upsert.map(r => r.id)).toEqual([textNode])
    expect(rust.textOf(rust.byKey("count"))).toBe("Count: 1")
    rust.assertConsistent()
    await close()
  })

  test("controlled toggle: a change comes back as the Model's value", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("on").id, "change", true)
    await settle()
    expect(rust.byKey("on").props).toEqual({ checked: true })
    await close()
  })

  test("removing a subtree drops every node in it", async () => {
    const { rust, close } = await start()
    const extra = rust.byKey("extra")
    const inside: Array<number> = []
    const walk = (id: number): void => {
      inside.push(id)
      rust.nodes.get(id)!.children.forEach(walk)
    }
    walk(extra.id)
    rust.send(rust.byKey("hide").id, "press")
    await settle()
    const c = rust.commits.at(-1)!
    expect([...c.drop].sort()).toEqual([...inside].sort())
    rust.assertConsistent()
    await close()
  })

  test("a command's timer fires and its result commits", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("later").id, "press")
    await settle()
    expect(rust.textOf(rust.byKey("count"))).toBe("Count: 0")
    const deadline = Date.now() + 2000
    while (rust.textOf(rust.byKey("count")) === "Count: 0" && Date.now() < deadline) await settle(10)
    expect(rust.textOf(rust.byKey("count"))).toBe("Count: 1")
    await close()
  })

  test("events for unknown nodes or names are reported, not thrown", async () => {
    const stray: Array<Event> = []
    const rust = new FakeRust()
    const adapter = makeAdapter(rust.transport, { onStrayEvent: e => void stray.push(e) })
    adapter.dispatch({ id: 1, node: 42, name: "press", payload: null, rev: 0 })
    expect(stray.map(e => e.node)).toEqual([42])
  })

  test("close interrupts the app; later commits stop", async () => {
    const { rust, close } = await start()
    await close()
    const n = rust.commits.length
    await settle()
    expect(rust.commits.length).toBe(n)
  })
})

describe("host", () => {
  test("rejects unknown tags, attributes and props on layout tags", () => {
    const { host } = makeAdapter({ hello() {}, commit() {} })
    expect(() => host.createElement("div")).toThrow(/unknown element/)
    const row = host.createElement("row")
    expect(() => host.setAttr(row, "class", "x")).toThrow(/no attribute/)
    expect(() => host.setProp(row, "label", "x")).toThrow(/no prop/)
  })

  test("a node moved between parents is not dropped", () => {
    const commits: Array<Commit> = []
    const a = makeAdapter({ hello() {}, commit: c => void commits.push(c) })
    const { host, root } = a
    const p1 = host.createElement("row"), p2 = host.createElement("col"), t = host.createText("x")
    host.insertBefore(root, p1, undefined)
    host.insertBefore(root, p2, undefined)
    host.insertBefore(p1, t, undefined)
    a.commit()
    host.remove(t)
    host.insertBefore(p2, t, undefined)
    a.commit()
    const last = commits.at(-1)!
    expect(last.drop).toEqual([])
    expect(last.upsert.find(r => r.id === p2.id)!.children).toEqual([t.id])
    expect(last.upsert.find(r => r.id === p1.id)!.children).toEqual([])
  })

  test("nothing changed, nothing sent", () => {
    const commits: Array<Commit> = []
    const a = makeAdapter({ hello() {}, commit: c => void commits.push(c) })
    a.commit()
    a.commit()
    expect(commits.length).toBe(1)
  })
})
