/**
 * Notes: a Markdown notebook, as a real desktop app. It uses the 0.3.0 vocabulary together:
 *
 * - `kit.splitView`: the note list, the note, and an inspector of comments. Rune owns the widths
 *   while a pane is dragged or collapsed; the Model keeps them and they are saved with the rest
 *   of the window's state (preferences).
 * - `kit.listRow` in a `virtualList`: title, first line, time, comment badge and an unsaved dot.
 * - `kit.textArea`: the editor (⌘↩ or ⌘S saves) beside `kit.markdown`, the live preview, with
 *   `kit.mermaid` diagrams, images, code and links (opened in the browser by `RuneShell`).
 * - Find in page (⌘F, ⌘G, ⇧⌘G): `kit.markdown`'s `find` paints the matches and counts them;
 *   `RuneCommand.scrollToHighlight` steps through them.
 * - Comments: select words in the preview and `h.popover.selection()` offers Comment. A comment is
 *   a highlight on a range of the note's *source*; pressing it opens its thread in a popover
 *   hung from the highlight, and the inspector lists them all. Editing the note moves them.
 * - `kit.sheet` confirms a delete; a popover can be open over it (the overlay layer, together).
 * - The menu bar: File, Edit, Find and View, with key equivalents whose enabled and checked
 *   states follow the Model.
 *
 * Notes persist in the app's data folder (`RuneFiles`); a first run starts with sample notes.
 */
import { Command, Renderer, UiSchema } from "effect/ui"
import { component, RuneCommand, RuneShell } from "@just-be/effect-rune"
import type { LinkEvent, PaneChange, RuneNode, TextRangeSelection } from "@just-be/effect-rune"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import {
  type Comment,
  formatTime,
  isDirty,
  MODES,
  Mode,
  type Note,
  Note as NoteSchema,
  rebase,
  Sort,
  SORTS,
  subtitleOf,
  titleOf,
  Ui,
  visibleNotes,
  wordCount
} from "./notes.ts"
import * as Store from "./store.ts"

/** The editor, the preview, the find field and the comment field, for focus and scrolling. */
export const Editor = Renderer.ref<RuneNode>("editor")
export const Preview = Renderer.ref<RuneNode>("preview-doc")
export const FindField = Renderer.ref<RuneNode>("find-field")
export const CommentField = Renderer.ref<RuneNode>("comment-field")

const Purpose = Schema.Literals(["save", "note", "comment"])
const Pane = Schema.Literals(["sidebar", "inspector"])

export const Message = UiSchema.TaggedEnum({
  Loaded: { notes: Schema.Array(NoteSchema), ui: Ui, now: Schema.Number, seeded: Schema.Boolean },
  Failed: { message: Schema.String },
  Persisted: {},
  Minted: { purpose: Purpose, at: Schema.Number },
  // The list.
  Searched: { query: Schema.String },
  SortPicked: { sort: Sort },
  Selected: { id: Schema.String },
  NewRequested: {},
  DeleteAsked: {},
  DeleteCancelled: {},
  DeleteConfirmed: {},
  // The note.
  ModePicked: { mode: Mode },
  Typed: { text: Schema.String },
  SaveRequested: {},
  Resized: { pane: Pane, width: Schema.Number, open: Schema.Boolean },
  InspectorToggled: {},
  Linked: { href: Schema.String },
  Opened: { href: Schema.String },
  // Find.
  FindOpened: {},
  FindClosed: {},
  FindQuery: { query: Schema.String },
  FindCount: { count: Schema.Number },
  FindNext: {},
  FindPrevious: {},
  // Comments.
  TextSelected: { start: Schema.Number, end: Schema.Number, text: Schema.String },
  TextCleared: {},
  CommentStarted: {},
  CommentOpened: { id: Schema.String },
  CommentJumped: { id: Schema.String },
  CommentClosed: {},
  CommentTyped: { text: Schema.String },
  CommentRemoved: { id: Schema.String },
  Moved: {}
})

