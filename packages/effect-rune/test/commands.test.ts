/**
 * Shortcuts and menus (docs/DESIGN.md section 4.8) through the adapter: the records a component
 * declaring them commits, and `fire`/`select` coming back as messages. The keys themselves are
 * Rust's (crates/effect-rune/tests/commands.rs).
 */
import { UiSchema } from "effect/ui"
import * as Schema from "effect/Schema"
import { describe, expect, test } from "bun:test"
import { type Chord, type Commit, component, type Event, type NodeRecord, RuneApp } from "../src/index.ts"

const Message = UiSchema.TaggedEnum({
  Find: {},
  Run: {},
  ToggleSearch: {}
})

const App = component({
  name: "Commands",
  model: Schema.Struct({ finds: Schema.Number, runs: Schema.Number, searching: Schema.Boolean }),
  message: Message
}).make({
  init: () => ({ finds: 0, runs: 0, searching: false }),
  update: {
    Find: ({ model }) => ({ ...model, finds: model.finds + 1 }),
    Run: ({ model }) => ({ ...model, runs: model.runs + 1 }),
    ToggleSearch: ({ model }) => ({ ...model, searching: !model.searching })
  },
  view: (h, model) =>
    h.col.children(
      h.text.key("count").children(`${model.finds} ${model.runs}`),
      h.menu.key("file").title("File").children(
        h.menuItem.key("run").label("Run").keys("mod+r").on("select", Message.Run()),
        h.menuSeparator,
        h.menuItem.key("search").label("Search").keys("mod+shift+f").checked(model.searching)
          .on("select", Message.ToggleSearch()),
        h.menu.title("Window").children(h.menuItem.role("minimize"))
      ),
      model.searching
        ? h.col.key("pane").children(
          h.shortcut.key("find").keys(["mod+f", "f3"], { mac: "mod+g" }).scope("focusWithin")
            .on("fire", Message.Find())
        )
        : null
    )
})

// Typed chords: modifiers in order, then one key.
const good: Array<Chord> = ["mod+f", "mod+shift+f", "mod+alt+m", "f5", "escape", "mod++"]
// @ts-expect-error: modifiers out of order
const bad: Chord = "shift+mod+f"
// @ts-expect-error: not a key
const typo: Chord = "mod+enterr"

const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise(r => setTimeout(r, 0))
}

const start = async () => {
  const nodes = new Map<number, NodeRecord>()
  const bridge: { dispatch: ((e: Event) => void) | undefined; close: (() => Promise<void>) | undefined } = {
    dispatch: undefined,
    close: undefined
  }
  const transport = {
    hello: () => {},
    commit: (c: Commit) => {
      const commit = JSON.parse(JSON.stringify(c)) as Commit
      for (const id of commit.drop) nodes.delete(id)
      for (const rec of commit.upsert) nodes.set(rec.id, rec)
    }
  }
  const close = RuneApp.runWith(transport, App, {}, bridge)
  await settle()
  const byKey = (key: string) => [...nodes.values()].find(r => r.key === key)
  let next = 1
  const send = (key: string, name: string) =>
    bridge.dispatch!({ id: next++, node: byKey(key)!.id, name, payload: null, rev: 0 })
  return { nodes, byKey, send, close }
}

describe("commands", () => {
  test("menus and items commit their kinds, props and events", async () => {
    expect(good.length + bad.length + typo.length).toBeGreaterThan(0)
    const { nodes, byKey, close } = await start()
    const file = byKey("file")!
    expect(file.kind).toEqual({ _tag: "Menu" })
    expect(file.props).toEqual({ title: "File" })
    expect(file.children.map(c => nodes.get(c)!.kind._tag)).toEqual(["MenuItem", "MenuSeparator", "MenuItem", "Menu"])
    const run = byKey("run")!
    expect(run.props).toEqual({ label: "Run", keys: "mod+r" })
    expect(run.on).toEqual(["select"])
    const role = nodes.get(nodes.get(file.children[3]!)!.children[0]!)!
    expect(role.props).toEqual({ role: "minimize" })
    expect(byKey("find")).toBeUndefined()
    await close()
  })

  test("select and fire come back as messages; state mounts the scoped shortcut", async () => {
    const { byKey, send, nodes, close } = await start()
    send("run", "select")
    await settle()
    expect(nodes.get(byKey("count")!.children[0]!)!.text).toBe("0 1")
    send("search", "select")
    await settle()
    expect(byKey("search")!.props).toMatchObject({ checked: true })
    const find = byKey("find")!
    expect(find.kind).toEqual({ _tag: "Shortcut" })
    expect(find.props).toEqual({ keys: ["mod+f", "f3"], platforms: { mac: "mod+g" }, scope: "focusWithin" })
    expect(find.on).toEqual(["fire"])
    send("find", "fire")
    await settle()
    expect(nodes.get(byKey("count")!.children[0]!)!.text).toBe("1 1")
    await close()
  })
})
