/**
 * The domain: notes, their comments, and the pure functions the app builds on (titles, search,
 * sorting, and keeping a comment on its words while the text around it is edited).
 */
import * as Schema from "effect/Schema"

/**
 * A comment on a range of a note's Markdown *source* (UTF-16 code units, the way JS strings
 * count and the way `kit.markdown` reports selections). `quote` is the words it was made on.
 */
export const Comment = Schema.Struct({
  id: Schema.String,
  start: Schema.Number,
  end: Schema.Number,
  quote: Schema.String,
  text: Schema.String,
  at: Schema.Number
})
export type Comment = typeof Comment.Type

export const Note = Schema.Struct({
  id: Schema.String,
  /** The text as it is now, saved or not. */
  body: Schema.String,
  /** The text at the last save: `body !== saved` is an unsaved note. */
  saved: Schema.String,
  /** When it was last saved (ms since the epoch). */
  updatedAt: Schema.Number,
  comments: Schema.Array(Comment)
})
export type Note = typeof Note.Type

/** What the notes file holds. */
export const Library = Schema.Struct({ version: Schema.Literal(1), notes: Schema.Array(Note) })
export type Library = typeof Library.Type

export const SORTS = ["updated", "title"] as const
export const Sort = Schema.Literals(SORTS)
export type Sort = typeof Sort.Type

export const MODES = ["edit", "preview", "split"] as const
export const Mode = Schema.Literals(MODES)
export type Mode = typeof Mode.Type

export const Pane = Schema.Struct({ width: Schema.Number, open: Schema.Boolean })
export type Pane = typeof Pane.Type

/** What the app remembers about its window between runs (preferences). */
export const Ui = Schema.Struct({
  mode: Mode,
  sort: Sort,
  sidebar: Pane,
  inspector: Pane,
  selected: Schema.NullOr(Schema.String)
})
export type Ui = typeof Ui.Type

export const defaultUi: Ui = {
  mode: "split",
  sort: "updated",
  sidebar: { width: 290, open: true },
  inspector: { width: 270, open: true },
  selected: null
}

export const isDirty = (n: Note): boolean => n.body !== n.saved

// ---------------------------------------------------------------------------------------------
// Reading a note's text

/** Markdown syntax out of a line, for a list row. */
const plain = (line: string): string =>
  line
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/[`*_~>#|]/g, "")
    .replace(/\s+/g, " ")
    .trim()

const lines = (body: string): ReadonlyArray<string> => body.split("\n")

/** The first line with words in it, without its `#`s: the note's title. */
export const titleOf = (body: string): string => {
  for (const line of lines(body)) {
    const t = plain(line)
    if (t !== "") return t.length > 60 ? `${t.slice(0, 59)}…` : t
  }
  return "Untitled"
}

/** The first line of prose after the title (not a heading, fence, table or picture). */
export const subtitleOf = (body: string): string => {
  let inFence = false
  let seenTitle = false
  for (const line of lines(body)) {
    if (line.trimStart().startsWith("```")) {
      inFence = !inFence
      continue
    }
    if (inFence) continue
    const t = plain(line)
    if (t === "") continue
    if (!seenTitle) {
      seenTitle = true
      continue
    }
    if (/^\s*(#|\||!\[|-{3,})/.test(line)) continue
    return t.length > 72 ? `${t.slice(0, 71)}…` : t
  }
  return "No additional text"
}

export const wordCount = (body: string): number => {
  const m = body.trim().match(/\S+/g)
  return m === null ? 0 : m.length
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]

/** "5:09 PM" today, "Mon D" this year, "Mon D, YYYY" before. */
export const formatTime = (ms: number, now: number): string => {
  const d = new Date(ms)
  const n = new Date(now)
  if (d.getFullYear() === n.getFullYear() && d.getMonth() === n.getMonth() && d.getDate() === n.getDate()) {
    const h = d.getHours()
    const m = String(d.getMinutes()).padStart(2, "0")
    return `${h % 12 === 0 ? 12 : h % 12}:${m} ${h < 12 ? "AM" : "PM"}`
  }
  const day = `${MONTHS[d.getMonth()]} ${d.getDate()}`
  return d.getFullYear() === n.getFullYear() ? day : `${day}, ${d.getFullYear()}`
}

// ---------------------------------------------------------------------------------------------
// The list: search and order

export const matches = (n: Note, query: string): boolean => {
  const q = query.trim().toLowerCase()
  return q === "" || n.body.toLowerCase().includes(q)
}

export const visibleNotes = (notes: ReadonlyArray<Note>, query: string, sort: Sort): ReadonlyArray<Note> =>
  notes
    .filter(n => matches(n, query))
    .sort((a, b) =>
      sort === "title"
        ? titleOf(a.body).localeCompare(titleOf(b.body)) || b.updatedAt - a.updatedAt
        : b.updatedAt - a.updatedAt || titleOf(a.body).localeCompare(titleOf(b.body))
    )

// ---------------------------------------------------------------------------------------------
// Comments follow their words

/**
 * Moves `comments` from `before`'s text onto `after`'s. The edit is taken as one replaced span (the
 * text between the common start and the common end), so a comment before it stays, one after it
 * shifts, and one that the edit cut into keeps what is left of it. A comment whose words were
 * deleted altogether is dropped. `quote` follows the text.
 */
export const rebase = (
  comments: ReadonlyArray<Comment>,
  before: string,
  after: string
): ReadonlyArray<Comment> => {
  if (before === after || comments.length === 0) return comments
  const max = Math.min(before.length, after.length)
  let p = 0
  while (p < max && before.charCodeAt(p) === after.charCodeAt(p)) p++
  let s = 0
  while (s < max - p && before.charCodeAt(before.length - 1 - s) === after.charCodeAt(after.length - 1 - s)) s++
  const oldEnd = before.length - s
  const newEnd = after.length - s
  const delta = after.length - before.length
  // An insertion at a comment's start or end is outside it.
  const start = (x: number) => (x < p ? x : x >= oldEnd ? x + delta : p)
  const end = (x: number) => (x <= p ? x : x >= oldEnd ? x + delta : newEnd)
  return comments.flatMap(c => {
    const a = start(c.start)
    const b = end(c.end)
    return b > a ? [{ ...c, start: a, end: b, quote: after.slice(a, b) }] : []
  })
}