// ---------------------------------------------------------------------------------------------
// Commands

const failed = (e: { readonly message: string }) => Effect.succeed(Message.Failed({ message: e.message }))

/** Reads the notes and the window's layout (the sample notes on a first run). */
export const Load = Command.make("notes/Load", { args: {} }, () =>
  Store.load().pipe(Effect.map(Message.Loaded), Effect.catch(failed)))

/**
 * Writes the notes. Queued: writes finish in the order they were asked, so the last one is the
 * file's content.
 */
export const SaveNotes = Command.make(
  "notes/SaveNotes",
  { args: { notes: Schema.Array(NoteSchema) }, mode: "queue" },
  ({ notes }) => Store.saveNotes(notes).pipe(Effect.as(Message.Persisted()), Effect.catch(failed))
)

export const SaveUi = Command.make(
  "notes/SaveUi",
  { args: { ui: Ui }, mode: "queue" },
  ({ ui }) => Store.saveUi(ui).pipe(Effect.as(Message.Persisted()), Effect.catch(failed))
)

/** The clock: update stays pure, so a time (for an id, or "edited at") comes back as a message. */
export const Mint = Command.make(
  "notes/Mint",
  { args: { purpose: Purpose } },
  ({ purpose }) => Effect.map(Store.now, at => Message.Minted({ purpose, at }))
)

/** Opens a link in the browser. */
export const OpenLink = Command.make(
  "notes/OpenLink",
  { args: { href: Schema.String } },
  ({ href }) =>
    RuneShell.openUrl(href).pipe(Effect.as(Message.Opened({ href })), Effect.catch(failed))
)

// ---------------------------------------------------------------------------------------------
// Model

const Find = Schema.Struct({ query: Schema.String, count: Schema.Number, current: Schema.Number })
const Selection = Schema.Struct({ start: Schema.Number, end: Schema.Number, text: Schema.String })

const Model = Schema.Struct({
  loaded: Schema.Boolean,
  /** A failed read or write, shown under the note. */
  error: Schema.String,
  /** The last time the clock was read (ms), for "5:09 PM". */
  now: Schema.Number,
  notes: Schema.Array(NoteSchema),
  ui: Ui,
  /** The sidebar's search field. */
  query: Schema.String,
  find: Schema.NullOr(Find),
  /** The words selected in the preview, waiting for Comment. */
  selection: Schema.NullOr(Selection),
  /** The comment whose thread is open. */
  openComment: Schema.NullOr(Schema.String),
  /** The note a delete is waiting on, while the sheet is open. */
  confirmDelete: Schema.NullOr(Schema.String)
})
type Model = typeof Model.Type

/** The note being read: the chosen one, else the first the list shows. */
export const currentNote = (m: Model): Note | undefined =>
  m.notes.find(n => n.id === m.ui.selected) ?? visibleNotes(m.notes, m.query, m.ui.sort)[0] ?? m.notes[0]

const mapNote = (notes: ReadonlyArray<Note>, id: string, f: (n: Note) => Note): ReadonlyArray<Note> =>
  notes.map(n => (n.id === id ? f(n) : n))

const withComments = (n: Note, f: (cs: ReadonlyArray<Comment>) => ReadonlyArray<Comment>): Note => ({
  ...n,
  comments: f(n.comments)
})

const MODE_LABELS: Readonly<Record<Mode, string>> = { edit: "Edit", preview: "Preview", split: "Split" }
const SORT_LABELS: Readonly<Record<Sort, string>> = { updated: "Last edited", title: "Title" }
const asMode = (v: string): Mode => MODES.find(m => m === v) ?? "split"
const asSort = (v: string): Sort => SORTS.find(s => s === v) ?? "updated"

const isWebLink = (href: string) => /^(https?:|mailto:)/.test(href)

