/**
 * The M2 form demo: Kit text fields whose values live in the Model (controlled, revisioned
 * across the thread), validation in `update`, and requests: submitting an invalid form focuses
 * the first bad field; a valid one appends to a scrolling log and scrolls it to the bottom.
 *
 * The invite code field upper-cases what is typed, so the Model's value differs from the edit
 * and Rust must take the Model's. "Slow model" makes each keystroke's `update` take 40 ms of
 * busy work, so replies fall behind typing.
 */
import * as Renderer from "@effect/ui/Renderer"
import * as UiSchema from "@effect/ui/UiSchema"
import { component, RuneCommand, type RuneNode } from "@just-be/effect-rune"
import * as Schema from "effect/Schema"

export const NameField = Renderer.ref<RuneNode>("name")
export const EmailField = Renderer.ref<RuneNode>("email")
export const CodeField = Renderer.ref<RuneNode>("code")
export const Log = Renderer.ref<RuneNode>("log")

type Field = "name" | "email" | "code"

const Model = Schema.Struct({
  name: Schema.String,
  email: Schema.String,
  code: Schema.String,
  /** Show errors only once a submit was tried. */
  tried: Schema.Boolean,
  slow: Schema.Boolean,
  saved: Schema.Array(Schema.String)
})
type Model = typeof Model.Type

export const Message = UiSchema.TaggedEnum({
  Typed: { field: Schema.Literals(["name", "email", "code"]), text: Schema.String },
  Submitted: {},
  ToggledSlow: { on: Schema.Boolean },
  Requested: { found: Schema.Boolean }
})

/** Each field's problem, if it has one. */
export const validate = (m: Model): Partial<Record<Field, string>> => ({
  ...(m.name.trim() === "" ? { name: "Enter a name" } : {}),
  ...(/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(m.email) ? {} : { email: "Enter an email like ada@example.com" }),
  ...(/^[A-Z0-9]{6}$/.test(m.code) ? {} : { code: "Six letters or digits" })
})

const refs: Record<Field, Renderer.Ref<RuneNode>> = { name: NameField, email: EmailField, code: CodeField }

const busy = (ms: number) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    // A slow `update`: replies fall behind typing.
  }
}

export const Form = component({
  name: "Form",
  model: Model,
  message: Message
}).make({
  init: () => ({ name: "", email: "", code: "", tried: false, slow: false, saved: [] }),
  update: {
    Typed: ({ model }, { field, text }) => {
      if (model.slow) busy(40)
      return { ...model, [field]: field === "code" ? text.toUpperCase().replace(/\s/g, "") : text }
    },
    ToggledSlow: ({ model }, { on }) => ({ ...model, slow: on }),
    Requested: ({ model }) => model,
    Submitted: $ => {
      const errors = validate($.model)
      const first = (["name", "email", "code"] as const).find(f => errors[f] !== undefined)
      if (first !== undefined) {
        return $.set({ ...$.model, tried: true })
          .run(RuneCommand.focus(refs[first], r => Message.Requested(r), { ring: true }))
      }
      return $.set({
        ...$.model,
        name: "",
        email: "",
        code: "",
        tried: false,
        saved: [...$.model.saved, `${$.model.name} <${$.model.email}> ${$.model.code}`]
      }).run(RuneCommand.scrollToBottom(Log, r => Message.Requested(r)))
    }
  },
  view: (h, model) => {
    const errors = model.tried ? validate(model) : {}
    const field = (name: Field, label: string, placeholder: string) =>
      h.kit.textField
        .key(name)
        .ref(refs[name])
        .prop("value", model[name])
        .prop("label", label)
        .prop("placeholder", placeholder)
        .prop("error", errors[name])
        .prop("clearButton", true)
        .on("change", text => Message.Typed({ field: name, text }))
        .on("submit", Message.Submitted())
    return h.col.style({ w: "full", h: "full", pad: 24, gap: 14, fill: "bg" }).children(
      h.text.style({ font: "bodyMedium", size: 20 }).children("Join the beta"),
      field("name", "Name", "Ada Lovelace"),
      field("email", "Email", "ada@example.com"),
      field("code", "Invite code", "ABC123"),
      h.row.style({ gap: 12, align: "center" }).children(
        h.kit.button.key("submit").prop("label", "Join").prop("variant", "submit").on("press", Message.Submitted()),
        h.kit.toggle.key("slow").prop("checked", model.slow).prop("label", "Slow model")
          .on("change", on => Message.ToggledSlow({ on }))
      ),
      h.text.style({ font: "small", color: "muted" }).children(`Saved (${model.saved.length})`),
      h.col.key("log").ref(Log).style({
        scroll: "y",
        h: 120,
        gap: 4,
        pad: 8,
        radius: "md",
        border: 1,
        fill: "card"
      }).children(
        ...model.saved.map((s, i) => h.text.key(`entry-${i}`).style({ font: "mono" }).children(s))
      )
    )
  }
})
