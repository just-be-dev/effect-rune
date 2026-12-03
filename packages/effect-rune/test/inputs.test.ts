/**
 * Text fields across the thread (docs/DESIGN.md section 4.3), focus and scroll requests, and
 * `defineRuneView`, against a fake transport that plays the Rust side.
 */
import { Renderer, UiSchema } from "effect/ui"
import * as Schema from "effect/Schema"
import { describe, expect, test } from "bun:test"
import {
  type Commit,
  component,
  defineRuneContainer,
  defineRuneView,
  type Event,
  type NodeRecord,
  RuneApp,
  RuneCommand,
  type RuneNode
} from "../src/index.ts"

const Name = Renderer.ref<RuneNode>("name")
const Log = Renderer.ref<RuneNode>("log")

const Message = UiSchema.TaggedEnum({
  Typed: { text: Schema.String },
  Submitted: {},
  Focus: {},
  Focused: { found: Schema.Boolean },
  Bottom: {},
  Picked: { index: Schema.Number },
  Missing: {}
})

const Picked = Schema.TaggedStruct("Selected", { index: Schema.Number })
const PresetPicker = defineRuneView<{ options: ReadonlyArray<string>; selected: number }, typeof Picked.Type>(
  "PresetPicker",
  { event: Picked }
)
const Card = defineRuneContainer<{ title: string }>("Card")
const Gone = Renderer.ref<RuneNode>("gone")

const Form = component({
  name: "Form",
  model: Schema.Struct({
    name: Schema.String,
    submitted: Schema.Number,
    focused: Schema.Array(Schema.Boolean),
    picked: Schema.Number
  }),
  message: Message
}).make({
  init: () => ({ name: "", submitted: 0, focused: [], picked: 0 }),
  update: {
    // A Model that caps the name at 5 characters and upper-cases it.
    Typed: ({ model }, { text }) => ({ ...model, name: text.slice(0, 5).toUpperCase() }),
    Submitted: ({ model }) => ({ ...model, submitted: model.submitted + 1 }),
    Focus: $ => $.run(RuneCommand.focus(Name, r => Message.Focused(r), { ring: true })),
    Focused: ({ model }, { found }) => ({ ...model, focused: [...model.focused, found] }),
    Bottom: $ => $.run(RuneCommand.scrollToBottom(Log, r => Message.Focused(r))),
    Missing: $ => $.run(RuneCommand.focus(Gone, r => Message.Focused(r))),
    Picked: ({ model }, { index }) => ({ ...model, picked: index })
  },
  view: (h, model) =>
    h.col.children(
      h.kit.textField
        .key("name")
        .ref(Name)
        .prop("value", model.name)
        .prop("placeholder", "Name")
        .on("change", text => Message.Typed({ text }))
        .on("submit", Message.Submitted()),
      h.col.key("log").ref(Log).style({ scroll: "y" }).children(h.text(`Submitted ${model.submitted}`)),
      h.kit.button.key("focus").prop("label", "Focus").on("press", Message.Focus()),
      h.kit.button.key("bottom").prop("label", "Bottom").on("press", Message.Bottom()),
      h.kit.button.key("missing").prop("label", "Missing").on("press", Message.Missing()),
      Card<typeof Message.Type>({ title: "Presets" }).key("card").children(
        PresetPicker({ options: ["S", "L"], selected: model.picked }, ev => Message.Picked({ index: ev.index }))
          .key("picker")
      )
    )
})

