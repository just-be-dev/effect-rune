/**
 * The M4 demo: a todo list with no Rust. `effect-rune run main.ts` bundles it and runs it in the
 * prebuilt runner. Todos persist in the app's data folder through the runner's `RuneFiles`
 * service; rows slide in and fade out; the footer shows the file and opens it in Finder. Ticking
 * the last open todo posts a notification (`RuneNotify`; on macOS only once packaged with
 * `effect-rune package`).
 *
 * Commands (docs/DESIGN.md section 4.8): a Todos menu with key equivalents (⌘N new todo, ⌘1–3
 * filter, ⇧⌘⌫ clear done, ⌥⌘R show file) whose enabled and checked states follow the Model, an
 * Edit menu of standard roles, and Escape scoped to the draft field to clear it.
 */
import { Command, Renderer, UiSchema } from "effect/ui"
import { type Chord, component, RuneCommand, RuneFiles, RuneNotify, type RuneNode, RuneShell } from "@just-be/effect-rune"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"

export const Todo = Schema.Struct({ id: Schema.Number, text: Schema.String, done: Schema.Boolean })
export type Todo = typeof Todo.Type

const Filter = Schema.Literals(["all", "active", "done"])
type Filter = typeof Filter.Type
const FILTERS: ReadonlyArray<Filter> = ["all", "active", "done"]
const FILTER_KEYS: Readonly<Record<Filter, Chord>> = { all: "mod+1", active: "mod+2", done: "mod+3" }

const Draft = Renderer.ref<RuneNode>("draft")

export const Message = UiSchema.TaggedEnum({
  Loaded: { file: Schema.String, todos: Schema.Array(Todo) },
  Failed: { message: Schema.String },
  Saved: {},
  Typed: { text: Schema.String },
  Added: {},
  Toggled: { id: Schema.Number, done: Schema.Boolean },
  Removed: { id: Schema.Number },
  ClearedDone: {},
  Filtered: { filter: Filter },
  Reveal: {},
  NewTodo: {},
  ClearedDraft: {},
  Focused: { found: Schema.Boolean }
})

const Saved = Schema.Struct({ todos: Schema.Array(Todo) })

/** Reads the todos file in the app's data folder (none yet: an empty list). */
export const Load = Command.make("todo/Load", { args: {} }, () =>
  Effect.gen(function*() {
    const { data } = yield* RuneFiles.dirs()
    const file = `${data}/todos.json`
    const todos = (yield* RuneFiles.exists(file)) ? (yield* RuneFiles.readJson(file, Saved)).todos : []
    return Message.Loaded({ file, todos })
  }).pipe(Effect.catch(e => Effect.succeed(Message.Failed({ message: e.message })))))

/** Writes the list back (atomically, on the runner's side). */
export const Save = Command.make(
  "todo/Save",
  { args: { file: Schema.String, todos: Schema.Array(Todo) } },
  ({ file, todos }) =>
    RuneFiles.writeJson(file, { todos }).pipe(
      Effect.as(Message.Saved()),
      Effect.catch(e => Effect.succeed(Message.Failed({ message: e.message })))
    )
)

export const Reveal = Command.make(
  "todo/Reveal",
  { args: { file: Schema.String } },
  ({ file }) =>
    RuneShell.openPath(file.slice(0, file.lastIndexOf("/"))).pipe(
      Effect.as(Message.Saved()),
      Effect.catch(e => Effect.succeed(Message.Failed({ message: e.message })))
    )
)

/** "All done": the system notification for ticking the last open todo (a no-op where the app cannot notify). */
export const Celebrate = Command.make(
  "todo/Celebrate",
  { args: { count: Schema.Number } },
  ({ count }) =>
    RuneNotify.post({
      id: "all-done",
      title: "All done",
      body: `You finished all ${count} ${count === 1 ? "todo" : "todos"}.`
    }).pipe(
      Effect.as(Message.Saved()),
      Effect.catch(() => Effect.succeed(Message.Saved()))
    )
)

const Model = Schema.Struct({
  file: Schema.String,
  todos: Schema.Array(Todo),
  draft: Schema.String,
  filter: Filter,
  loaded: Schema.Boolean,
  error: Schema.String
})
type Model = typeof Model.Type

const nextId = (todos: ReadonlyArray<Todo>) => todos.reduce((n, t) => Math.max(n, t.id), 0) + 1
const shown = (m: Model) =>
  m.todos.filter(t => (m.filter === "all" ? true : m.filter === "done" ? t.done : !t.done))

