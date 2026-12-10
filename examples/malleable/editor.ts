/**
 * The in-app editor: pick a file of this app, edit it, Apply (write, type-check, rebuild,
 * reload), Undo, or Reload what is on disk. Through `LiveCode`, which needs
 * `effect-rune run main.ts --live`.
 *
 * The editor persists too (`LiveStore`), so text that a restart would lose comes back. After a
 * reload the new script asks `LiveCode.status` for the outcome: an Apply that restarted the
 * script never gets its reply.
 */
import {
  type ApplyResult,
  component,
  type Fallback,
  LiveCode,
  LiveCodeStatus,
  LiveStore
} from "@just-be/effect-rune"
import { Command, UiSchema } from "effect/ui"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"

const FallbackSchema = Schema.Struct({ key: Schema.String, reason: Schema.String })

const Model = Schema.Struct({
  file: Schema.String,
  /** The text in the editor. */
  source: Schema.String,
  /** The file as last read: `source` differs when there are unapplied changes. */
  disk: Schema.String,
  busy: Schema.Boolean,
  status: Schema.NullOr(LiveCodeStatus),
  fallbacks: Schema.Array(FallbackSchema),
  error: Schema.String
})
type Model = typeof Model.Type

const Message = UiSchema.TaggedEnum({
  StatusLoaded: { status: LiveCodeStatus, fallbacks: Schema.Array(FallbackSchema) },
  FileRead: { file: Schema.String, text: Schema.String },
  Picked: { file: Schema.String },
  Typed: { text: Schema.String },
  Apply: {},
  Undo: {},
  Reload: {},
  Revert: {},
  Done: {},
  Failed: { message: Schema.String }
})

const failed = (e: { readonly message: string }) => Effect.succeed(Message.Failed({ message: e.message }))

const LoadStatus = Command.make("malleable/LoadStatus", { args: {} }, () =>
  LiveCode.status().pipe(
    Effect.map(status =>
      Message.StatusLoaded({ status, fallbacks: LiveStore.fallbacks().map((f: Fallback) => ({ ...f })) })
    ),
    Effect.catch(failed)
  ))

const ReadFile = Command.make("malleable/ReadFile", { args: { file: Schema.String } }, ({ file }) =>
  LiveCode.read(file).pipe(
    Effect.map(text => Message.FileRead({ file, text })),
    Effect.catch(failed)
  ))

/** Runs one step of the loop; the outcome is read back with `status`, which a restart also does. */
const Step = Command.make(
  "malleable/Step",
  { args: { kind: Schema.Literals(["apply", "undo", "reload"]), file: Schema.String, source: Schema.String } },
  ({ file, kind, source }) =>
    (kind === "apply" ? LiveCode.apply(file, source) : kind === "undo" ? LiveCode.undo() : LiveCode.reload()).pipe(
      Effect.as(Message.Done()),
      Effect.catch(failed)
    )
)

const dirty = (m: Model) => m.source !== m.disk

const describe = (r: ApplyResult, reloadMs: number | null): string => {
  const t = r.timings
  const where = r.file === "" ? "" : `${r.file}: `
  switch (r._tag) {
    case "Applied":
      return `${where}applied: check ${t.checkMs} ms, bundle ${t.bundleMs} ms` +
        (reloadMs === null ? "" : `, reload ${reloadMs} ms`)
    case "Rejected":
      return `${where}rejected by the type check (${t.checkMs} ms); nothing reloaded`
    case "BuildFailed":
      return `${where}the bundle failed; nothing reloaded`
  }
}

