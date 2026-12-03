/**
 * Text ranges in read-only text (docs/DESIGN.md section 4.9): `h.text`'s `selectable` and
 * `highlights`, `kit.markdown`'s `highlights` and `find`, their `selection`, `highlightPress` and
 * `find` events, popovers on the selection or a highlight, and the scroll and clear Commands,
 * against a fake transport that plays the Rust side.
 */
import { Renderer, UiSchema } from "effect/ui"
import * as Schema from "effect/Schema"
import { describe, expect, test } from "bun:test"
import {
  type Commit,
  component,
  type Event,
  type NodeRecord,
  RuneApp,
  RuneCommand,
  type RuneNode,
  type TextHighlight
} from "../src/index.ts"

const Doc = Renderer.ref<RuneNode>("doc")
const SOURCE = "The **quick** fox."

const Message = UiSchema.TaggedEnum({
  Selected: { start: Schema.Number, end: Schema.Number, text: Schema.String },
  Cleared: {},
  Pressed: { id: Schema.String },
  Found: { count: Schema.Number },
  Next: {},
  Comment: {},
  Done: {}
})

const App = component({
  name: "Ranges",
  model: Schema.Struct({
    selection: Schema.NullOr(Schema.Struct({ start: Schema.Number, end: Schema.Number })),
    notes: Schema.Array(Schema.Struct({ start: Schema.Number, end: Schema.Number, id: Schema.String })),
    log: Schema.Array(Schema.String)
  }),
  message: Message
}).make({
  init: () => ({ selection: null, notes: [], log: [] }),
  update: {
    Selected: ({ model }, { end, start, text }) => ({
      ...model,
      selection: { start, end },
      log: [...model.log, `sel ${start}-${end} ${text}`]
    }),
    Cleared: ({ model }) => ({ ...model, selection: null, log: [...model.log, "cleared"] }),
    Pressed: ({ model }, { id }) => ({ ...model, log: [...model.log, `press ${id}`] }),
    Found: ({ model }, { count }) => ({ ...model, log: [...model.log, `found ${count}`] }),
    Next: $ => $.run(RuneCommand.scrollToHighlight(Doc, "find-1", () => Message.Done(), { block: "center" })),
    Comment: $ =>
      $.model.selection === null ? $.model : $.evolve({
        notes: [...$.model.notes, { ...$.model.selection, id: `n${$.model.notes.length}` }],
        selection: null
      }).run(RuneCommand.clearSelection(() => Message.Done())),
    Done: ({ model }) => model
  },
  view: (h, model) => {
    const notes: Array<TextHighlight> = model.notes.map(n => ({ ...n, tone: "info" }))
    return h.col.children(
      h.text.key("quote").selectable().highlights([{ start: 0, end: 3, id: "q", tone: "warning", current: true }])
        .on("selection", s => s === undefined ? Message.Cleared() : Message.Selected(s))
        .on("highlightPress", p => Message.Pressed(p))
        .children("One two"),
      h.text.key("plain").children("plain"),
      h.kit.markdown.key("doc").ref(Doc).prop("source", SOURCE).prop("highlights", notes)
        .prop("find", { query: "o", current: 0 })
        .on("selection", s => s === undefined ? Message.Cleared() : Message.Selected(s))
        .on("highlightPress", p => Message.Pressed(p))
        .on("find", f => Message.Found({ count: f.count })),
      h.kit.button.key("next").prop("label", "Next").on("press", Message.Next()),
      h.kit.button.key("comment").prop("label", "Comment").on("press", Message.Comment()),
      h.text.key("log").children(model.log.join(" | ")),
      model.selection === null ? null : h.popover.key("on-selection").anchor("doc").selection().placement("topStart")
        .children(h.text.children("Comment")),
      ...model.notes.map(n =>
        h.popover.key(`thread-${n.id}`).anchor("doc").highlight(n.id).children(h.text.children(n.id))
      )
    )
  }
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
  send(node: number, name: string, payload: unknown = null) {
    this.bridge.dispatch!({ id: this.nextEvent++, node, name, payload, rev: 0 })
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

const sel = (start: number, end: number, text: string) => ({ start, end, text, rect: [0, 0, 10, 10], backward: false })

describe("h.text ranges", () => {
  test("its record carries selectable and highlights; a plain text carries no props", async () => {
    const { rust, close } = await start()
    const quote = rust.byKey("quote")
    expect(quote.kind).toEqual({ _tag: "Text" })
    expect(quote.props).toEqual({
      selectable: true,
      highlights: [{ start: 0, end: 3, id: "q", tone: "warning", current: true }]
    })
    expect(quote.on).toEqual(["highlightPress", "selection"])
    expect(rust.byKey("plain").props).toEqual({})
    await close()
  })

  test("selection and highlightPress reach update", async () => {
    const { rust, close } = await start()
    const id = rust.byKey("quote").id
    rust.send(id, "selection", sel(4, 7, "two"))
    rust.send(id, "highlightPress", { id: "q" })
    rust.send(id, "selection", null)
    await settle()
    expect(rust.log()).toContain("sel 4-7 two | press q | cleared")
    await close()
  })
})

describe("kit.markdown ranges", () => {
  test("find, highlights and the selection popover; a comment becomes a highlight with its thread", async () => {
    const { rust, close } = await start()
    const doc = rust.byKey("doc")
    expect(doc.props).toMatchObject({ source: SOURCE, highlights: [], find: { query: "o", current: 0 } })
    expect(doc.on).toEqual(["find", "highlightPress", "selection"])
    rust.send(doc.id, "find", { query: "o", count: 3 })
    rust.send(doc.id, "selection", sel(4, 13, "quick"))
    await settle()
    expect(rust.log()).toBe("found 3 | sel 4-13 quick")
    expect(rust.byKey("on-selection").props).toEqual({ anchor: "doc", selection: true, placement: "topStart" })

    rust.send(rust.byKey("comment").id, "press")
    await settle()
    expect(rust.find("on-selection")).toBeUndefined()
    expect(rust.byKey("doc").props).toMatchObject({ highlights: [{ start: 4, end: 13, id: "n0", tone: "info" }] })
    expect(rust.byKey("thread-n0").props).toEqual({ anchor: "doc", highlight: "n0" })
    expect(rust.commits.flatMap(c => c.requests)).toEqual([{ _tag: "ClearSelection" }])
    await close()
  })

  test("scrollToHighlight names the node and the highlight", async () => {
    const { rust, close } = await start()
    rust.send(rust.byKey("next").id, "press")
    await settle()
    expect(rust.commits.flatMap(c => c.requests)).toEqual([
      { _tag: "ScrollToHighlight", node: rust.byKey("doc").id, id: "find-1", center: true }
    ])
    await close()
  })
})
