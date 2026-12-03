/**
 * The composer demo: a chat composer on `kit.textArea` (docs/DESIGN.md section 4.5).
 *
 * - Return types a newline; ⌘↩ (Ctrl+Enter off macOS) sends. The Message menu's Send has the
 *   same keys: while the composer has focus its ⌘↩ wins, elsewhere the menu item sends.
 * - Typing `@` opens a popover of people under the caret. ↑/↓ choose, ↩ or ⇥ insert the name
 *   (`RuneCommand.insertText` over the `@query`), Esc closes it; letters keep typing.
 * - Pasting an image or files (or dropping files) adds attachments; a text paste just types.
 */
import { Renderer, UiSchema } from "effect/ui"
import { component, type PasteEvent, RuneCommand, type RuneNode } from "@just-be/effect-rune"
import * as Schema from "effect/Schema"

export const Composer = Renderer.ref<RuneNode>("composer")

export const People = ["ada", "alan", "alonzo", "barbara", "edsger", "grace", "john", "margaret"]

const Attachment = Schema.Struct({ kind: Schema.Literals(["image", "file"]), label: Schema.String })
type Attachment = typeof Attachment.Type

const Model = Schema.Struct({
  draft: Schema.String,
  /** The selection, in UTF-16 code units (what `selection` sends). */
  anchor: Schema.Number,
  caret: Schema.Number,
  /** The highlighted person in the popover. */
  active: Schema.Number,
  /** Where the mention Esc closed starts: it stays closed until the caret leaves it. */
  dismissed: Schema.NullOr(Schema.Number),
  attachments: Schema.Array(Attachment),
  sent: Schema.Array(Schema.Struct({ text: Schema.String, attachments: Schema.Array(Attachment) }))
})
type Model = typeof Model.Type

export const Message = UiSchema.TaggedEnum({
  Typed: { text: Schema.String },
  Selected: { anchor: Schema.Number, focus: Schema.Number },
  MentionKey: { key: Schema.Literals(["up", "down", "enter", "tab", "escape"]) },
  Attached: { items: Schema.Array(Attachment) },
  Removed: { index: Schema.Number },
  Sent: {},
  Requested: { found: Schema.Boolean }
})

/** The `@query` the caret is at the end of, if any: where the `@` is and what follows it. */
export const mentionAt = (text: string, caret: number): { start: number; query: string } | undefined => {
  const m = /(?:^|\s)@([\w.-]*)$/.exec(text.slice(0, caret))
  return m === null ? undefined : { start: caret - m[1]!.length - 1, query: m[1]! }
}

/** The open mention and the people matching it, when the popover shows. */
const completion = (m: Model) => {
  if (m.anchor !== m.caret) return undefined
  const mention = mentionAt(m.draft, m.caret)
  if (mention === undefined || mention.start === m.dismissed) return undefined
  const q = mention.query.toLowerCase()
  const matches = People.filter(p => p.startsWith(q)).slice(0, 5)
  return matches.length === 0 ? undefined : { ...mention, matches }
}

const kb = (base64: string) => Math.max(1, Math.round(base64.length * 0.75 / 1024))
const basename = (path: string) => path.split(/[\\/]/).pop() ?? path

/** A paste's attachments: the image (PNG, base64), copied files. */
export const attachmentsOf = (p: PasteEvent): Array<Attachment> => [
  ...(p.image === undefined
    ? []
    : [{ kind: "image" as const, label: `Image ${p.image.width}×${p.image.height} (${kb(p.image.png)} KB)` }]),
  ...p.files.map(f => ({ kind: "file" as const, label: basename(f) }))
]

