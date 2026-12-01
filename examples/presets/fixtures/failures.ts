/**
 * Headless fixture (tests/failures.rs): failures stay where they happen. A child whose Command
 * dies shows its fallback while the root keeps working; a typed Command failure becomes a
 * message; an unknown registration shows Rust's error card in its place; a root defect shows
 * the root's error card.
 */
import * as Command from "@effect/ui/Command"
import * as Component from "@effect/ui/Component"
import * as UiSchema from "@effect/ui/UiSchema"
import { component, defineRuneView, RuneApp } from "@just-be/effect-rune"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"

const Crash = Command.make("Crash", { args: { reason: Schema.String } }, ({ reason }) => Effect.die(new Error(reason)))

const Child = component({
  name: "Child",
  model: Schema.Null,
  message: Schema.Literal("Crash")
}).make({
  init: () => null,
  update: $ => $.run(Crash.make({ reason: "child command failed" })),
  view: h => h.kit.button.key("crash-child").prop("label", "Fail child").on("press", "Crash")
})

/** Not in the registry: Rust renders an error card for this node only. */
const Missing = defineRuneView<{ readonly x: number }, never>("NotRegistered")

class Save extends Command.Service<Save>()("fixture/Save", { success: Schema.String, error: Schema.String }) {}

const Message = UiSchema.TaggedEnum({ Increment: {}, Save: {}, Notice: { text: Schema.String }, Crash: {} })

const Failures = component({
  name: "Failures",
  model: Schema.Struct({ count: Schema.Number, notice: Schema.String }),
  message: Message
}).make({
  init: () => ({ count: 0, notice: "Ready" }),
  update: {
    Increment: $ => $.evolve({ count: n => n + 1 }),
    Save: $ =>
      $.run(Save.make().pipe(Command.match({
        onSuccess: text => Message.Notice({ text }),
        onFailure: reason => Message.Notice({ text: `Save failed: ${reason}` })
      }))),
    Notice: ($, { text }) => $.evolve({ notice: text }),
    Crash: $ => $.run(Crash.make({ reason: "root command failed" }))
  },
  view: (h, model) =>
    h.col.children(
      h.text.key("notice").children(model.notice),
      h.kit.button.key("count").prop("label", `Count: ${model.count}`).on("press", Message.Increment()),
      h.kit.button.key("save").prop("label", "Try save").on("press", Message.Save()),
      Child(h, {
        key: "child",
        fallback: result => h.text.key("child-fallback").children(result._tag === "Failure" ? "Child unavailable" : "Loading child")
      }),
      Missing({ x: 1 }).key("missing"),
      h.kit.button.key("crash-root").prop("label", "Fail root").on("press", Message.Crash())
    )
}).pipe(Component.provide(Save.toLayer(() => Effect.fail("offline"))))

RuneApp.run(Failures, {})