class FakeRust {
  readonly commits: Array<Commit> = []
  readonly nodes = new Map<number, NodeRecord>()
  readonly transport = {
    hello: () => {},
    commit: (c: Commit) => {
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

  send(node: number, name: string, payload: unknown = null, rev = 0): number {
    const id = this.nextEvent++
    this.bridge.dispatch!({ id, node, name, payload, rev })
    return id
  }
}

const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise(r => setTimeout(r, 0))
}

const start = async () => {
  const rust = new FakeRust()
  const close = RuneApp.runWith(rust.transport, Form, {}, rust.bridge)
  await settle()
  return { rust, close }
}

describe("text field", () => {
  test("each change is answered by a record carrying its revision and the Model's value", async () => {
    const { rust, close } = await start()
    const field = rust.byKey("name")
    expect(field.props).toEqual({ value: "", placeholder: "Name" })
    expect(field.on.sort()).toEqual(["change", "submit"])
    expect(field.rev).toBe(0)
    rust.send(field.id, "change", "ab", 1)
    await settle()
    expect(rust.byKey("name").props).toMatchObject({ value: "AB" })
    expect(rust.byKey("name").rev).toBe(1)
    await close()
  })

  test("an edit the Model rejects still gets an answer, with the old value", async () => {
    const { rust, close } = await start()
    const field = rust.byKey("name")
    rust.send(field.id, "change", "abcde", 1)
    await settle()
    expect(rust.byKey("name").props).toMatchObject({ value: "ABCDE" })
    const before = rust.commits.length
    // Over the cap: the Model's value does not change, but Rust must learn rev 2 was seen.
    const id = rust.send(field.id, "change", "abcdef", 2)
    await settle()
    expect(rust.commits.length).toBe(before + 1)
    const reply = rust.commits.at(-1)!
    expect(reply.repliesTo).toBe(id)
    const rec = reply.upsert.find(r => r.id === field.id)!
    expect(rec.rev).toBe(2)
    expect(rec.props).toMatchObject({ value: "ABCDE" })
    await close()
  })

  test("a burst of changes answers with the latest revision", async () => {
    const { rust, close } = await start()
    const field = rust.byKey("name")
    rust.send(field.id, "change", "a", 1)
    rust.send(field.id, "change", "ab", 2)
    rust.send(field.id, "change", "abc", 3)
    await settle()
    const last = rust.byKey("name")
    expect(last.rev).toBe(3)
    expect(last.props).toMatchObject({ value: "ABC" })
    // Every commit's revision is at least the one before: never back in time.
    const revs = rust.commits.flatMap(c => c.upsert.filter(r => r.id === field.id).map(r => r.rev))
    expect(revs).toEqual([...revs].sort((a, b) => a - b))
    await close()
  })

  test("a stale revision does not lower the node's", async () => {
    const { rust, close } = await start()
    const field = rust.byKey("name")
    rust.send(field.id, "change", "abc", 3)
    await settle()
    rust.send(field.id, "change", "ab", 2)
    await settle()
    expect(rust.byKey("name").rev).toBe(3)
    await close()
  })

  test("submit is a unit event", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("name").id, "submit")
    await settle()
    expect(rust.byKey("log").children.length).toBe(1)
    const t = rust.nodes.get(rust.byKey("log").children[0]!)!
    expect(rust.nodes.get(t.children[0]!)?.text ?? t.text).toBe("Submitted 1")
    await close()
  })
})

describe("requests", () => {
  test("focus resolves the ref after the commit and sends a Focus request", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("focus").id, "press")
    await settle()
    const requests = rust.commits.flatMap(c => c.requests)
    expect(requests).toEqual([{ _tag: "Focus", node: rust.byKey("name").id, ring: true }])
    await close()
  })

  test("scrollToBottom names the scroll container", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("bottom").id, "press")
    await settle()
    const requests = rust.commits.flatMap(c => c.requests)
    expect(requests).toEqual([{ _tag: "ScrollToBottom", node: rust.byKey("log").id }])
    await close()
  })

  test("a ref that is not rendered reports found: false and sends nothing", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("missing").id, "press")
    await settle()
    expect(rust.commits.flatMap(c => c.requests)).toEqual([])
    await close()
  })
})

describe("defineRuneView", () => {
  test("registered views carry their name and props; containers keep children", async () => {
    const { rust, close } = await start()
    const card = rust.byKey("card")
    expect(card.kind).toEqual({ _tag: "Registered", name: "Card" })
    expect(card.props).toEqual({ title: "Presets" })
    const picker = rust.byKey("picker")
    expect(card.children).toEqual([picker.id])
    expect(picker.kind).toEqual({ _tag: "Registered", name: "PresetPicker" })
    expect(picker.props).toEqual({ options: ["S", "L"], selected: 0 })
    expect(picker.on).toEqual(["event"])
    await close()
  })

  test("events are decoded with the view's schema", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("picker").id, "event", { _tag: "Selected", index: 1 })
    await settle()
    expect(rust.byKey("picker").props).toMatchObject({ selected: 1 })
    await close()
  })
})

// Types only (checked by `tsc`, `bun run check`): colors are Kit tokens or hex, and `wrap` is a
// flag or a text mode. An unknown token is a compile error.
import type { Style } from "../src/protocol/index.ts"
describe("Style types", () => {
  test("colors and wrap", () => {
    const ok: Array<Style> = [
      { color: "muted", fill: "layer02", borderColor: "#ff00aa", wrap: "anywhere" },
      { wrap: true },
      { wrap: "none", lines: 2 }
    ]
    // @ts-expect-error "fg" is not a Kit token
    const bad: Style = { color: "fg" }
    // @ts-expect-error "rgb(...)" is not accepted
    const rgb: Style = { fill: "rgb(1,2,3)" }
    // @ts-expect-error unknown wrap mode
    const mode: Style = { wrap: "char" }
    expect(ok.length + [bad, rgb, mode].length).toBe(6)
  })
})