export const TodoApp = component({
  name: "TodoApp",
  model: Model,
  message: Message
}).make({
  init: $ =>
    $.set({ file: "", todos: [], draft: "", filter: "all", loaded: false, error: "" }).run(Load.make({})),
  update: {
    Loaded: ($, { file, todos }) => $.evolve({ file, todos, loaded: true }).viewTransition(["instant"]),
    Failed: ({ model }, { message }) => ({ ...model, loaded: true, error: message }),
    Saved: ({ model }) => model,
    Typed: ({ model }, { text }) => ({ ...model, draft: text }),
    Added: $ => {
      const text = $.model.draft.trim()
      if (text === "" || !$.model.loaded) return $.model
      const todos = [...$.model.todos, { id: nextId($.model.todos), text, done: false }]
      return $.evolve({ todos, draft: "", filter: $.model.filter === "done" ? "all" : $.model.filter })
        .run(Save.make({ file: $.model.file, todos }))
    },
    Toggled: ($, { done, id }) => {
      const todos = $.model.todos.map(t => (t.id === id ? { ...t, done } : t))
      const next = $.evolve({ todos }).run(Save.make({ file: $.model.file, todos }))
      return done && todos.every(t => t.done) ? next.run(Celebrate.make({ count: todos.length })) : next
    },
    Removed: ($, { id }) => {
      const todos = $.model.todos.filter(t => t.id !== id)
      return $.evolve({ todos }).viewTransition().run(Save.make({ file: $.model.file, todos }))
    },
    ClearedDone: $ => {
      const todos = $.model.todos.filter(t => !t.done)
      return $.evolve({ todos }).viewTransition().run(Save.make({ file: $.model.file, todos }))
    },
    Filtered: ($, { filter }) => $.evolve({ filter }).viewTransition(),
    Reveal: $ => $.model.file === "" ? $.model : $.run(Reveal.make({ file: $.model.file })),
    NewTodo: $ => $.run(RuneCommand.focus(Draft, r => Message.Focused(r))),
    ClearedDraft: ({ model }) => ({ ...model, draft: "" }),
    Focused: ({ model }) => model
  },
  view: (h, model) => {
    const left = model.todos.filter(t => !t.done).length
    const done = model.todos.length - left
    const row = (t: Todo) =>
      h.row
        .key(`todo-${t.id}`)
        .style({ w: "full", gap: 12, px: 12, py: 8, align: "center", radius: 8, fill: "card", enter: "slide-down fade", exit: "fade", layout: true })
        .children(
          // The switch's label is the todo: the switch's accessible name, and a click target.
          h.box.key(`item-${t.id}`).style({ grow: 1, shrink: true, opacity: t.done ? 0.45 : 1 }).children(
            h.kit.toggle.key(`done-${t.id}`).prop("checked", t.done).prop("label", t.text)
              .on("change", on => Message.Toggled({ id: t.id, done: on }))
          ),
          h.kit.button.key(`remove-${t.id}`).prop("label", "Delete").prop("variant", "ghost")
            .on("press", Message.Removed({ id: t.id }))
        )
    const items = shown(model)
    const menus = [
      h.menu.title("Todos").children(
        h.menuItem.key("menu-new").label("New Todo").keys("mod+n").disabled(!model.loaded)
          .on("select", Message.NewTodo()),
        h.menuSeparator,
        ...FILTERS.map(f =>
          h.menuItem.key(`menu-filter-${f}`).label(`Show ${f[0]!.toUpperCase() + f.slice(1)}`)
            .keys(FILTER_KEYS[f]).checked(model.filter === f).on("select", Message.Filtered({ filter: f }))
        ),
        h.menuSeparator,
        h.menuItem.key("menu-clear").label("Clear Done").keys("mod+shift+backspace").disabled(done === 0)
          .on("select", Message.ClearedDone()),
        h.menuItem.key("menu-reveal").label("Show File").keys("mod+alt+r").disabled(model.file === "")
          .on("select", Message.Reveal())
      ),
      // Standard items: on macOS the system's Edit menu already has them, so they add nothing there.
      h.menu.title("Edit").children(
        h.menuItem.role("undo"),
        h.menuItem.role("redo"),
        h.menuSeparator,
        h.menuItem.role("cut"),
        h.menuItem.role("copy"),
        h.menuItem.role("paste"),
        h.menuItem.role("selectAll")
      )
    ]
    return h.col.style({ w: "full", h: "full", px: 24, pt: 40, pb: 16, gap: 14, fill: "bg" }).children(
      ...menus,
      h.row.style({ w: "full", gap: 12, align: "center" }).children(
        h.text.style({ font: "bodyMedium", size: 24 }).children("Todos"),
        h.spacer,
        ...FILTERS.map(f =>
          h.kit.button.key(`filter-${f}`).prop("label", f[0]!.toUpperCase() + f.slice(1))
            .prop("variant", model.filter === f ? "submit" : "ghost")
            .on("press", Message.Filtered({ filter: f }))
        )
      ),
      h.row.key("draft-row").style({ w: "full", gap: 8, align: "center" }).children(
        // Escape clears the draft, only while the field has focus.
        h.shortcut.keys("escape").scope("focusWithin").on("fire", Message.ClearedDraft()),
        h.box.style({ grow: 1 }).children(
          h.kit.textField.key("draft").ref(Draft).prop("value", model.draft).prop("placeholder", "What needs doing?")
            .prop("disabled", !model.loaded)
            .on("change", text => Message.Typed({ text }))
            .on("submit", Message.Added())
        ),
        h.kit.button.key("add").prop("label", "Add").prop("variant", "submit")
          .prop("disabled", model.draft.trim() === "").on("press", Message.Added())
      ),
      model.error === ""
        ? null
        : h.text.key("error").style({ color: "danger", enter: "fade", exit: "fade" }).children(model.error),
      h.col.key("list").style({ w: "full", grow: 1, gap: 6, scroll: "y" }).children(
        ...items.map(row),
        items.length === 0 && model.loaded
          ? h.text.key("empty").style({ color: "muted", py: 24, enter: "fade" }).children(
            model.todos.length === 0 ? "Nothing to do yet." : `No ${model.filter} todos.`
          )
          : null
      ),
      h.row.style({ w: "full", gap: 12, align: "center" }).children(
        h.text.key("left").style({ font: "small", color: "muted" }).children(
          `${left} ${left === 1 ? "item" : "items"} left`
        ),
        h.spacer,
        h.kit.button.key("reveal").prop("label", "Show file").prop("variant", "ghost")
          .prop("disabled", model.file === "").on("press", Message.Reveal()),
        h.kit.button.key("clear").prop("label", `Clear done (${done})`).prop("variant", "ghost")
          .prop("disabled", done === 0).on("press", Message.ClearedDone())
      )
    )
  }
})