export const ComposerApp = component({
  name: "Composer",
  model: Model,
  message: Message
}).make({
  init: () => ({ draft: "", anchor: 0, caret: 0, active: 0, dismissed: null, attachments: [], sent: [] }),
  update: {
    Typed: ({ model }, { text }) => ({
      ...model,
      draft: text,
      active: 0,
      anchor: Math.min(model.anchor, text.length),
      caret: Math.min(model.caret, text.length)
    }),
    Selected: ({ model }, { anchor, focus }) => {
      const at = mentionAt(model.draft, focus)
      return { ...model, anchor, caret: focus, dismissed: at?.start === model.dismissed ? model.dismissed : null }
    },
    MentionKey: ($, { key }) => {
      const c = completion($.model)
      if (c === undefined) return $.model
      const n = c.matches.length
      switch (key) {
        case "up":
          return { ...$.model, active: ($.model.active - 1 + n) % n }
        case "down":
          return { ...$.model, active: ($.model.active + 1) % n }
        case "escape":
          return { ...$.model, dismissed: c.start }
        case "enter":
        case "tab": {
          const name = c.matches[$.model.active % n]!
          // Rust replaces `@query` with the name and sends `change` and `selection` as typing would.
          return $.run(
            RuneCommand.insertText(Composer, `@${name} `, r => Message.Requested(r), { from: c.start, to: $.model.caret })
          )
        }
      }
    },
    Attached: ({ model }, { items }) => ({ ...model, attachments: [...model.attachments, ...items] }),
    Removed: ({ model }, { index }) => ({ ...model, attachments: model.attachments.filter((_, i) => i !== index) }),
    Sent: ({ model }) =>
      model.draft.trim() === "" && model.attachments.length === 0 ? model : {
        ...model,
        draft: "",
        anchor: 0,
        caret: 0,
        attachments: [],
        sent: [...model.sent, { text: model.draft.trim(), attachments: model.attachments }]
      },
    Requested: ({ model }) => model
  },
  view: (h, model) => {
    const c = completion(model)
    return h.col.style({ w: "full", h: "full", pad: 20, gap: 12, fill: "bg" }).children(
      h.menu.title("Message").children(
        h.menuItem.key("menu-send").label("Send").keys("mod+enter").on("select", Message.Sent())
      ),
      h.text.style({ font: "bodyMedium", size: 18 }).children("Chat"),
      h.col.key("log").style({ grow: 1, scroll: "y", gap: 8 }).children(
        ...model.sent.map((m, i) =>
          h.col.key(`msg-${i}`).style({ gap: 4, pad: 10, radius: "md", fill: "card" }).children(
            ...(m.text === "" ? [] : [h.text.key(`msg-${i}-text`).children(m.text)]),
            ...m.attachments.map((a, j) =>
              h.text.key(`msg-${i}-att-${j}`).style({ font: "small", color: "muted" }).children(`📎 ${a.label}`)
            )
          )
        )
      ),
      h.row.key("attachments").style({ gap: 6 }).children(
        ...model.attachments.map((a, i) =>
          h.kit.button.key(`att-${i}`).prop("label", `${a.kind === "image" ? "🖼" : "📎"} ${a.label} ✕`)
            .prop("variant", "outline").on("press", Message.Removed({ index: i }))
        )
      ),
      h.row.style({ gap: 8, align: "end" }).children(
        h.kit.textArea
          .key("composer")
          .ref(Composer)
          .prop("value", model.draft)
          .prop("placeholder", "Message — @ to mention, ⌘↩ to send")
          .prop("rows", 1)
          .prop("maxRows", 6)
          .style({ grow: 1 })
          .on("change", text => Message.Typed({ text }))
          .on("selection", s => Message.Selected(s))
          .on("submit", Message.Sent())
          .on("paste", p => Message.Attached({ items: attachmentsOf(p) }))
          .on("drop", d => Message.Attached({ items: d.files.map(f => ({ kind: "file" as const, label: basename(f) })) })),
        h.kit.button.key("send").prop("label", "Send").prop("variant", "submit").on("press", Message.Sent())
      ),
      ...(c === undefined ? [] : [
        h.popover.key("mentions").anchor("composer").caret().placement("topStart").width(180)
          .on("key", key => Message.MentionKey({ key }))
          .children(
            h.col.style({ pad: 4, gap: 2 }).children(
              ...c.matches.map((p, i) =>
                h.text.key(`mention-${p}`).style({
                  pad: 6,
                  radius: "sm",
                  ...(i === model.active % c.matches.length ? { fill: "accent" } : {})
                }).children(`@${p}`)
              )
            )
          )
      ])
    )
  }
})
