/**
 * `kit.textArea`, `h.popover` and the selection Commands (docs/DESIGN.md section 4.5), against a
 * fake transport that plays the Rust side.
 */
import { Renderer, UiSchema } from "effect/ui"
import * as Schema from "effect/Schema"
import { describe, expect, test } from "bun:test"
import { type Commit, component, type Event, type NodeRecord, RuneApp, RuneCommand, type RuneNode } from "../src/index.ts"

const Area = Renderer.ref<RuneNode>("area")

const Message = UiSchema.TaggedEnum({
  Typed: { text: Schema.String },
  Selected: { anchor: Schema.Number, focus: Schema.Number },
  Submitted: {},
  Pasted: { what: Schema.String },
  Dropped: { files: Schema.Array(Schema.String) },
  Key: { key: Schema.String },
  Complete: {},
  Select: {},
  Done: { found: Schema.Boolean }
})

const App = component({
  name: "Composer",
  model: Schema.Struct({
    text: Schema.String,
    sel: Schema.Array(Schema.Number),
    log: Schema.Array(Schema.String)
  }),
  message: Message
}).make({
  init: () => ({ text: "", sel: [0, 0], log: [] }),
  update: {
    Typed: ({ model }, { text }) => ({ ...model, text }),
    Selected: ({ model }, { anchor, focus }) => ({ ...model, sel: [anchor, focus] }),
    Submitted: ({ model }) => ({ ...model, log: [...model.log, "submit"] }),
    Pasted: ({ model }, { what }) => ({ ...model, log: [...model.log, what] }),
    Dropped: ({ model }, { files }) => ({ ...model, log: [...model.log, ...files] }),
    Key: ({ model }, { key }) => ({ ...model, log: [...model.log, key] }),
    Complete: $ => $.run(RuneCommand.insertText(Area, "@ada ", r => Message.Done(r), { from: 3, to: 5 })),
    Select: $ => $.run(RuneCommand.setSelection(Area, { anchor: 0, focus: 2 }, r => Message.Done(r))),
    Done: ({ model }) => model
  },
  view: (h, model) =>
    h.col.children(
      h.kit.textArea
        .key("area")
        .ref(Area)
        .prop("value", model.text)
        .prop("rows", 1)
        .prop("maxRows", 6)
        .prop("submitKeys", ["mod+enter", "mod+s"])
        .on("change", text => Message.Typed({ text }))
        .on("selection", s => Message.Selected(s))
        .on("submit", Message.Submitted())
        .on("paste", p => Message.Pasted({ what: p.image === undefined ? p.files.join(",") : `png ${p.image.width}x${p.image.height}` }))
        .on("drop", d => Message.Dropped({ files: d.files })),
      h.text.key("log").children(model.log.join(" ")),
      h.kit.button.key("complete").prop("label", "Complete").on("press", Message.Complete()),
      h.kit.button.key("select").prop("label", "Select").on("press", Message.Select()),
      ...(model.text.includes("@") ?
        [
          h.popover.key("pop").anchor("area").caret().placement("topStart").gap(6).width(160)
            .on("key", key => Message.Key({ key }))
            .children(h.text.key("ada").children("ada"))
        ] :
        [])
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

  find(key: string): NodeRecord | undefined {
    for (const rec of this.nodes.values()) if (rec.key === key) return rec
    return undefined
  }
  byKey(key: string): NodeRecord {
    const rec = this.find(key)
    if (rec === undefined) throw new Error(`no node with key ${key}`)
    return rec
  }
  send(node: number, name: string, payload: unknown = null, rev = 0) {
    this.bridge.dispatch!({ id: this.nextEvent++, node, name, payload, rev })
  }
  log(): string {
    const log = this.byKey("log")
    return this.nodes.get(log.children[0]!)?.text ?? log.text ?? ""
  }
}

const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise(r => setTimeout(r, 0))
}

const start = async () => {
  const rust = new FakeRust()
  const close = RuneApp.runWith(rust.transport, App, {}, rust.bridge)
  await settle()
  return { rust, close }
}

describe("kit.textArea", () => {
  test("its record names the view, its props and every event it listens to", async () => {
    const { rust, close } = await start()
    const area = rust.byKey("area")
    expect(area.kind).toEqual({ _tag: "Registered", name: "kit.textArea" })
    expect(area.props).toEqual({ value: "", rows: 1, maxRows: 6, submitKeys: ["mod+enter", "mod+s"] })
    expect(area.on).toEqual(["change", "drop", "paste", "selection", "submit"])
    await close()
  })

  test("change is controlled; selection, submit, paste and drop reach update", async () => {
    const { rust, close } = await start()
    const id = rust.byKey("area").id
    rust.send(id, "change", "hi\nthere", 1)
    rust.send(id, "selection", { anchor: 2, focus: 8 })
    rust.send(id, "submit")
    rust.send(id, "paste", { image: { png: "iVBORw0KGgo=", width: 2, height: 1 }, files: [] })
    rust.send(id, "paste", { files: ["/tmp/a.txt"] })
    rust.send(id, "drop", { files: ["/tmp/b.png"] })
    await settle()
    expect(rust.byKey("area").props).toMatchObject({ value: "hi\nthere" })
    expect(rust.byKey("area").rev).toBe(1)
    expect(rust.log()).toBe("submit png 2x1 /tmp/a.txt /tmp/b.png")
    await close()
  })
})

describe("selection Commands", () => {
  test("insertText and setSelection name the input and carry UTF-16 offsets", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("complete").id, "press")
    await settle()
    rust.send(rust.byKey("select").id, "press")
    await settle()
    const id = rust.byKey("area").id
    expect(rust.commits.flatMap(c => c.requests)).toEqual([
      { _tag: "InsertText", node: id, text: "@ada ", from: 3, to: 5 },
      { _tag: "SetSelection", node: id, anchor: 0, focus: 2 }
    ])
    await close()
  })
})

describe("h.popover", () => {
  test("is a Popover node with its props, open while mounted, and sends key", async () => {
    const { rust, close } = await start()
    expect(rust.find("pop")).toBeUndefined()
    rust.send(rust.byKey("area").id, "change", "hi @", 1)
    await settle()
    const pop = rust.byKey("pop")
    expect(pop.kind).toEqual({ _tag: "Popover" })
    expect(pop.props).toEqual({ anchor: "area", caret: true, placement: "topStart", gap: 6, width: 160 })
    expect(pop.on).toEqual(["key"])
    expect(pop.children).toEqual([rust.byKey("ada").id])
    rust.send(pop.id, "key", "down")
    rust.send(pop.id, "key", "escape")
    await settle()
    expect(rust.log()).toBe("down escape")
    rust.send(rust.byKey("area").id, "change", "hi", 2)
    await settle()
    expect(rust.find("pop")).toBeUndefined()
    await close()
  })
})
