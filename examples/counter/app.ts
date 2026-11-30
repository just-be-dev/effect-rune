/**
 * The M1 demo: an `@effect/ui` counter rendered natively by Rune.
 *
 * Model and update are plain `@effect/ui`; only the view's tags are Rune's. "Add later" runs a
 * Command that sleeps, which exercises the effect-js thread's timers.
 */
import * as Command from "@effect/ui/Command"
import * as UiSchema from "@effect/ui/UiSchema"
import { component } from "@just-be/effect-rune"
import * as Duration from "effect/Duration"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"

export const Message = UiSchema.TaggedEnum({
  Increment: {},
  Reset: {},
  ChangeStep: { value: Schema.Number },
  ChangeDirection: { down: Schema.Boolean },
  AddLater: {}
})

/** Sends `Increment` after `ms`. */
export const Later = Command.make(
  "counter/Later",
  { args: { ms: Schema.Number } },
  ({ ms }) => Effect.sleep(Duration.millis(ms)).pipe(Effect.as(Message.Increment()))
)

const Model = Schema.Struct({ count: Schema.Number, step: Schema.Number, down: Schema.Boolean })

export const Counter = component({
  name: "Counter",
  model: Model,
  message: Message
}).make({
  init: () => ({ count: 0, step: 1, down: false }),
  update: {
    Increment: ({ model }) => ({ ...model, count: model.count + (model.down ? -model.step : model.step) }),
    Reset: ({ model }) => ({ ...model, count: 0 }),
    ChangeStep: ({ model }, { value }) => ({ ...model, step: Math.round(value) }),
    ChangeDirection: ({ model }, { down }) => ({ ...model, down }),
    AddLater: $ => $.run(Later.make({ ms: 1000 }))
  },
  view: (h, model) =>
    h.col.style({ w: "full", h: "full", pad: 32, gap: 20, align: "center", justify: "center" }).children(
      h.text.style({ size: 14, color: "muted" }).children("Native Effect counter"),
      h.text.style({ size: 48, weight: "bold" }).key("count").children(String(model.count)),
      h.row.style({ gap: 12, align: "center" }).children(
        h.kit.button.key("increment").prop("label", model.down ? `−${model.step}` : `+${model.step}`)
          .prop("variant", "submit").on("press", Message.Increment()),
        h.kit.button.key("later").prop("label", h.isRunning(Later) ? "Waiting…" : "Add in 1s")
          .on("press", Message.AddLater()),
        h.kit.button.key("reset").prop("label", "Reset").prop("variant", "ghost")
          .on("press", Message.Reset())
      ),
      h.row.style({ gap: 12, align: "center" }).children(
        h.kit.toggle.key("down").prop("checked", model.down).prop("label", "Count down")
          .on("change", down => Message.ChangeDirection({ down }))
      ),
      h.row.style({ gap: 12, align: "center" }).children(
        h.text.style({ color: "muted" }).children("Step"),
        h.kit.slider.key("step").prop("value", model.step).prop("min", 1).prop("max", 10).prop("step", 1)
          .prop("width", 200).prop("label", "Step size")
          .on("change", value => Message.ChangeStep({ value })),
        h.text.style({ w: 24 }).children(String(model.step))
      )
    )
})