export const Notes = component({
  name: "Notes",
  model: Model,
  message: Message
}).make({
  init: $ =>
    $.set({
      loaded: false,
      error: "",
      now: 0,
      notes: [],
      ui: { mode: "split", sort: "updated", sidebar: { width: 290, open: true }, inspector: { width: 270, open: true }, selected: null },
      query: "",
      find: null,
      selection: null,
      openComment: null,
      confirmDelete: null
    }).run(Load.make({})),
  update: {
    Loaded: ($, { notes, now, seeded, ui }) => {
      const selected = notes.some(n => n.id === ui.selected)
        ? ui.selected
        : visibleNotes(notes, "", ui.sort)[0]?.id ?? null
      const next = $.evolve({ loaded: true, notes, now, ui: { ...ui, selected } })
      return seeded ? next.run(SaveNotes.make({ notes })) : next
    },
    Failed: ({ model }, { message }) => ({ ...model, loaded: true, error: message }),
    Persisted: ({ model }) => model,
    Minted: ($, { at, purpose }) => {
      const m = $.model
      const cur = currentNote(m)
      switch (purpose) {
        case "save": {
          if (cur === undefined) return $.model
          const notes = mapNote(m.notes, cur.id, n => ({ ...n, saved: n.body, updatedAt: at }))
          return $.evolve({ notes, now: at, error: "" }).run(SaveNotes.make({ notes }))
        }
        case "note": {
          const id = `note-${at.toString(36)}-${m.notes.length}`
          const fresh: Note = { id, body: "# Untitled\n\n", saved: "# Untitled\n\n", updatedAt: at, comments: [] }
          const notes = [fresh, ...m.notes]
          const ui = { ...m.ui, selected: id, mode: m.ui.mode === "preview" ? "split" as const : m.ui.mode }
          return $.evolve({ notes, ui, now: at, query: "", selection: null, openComment: null })
            .run(SaveNotes.make({ notes }))
            .run(SaveUi.make({ ui }))
            .run(RuneCommand.focus(Editor, () => Message.Moved()))
        }
        case "comment": {
          const sel = m.selection
          if (cur === undefined || sel === null) return $.model
          const id = `comment-${at.toString(36)}-${cur.comments.length}`
          // Trim the selection's edges (a drag often takes a space) from the range and the quote.
          const raw = cur.body.slice(sel.start, sel.end)
          const start = sel.start + (raw.length - raw.trimStart().length)
          const end = sel.end - (raw.length - raw.trimEnd().length)
          if (end <= start) return $.evolve({ selection: null })
          const comment: Comment = { id, start, end, quote: sel.text.trim(), text: "", at }
          const notes = mapNote(m.notes, cur.id, n => withComments(n, cs => [...cs, comment]))
          return $.evolve({ notes, now: at, selection: null, openComment: id })
            .run(SaveNotes.make({ notes }))
            .run(RuneCommand.clearSelection(() => Message.Moved()))
            .run(RuneCommand.focus(CommentField, () => Message.Moved()))
        }
      }
    },

    Searched: ({ model }, { query }) => ({ ...model, query }),
    SortPicked: ($, { sort }) => {
      const ui = { ...$.model.ui, sort }
      return $.evolve({ ui }).run(SaveUi.make({ ui }))
    },
    Selected: ($, { id }) => {
      const ui = { ...$.model.ui, selected: id }
      const find = $.model.find === null ? null : { ...$.model.find, current: 0 }
      return $.evolve({ ui, find, selection: null, openComment: null }).run(SaveUi.make({ ui }))
    },
    NewRequested: $ => ($.model.loaded ? $.run(Mint.make({ purpose: "note" })) : $.model),
    DeleteAsked: ({ model }) => {
      const cur = currentNote(model)
      return cur === undefined ? model : { ...model, confirmDelete: cur.id, selection: null }
    },
    DeleteCancelled: ({ model }) => ({ ...model, confirmDelete: null }),
    DeleteConfirmed: $ => {
      const id = $.model.confirmDelete
      if (id === null) return $.model
      const notes = $.model.notes.filter(n => n.id !== id)
      const ui = { ...$.model.ui, selected: visibleNotes(notes, $.model.query, $.model.ui.sort)[0]?.id ?? null }
      return $.evolve({ notes, ui, confirmDelete: null, selection: null, openComment: null })
        .run(SaveNotes.make({ notes }))
        .run(SaveUi.make({ ui }))
    },

    ModePicked: ($, { mode }) => {
      const ui = { ...$.model.ui, mode }
      return $.evolve({ ui, selection: null }).run(SaveUi.make({ ui }))
    },
    Typed: ($, { text }) => {
      const cur = currentNote($.model)
      if (cur === undefined || text === cur.body) return $.model
      const notes = mapNote($.model.notes, cur.id, n => ({ ...n, body: text, comments: rebase(n.comments, n.body, text) }))
      const open = $.model.openComment
      const kept = open !== null && notes.some(n => n.comments.some(c => c.id === open))
      return $.evolve({ notes, selection: null, openComment: kept ? open : null })
    },
    SaveRequested: $ => {
      const cur = currentNote($.model)
      return cur !== undefined && isDirty(cur) ? $.run(Mint.make({ purpose: "save" })) : $.model
    },
    Resized: ($, { open, pane, width }) => {
      const ui = pane === "sidebar"
        ? { ...$.model.ui, sidebar: { width, open } }
        : { ...$.model.ui, inspector: { width, open } }
      return $.evolve({ ui }).run(SaveUi.make({ ui }))
    },
    InspectorToggled: $ => {
      const ui = { ...$.model.ui, inspector: { ...$.model.ui.inspector, open: !$.model.ui.inspector.open } }
      return $.evolve({ ui }).run(SaveUi.make({ ui }))
    },
    Linked: ($, { href }) => (isWebLink(href) ? $.run(OpenLink.make({ href })) : $.model),
    Opened: ({ model }) => model,

    FindOpened: $ => {
      // Find reads the preview: leave edit-only mode for split.
      const ui = $.model.ui.mode === "edit" ? { ...$.model.ui, mode: "split" as const } : $.model.ui
      return $.evolve({ ui, find: $.model.find ?? { query: "", count: 0, current: 0 } })
        .run(RuneCommand.focus(FindField, () => Message.Moved()))
    },
    FindClosed: ({ model }) => ({ ...model, find: null }),
    FindQuery: ({ model }, { query }) =>
      model.find === null ? model : { ...model, find: { ...model.find, query, current: 0 } },
    FindCount: ($, { count }) => {
      const f = $.model.find
      if (f === null) return $.model
      const current = Math.min(f.current, Math.max(count - 1, 0))
      const next = $.evolve({ find: { ...f, count, current } })
      return count === 0
        ? next
        : next.run(RuneCommand.scrollToHighlight(Preview, `find-${current}`, () => Message.Moved(), { block: "center" }))
    },
    // Step to the next or previous match (wrapping) and scroll it into view.
    FindNext: $ => {
      const f = $.model.find
      if (f === null || f.count === 0) return $.model
      const current = (f.current + 1) % f.count
      return $.evolve({ find: { ...f, current } })
        .run(RuneCommand.scrollToHighlight(Preview, `find-${current}`, () => Message.Moved(), { block: "center" }))
    },
    FindPrevious: $ => {
      const f = $.model.find
      if (f === null || f.count === 0) return $.model
      const current = (f.current + f.count - 1) % f.count
      return $.evolve({ find: { ...f, current } })
        .run(RuneCommand.scrollToHighlight(Preview, `find-${current}`, () => Message.Moved(), { block: "center" }))
    },

    TextSelected: ({ model }, { end, start, text }) => ({
      ...model,
      selection: { start, end, text },
      openComment: null
    }),
    TextCleared: ({ model }) => (model.selection === null ? model : { ...model, selection: null }),
    CommentStarted: $ => ($.model.selection === null ? $.model : $.run(Mint.make({ purpose: "comment" }))),
    CommentOpened: $ =>
      $.evolve({ openComment: $.model.openComment }).run(RuneCommand.focus(CommentField, () => Message.Moved())),
    CommentJumped: ($, { id }) => {
      // From the inspector: show the preview, scroll to the words, open the thread.
      const ui = $.model.ui.mode === "edit" ? { ...$.model.ui, mode: "split" as const } : $.model.ui
      return $.evolve({ ui, openComment: id, selection: null })
        .run(RuneCommand.scrollToHighlight(Preview, id, () => Message.Moved(), { block: "center" }))
        .run(RuneCommand.focus(CommentField, () => Message.Moved()))
    },
    CommentClosed: ({ model }) => ({ ...model, openComment: null }),
    CommentTyped: ($, { text }) => {
      const cur = currentNote($.model)
      const open = $.model.openComment
      if (cur === undefined || open === null) return $.model
      const notes = mapNote($.model.notes, cur.id, n =>
        withComments(n, cs => cs.map(c => (c.id === open ? { ...c, text } : c))))
      return $.evolve({ notes }).run(SaveNotes.make({ notes }))
    },
    CommentRemoved: ($, { id }) => {
      const cur = currentNote($.model)
      if (cur === undefined) return $.model
      const notes = mapNote($.model.notes, cur.id, n => withComments(n, cs => cs.filter(c => c.id !== id)))
      return $.evolve({ notes, openComment: null }).run(SaveNotes.make({ notes }))
    },
    Moved: ({ model }) => model
  },
  view: (h, model) => {
    const cur = currentNote(model)
    const visible = visibleNotes(model.notes, model.query, model.ui.sort)
    const mode = model.ui.mode
    const dirty = cur !== undefined && isDirty(cur)
    const open = cur?.comments.find(c => c.id === model.openComment)
    const deleting = model.notes.find(n => n.id === model.confirmDelete)

    // ---- Menus ----------------------------------------------------------------------------
    const menus = [
      h.menu.title("File").children(
        h.menuItem.key("menu-new").label("New Note").keys("mod+n").disabled(!model.loaded)
          .on("select", Message.NewRequested()),
        h.menuItem.key("menu-save").label("Save").keys("mod+s").disabled(!dirty)
          .on("select", Message.SaveRequested()),
        h.menuSeparator,
        h.menuItem.key("menu-delete").label("Delete Note…").keys("mod+shift+backspace").disabled(cur === undefined)
          .on("select", Message.DeleteAsked())
      ),
      h.menu.title("Edit").children(
        h.menuItem.role("undo"),
        h.menuItem.role("redo"),
        h.menuSeparator,
        h.menuItem.role("cut"),
        h.menuItem.role("copy"),
        h.menuItem.role("paste"),
        h.menuItem.role("selectAll")
      ),
      h.menu.title("Find").children(
        h.menuItem.key("menu-find").label("Find in Note…").keys("mod+f").disabled(cur === undefined)
          .on("select", Message.FindOpened()),
        h.menuItem.key("menu-find-next").label("Find Next").keys("mod+g").disabled(model.find === null)
          .on("select", Message.FindNext()),
        h.menuItem.key("menu-find-previous").label("Find Previous").keys("mod+shift+g").disabled(model.find === null)
          .on("select", Message.FindPrevious())
      ),
      h.menu.title("View").children(
        ...MODES.map((m, i) =>
          h.menuItem.key(`menu-mode-${m}`).label(`${MODE_LABELS[m]} Mode`)
            .keys(i === 0 ? "mod+1" : i === 1 ? "mod+2" : "mod+3").checked(mode === m)
            .on("select", Message.ModePicked({ mode: m }))
        ),
        h.menuSeparator,
        h.menuItem.key("menu-inspector").label("Show Comments").keys("mod+alt+i")
          .checked(model.ui.inspector.open).on("select", Message.InspectorToggled()),
        h.menuSeparator,
        ...SORTS.map(s =>
          h.menuItem.key(`menu-sort-${s}`).label(`Sort by ${SORT_LABELS[s]}`)
            .checked(model.ui.sort === s).on("select", Message.SortPicked({ sort: s }))
        )
      )
    ]

    // ---- Sidebar --------------------------------------------------------------------------
    const row = (n: Note) =>
      h.kit.listRow
        .key(`note-${n.id}`)
        .prop("label", titleOf(n.body))
        .prop("subtitle", subtitleOf(n.body))
        .prop("detail", formatTime(n.updatedAt, model.now))
        .prop("icon", "fileText")
        .prop("badge", n.comments.length > 0 ? String(n.comments.length) : undefined)
        .prop("badgeTone", "accent")
        .prop("status", isDirty(n) ? "attention" : undefined)
        .prop("selected", n.id === cur?.id)
        .on("select", Message.Selected({ id: n.id }))

    const sidebar = h.col.style({ w: "full", h: "full" }).children(
      h.col.style({ w: "full", px: 12, pt: 10, pb: 6, gap: 8 }).children(
        h.kit.textField.key("search").prop("value", model.query).prop("placeholder", "Search notes")
          .prop("clearButton", true).on("change", query => Message.Searched({ query })),
        h.row.style({ w: "full", align: "center", gap: 8 }).children(
          h.text.key("count").style({ grow: 1, font: "small", color: "muted" }).children(
            `${visible.length} ${visible.length === 1 ? "note" : "notes"}`
          ),
          h.kit.select.key("sort").prop("label", "Sort notes").prop("appearance", "inline").prop("value", model.ui.sort)
            .prop("options", SORTS.map(s => ({ value: s, label: SORT_LABELS[s] })))
            .on("change", s => Message.SortPicked({ sort: asSort(s) }))
        )
      ),
      visible.length === 0 && model.loaded
        ? h.text.key("no-match").style({ w: "full", px: 16, py: 24, color: "muted", textAlign: "center" }).children(
          model.notes.length === 0 ? "No notes yet. Press ⌘N." : "No notes match your search."
        )
        : h.virtualList.key("notes").rowHeight(45).style({ w: "full", grow: 1, px: 8, pb: 8 }).children(
          ...visible.map(row)
        )
    )

    // ---- The note: toolbar, find bar, editor and preview -----------------------------------
    const toolbar = h.row.key("toolbar").style({ w: "full", px: 20, py: 10, gap: 12, align: "center" }).children(
      h.text.key("title").style({ grow: 1, shrink: true, truncate: true, font: "bodyMedium", size: 16 }).children(
        cur === undefined ? "Notes" : titleOf(cur.body)
      ),
      dirty ? h.text.key("unsaved").style({ font: "small", color: "warning" }).children("Edited") : null,
      h.kit.segmented.key("mode").prop("value", mode)
        .prop("options", MODES.map(m => ({ value: m, label: MODE_LABELS[m] })))
        .on("change", m => Message.ModePicked({ mode: asMode(m) })),
      h.kit.button.key("find").prop("label", "Find").prop("variant", "ghost")
        .prop("disabled", cur === undefined).on("press", Message.FindOpened()),
      h.kit.button.key("save").prop("label", "Save").prop("variant", dirty ? "submit" : "ghost")
        .prop("disabled", !dirty).on("press", Message.SaveRequested())
    )

    const findBar = model.find === null || mode === "edit"
      ? null
      : h.row.key("find-bar").style({ w: "full", px: 20, py: 8, gap: 8, align: "center", fill: "card" }).children(
        h.kit.textField.key("find-field").ref(FindField).prop("value", model.find.query)
          .prop("placeholder", "Find in note").prop("clearButton", true).style({ grow: 1 })
          .on("change", query => Message.FindQuery({ query }))
          .on("submit", Message.FindNext()),
        h.text.key("find-count").style({ font: "small", color: "muted", minW: 64, textAlign: "end" }).children(
          model.find.query === ""
            ? ""
            : model.find.count === 0
            ? "No matches"
            : `${model.find.current + 1} of ${model.find.count}`
        ),
        h.kit.button.key("find-previous").prop("label", "Previous").prop("variant", "ghost")
          .prop("disabled", model.find.count === 0).on("press", Message.FindPrevious()),
        h.kit.button.key("find-next").prop("label", "Next").prop("variant", "ghost")
          .prop("disabled", model.find.count === 0).on("press", Message.FindNext()),
        h.kit.button.key("find-done").prop("label", "Done").prop("variant", "ghost").on("press", Message.FindClosed()),
        // Escape closes the bar while the field has focus; ⇧↩ goes back a match.
        h.shortcut.keys("escape").scope("focusWithin").on("fire", Message.FindClosed()),
        h.shortcut.keys("shift+enter").scope("focusWithin").on("fire", Message.FindPrevious())
      )

    const editor = (n: Note) =>
      h.col.key("editor-pane").style({ grow: 1, shrink: true, minW: 240, minH: 0, scroll: "y", px: 8, py: 8 }).children(
        h.kit.textArea.key("editor").ref(Editor).prop("value", n.body).prop("plain", true)
          .prop("placeholder", "Start writing…").style({ w: "full" })
          .on("change", text => Message.Typed({ text }))
          .on("submit", Message.SaveRequested())
      )

    const preview = (n: Note) =>
      h.col.key("preview-pane").style({ grow: 1, shrink: true, minW: 240, minH: 0, scroll: "y", px: 24, py: 8 }).children(
        h.kit.markdown.key("preview-doc").ref(Preview).prop("source", n.body).prop("proseWidth", 720)
          .prop("highlights", n.comments.map(c => ({
            start: c.start,
            end: c.end,
            id: c.id,
            tone: "warning" as const,
            current: c.id === model.openComment
          })))
          .prop("find", model.find === null ? undefined : { query: model.find.query, current: model.find.current })
          .on("link", (e: LinkEvent) => Message.Linked({ href: e.href }))
          .on("selection", (s: TextRangeSelection | undefined) =>
            s === undefined ? Message.TextCleared() : Message.TextSelected({ start: s.start, end: s.end, text: s.text }))
          .on("highlightPress", p => (p.id.startsWith("find-") ? undefined : Message.CommentOpened({ id: p.id })))
          .on("find", r => Message.FindCount({ count: r.count }))
      )

    const body = (n: Note) =>
      mode === "edit"
        ? editor(n)
        : mode === "preview"
        ? preview(n)
        : h.row.key("split").style({ w: "full", grow: 1, shrink: true, minH: 0 }).children(
          editor(n),
          h.box.key("split-rule").style({ w: 1, fill: "border" }),
          preview(n)
        )

    const status = h.row.key("status").style({ w: "full", px: 20, py: 6, gap: 12, align: "center" }).children(
      h.text.key("status-left").style({ grow: 1, font: "small", color: model.error === "" ? "muted" : "danger" }).children(
        model.error !== ""
          ? model.error
          : cur === undefined
          ? ""
          : dirty
          ? "Unsaved changes. ⌘S saves."
          : `Saved ${formatTime(cur.updatedAt, model.now)}`
      ),
      h.text.key("status-words").style({ font: "small", color: "muted" }).children(
        cur === undefined ? "" : `${wordCount(cur.body)} words`
      ),
      h.kit.button.key("delete").prop("label", "Delete").prop("variant", "ghost")
        .prop("disabled", cur === undefined).on("press", Message.DeleteAsked())
    )

    const main = h.col.style({ w: "full", h: "full" }).children(
      toolbar,
      findBar,
      cur === undefined
        ? h.col.key("empty").style({ w: "full", grow: 1, align: "center", justify: "center", gap: 8 }).children(
          h.text.style({ font: "bodyMedium", size: 18 }).children(model.loaded ? "No note selected" : "Loading…"),
          model.loaded ? h.text.style({ color: "muted" }).children("Press ⌘N to write one.") : null
        )
        : body(cur),
      status,
      // The words selected in the preview offer Comment; pressing a highlight opens its thread.
      model.selection === null || mode === "edit"
        ? null
        : h.popover.key("comment-pop").anchor("preview-doc").selection().placement("topStart").gap(6).bare().children(
          h.kit.button.key("comment").prop("label", "Comment").prop("variant", "submit")
            .on("press", Message.CommentStarted())
        ),
      open === undefined || mode === "edit"
        ? null
        : h.popover.key("thread-pop").anchor("preview-doc").highlight(open.id).placement("bottomStart").width(300).children(
          h.col.style({ pad: 12, gap: 8 }).children(
            h.text.key("thread-quote").style({ font: "small", color: "muted", wrap: true, lines: 2 }).children(
              `On “${open.quote}”`
            ),
            h.kit.textField.key("comment-field").ref(CommentField).prop("value", open.text)
              .prop("placeholder", "Add a comment").on("change", text => Message.CommentTyped({ text }))
              .on("submit", Message.CommentClosed()),
            h.row.style({ gap: 8, justify: "end" }).children(
              h.kit.button.key("thread-delete").prop("label", "Delete").prop("variant", "danger")
                .on("press", Message.CommentRemoved({ id: open.id })),
              h.kit.button.key("thread-done").prop("label", "Done").prop("variant", "ghost")
                .on("press", Message.CommentClosed())
            ),
            h.shortcut.keys("escape").scope("focusWithin").on("fire", Message.CommentClosed())
          )
        )
    )

    // ---- Inspector: the note's comments -----------------------------------------------------
    const comments = [...(cur?.comments ?? [])].sort((a, b) => a.start - b.start)
    const inspector = h.col.style({ w: "full", h: "full", pt: 10, gap: 8 }).children(
      h.row.key("comments-head").style({ w: "full", px: 16, align: "center", gap: 8 }).children(
        h.text.style({ grow: 1, font: "bodyMedium" }).children("Comments"),
        h.text.key("comments-count").style({ font: "small", color: "muted" }).children(String(comments.length))
      ),
      comments.length === 0
        ? h.text.key("comments-empty").style({ px: 16, py: 8, color: "muted", font: "small", wrap: true }).children(
          "Select words in the preview and press Comment."
        )
        : h.virtualList.key("comments").rowHeight(45).style({ w: "full", grow: 1, px: 8 }).children(
          ...comments.map(c =>
            h.kit.listRow.key(`comment-${c.id}`)
              .prop("label", c.text === "" ? "No comment text" : c.text)
              .prop("subtitle", `“${c.quote.replace(/\s+/g, " ")}”`)
              .prop("icon", "cursorText")
              .prop("selected", c.id === model.openComment)
              .on("select", Message.CommentJumped({ id: c.id }))
          )
        )
    )

    // ---- Delete confirmation ---------------------------------------------------------------
    const sheet = h.kit.sheet.key("delete-sheet")
      .prop("open", deleting !== undefined)
      .prop("title", deleting === undefined ? "Delete note" : `Delete “${titleOf(deleting.body)}”?`)
      .prop("description", "The note and its comments are removed from this computer. This cannot be undone.")
      .prop("width", 400)
      .on("close", Message.DeleteCancelled())
      .children(
        h.row.style({ w: "full", gap: 8, justify: "end" }).children(
          h.kit.button.key("delete-cancel").prop("label", "Cancel").prop("variant", "ghost")
            .on("press", Message.DeleteCancelled()),
          h.kit.button.key("delete-confirm").prop("label", "Delete").prop("variant", "danger")
            .on("press", Message.DeleteConfirmed())
        )
      )

    return h.col.style({ w: "full", h: "full", fill: "bg" }).children(
      ...menus,
      h.kit.splitView.key("shell").style({ w: "full", h: "full" })
        .prop("title", "Notes")
        .prop("sidebar", { ...model.ui.sidebar, min: 230, max: 420, bare: true })
        .prop("inspector", { ...model.ui.inspector, min: 200, max: 380 })
        .on("resize", (c: PaneChange) => Message.Resized({ pane: c.pane, width: c.width, open: c.open }))
        .children(sidebar, main, inspector),
      sheet
    )
  }
})