export const Editor = LiveStore.persist(component({
  name: "Editor",
  model: Model,
  message: Message
}).make({
  init: $ =>
    $.set({ file: "counter.ts", source: "", disk: "", busy: false, status: null, fallbacks: [], error: "" })
      .run(LoadStatus.make({})),
  update: {
    StatusLoaded: ($, { fallbacks, status }) =>
      $.evolve({ status, fallbacks, busy: false }).run(ReadFile.make({ file: $.model.file })),
    // Keeps unapplied text; otherwise follows the file (an undo, an edit made elsewhere).
    FileRead: ({ model }, { file, text }) =>
      file !== model.file ? model : { ...model, disk: text, source: dirty(model) ? model.source : text, error: "" },
    Picked: ($, { file }) =>
      file === $.model.file ? $.model : $.evolve({ file, source: "", disk: "" }).run(ReadFile.make({ file })),
    Typed: ({ model }, { text }) => ({ ...model, source: text }),
    Apply: $ =>
      $.model.busy || !dirty($.model)
        ? $.model
        : $.evolve({ busy: true, error: "" }).run(Step.make({ kind: "apply", file: $.model.file, source: $.model.source })),
    Undo: $ => $.model.busy ? $.model : $.evolve({ busy: true, error: "" }).run(Step.make({ kind: "undo", file: "", source: "" })),
    Reload: $ =>
      $.model.busy ? $.model : $.evolve({ busy: true, error: "" }).run(Step.make({ kind: "reload", file: "", source: "" })),
    Revert: ({ model }) => ({ ...model, source: model.disk }),
    // Still running: the change hot swapped, or was rejected. Read the outcome.
    Done: $ => $.run(LoadStatus.make({})),
    Failed: ({ model }, { message }) => ({ ...model, busy: false, error: message })
  },
  view: (h, model) => {
    const status = model.status
    const last = status?.last ?? null
    const files = status?.files ?? [model.file]
    return h.col.style({ gap: 10, pad: 16, radius: 10, fill: "card", w: "full", h: "full" }).children(
      h.row.style({ gap: 8, align: "center", w: "full" }).children(
        h.kit.select.key("file").prop("label", "File").prop("appearance", "inline").prop("value", model.file)
          .prop("options", files.map(f => ({ value: f, label: f })))
          .on("change", file => Message.Picked({ file })),
        h.spacer,
        h.kit.button.key("revert").prop("label", "Revert").prop("variant", "ghost")
          .prop("disabled", !dirty(model) || model.busy).on("press", Message.Revert()),
        h.kit.button.key("reload").prop("label", "Reload").prop("variant", "ghost")
          .prop("disabled", model.busy).on("press", Message.Reload()),
        h.kit.button.key("undo").prop("label", `Undo (${status?.undoDepth ?? 0})`).prop("variant", "outline")
          .prop("disabled", model.busy || (status?.undoDepth ?? 0) === 0).on("press", Message.Undo()),
        h.kit.button.key("apply").prop("label", model.busy ? "Applying…" : "Apply").prop("variant", "submit")
          .prop("disabled", model.busy || !dirty(model)).on("press", Message.Apply())
      ),
      h.shortcut.keys("mod+s").on("fire", Message.Apply()),
      h.kit.textArea.key("source").prop("label", "Source").prop("value", model.source).prop("rows", 24).prop("maxRows", 24)
        .prop("readOnly", model.busy).style({ font: "mono", w: "full", grow: 1 })
        .on("change", text => Message.Typed({ text })),
      model.error === "" ? null : h.text.key("error").style({ color: "danger" }).children(model.error),
      last === null
        ? null
        : h.text.key("outcome").style({ font: "small", color: last._tag === "Applied" ? "muted" : "danger" })
          .children(describe(last, status?.reloadMs ?? null)),
      ...(last?._tag === "Rejected"
        ? last.diagnostics.length === 0
          // Output in no known shape (the checker did not run, say): show it whole.
          ? [h.text.key("check-output").style({ font: "mono", size: 12, color: "danger" }).children(last.output)]
          : last.diagnostics.map((d, i) =>
            h.text.key(`diag-${i}`).style({ font: "mono", size: 12, color: "danger" })
              .children(`${d.file}:${d.line}:${d.column} ${d.code} ${d.message}`)
          )
        : []),
      ...(last?._tag === "BuildFailed"
        ? [h.text.key("build-error").style({ font: "mono", size: 12, color: "danger" }).children(last.message)]
        : []),
      ...model.fallbacks.map(f =>
        h.text.key(`fallback-${f.key}`).style({ font: "small", color: "warning" })
          .children(`${f.key}: the saved state no longer fits its Model, so it started fresh (${f.reason}). Undo brings it back.`)
      )
    )
  }
}))
