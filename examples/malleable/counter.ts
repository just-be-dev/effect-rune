/**
 * The part of the malleable demo you edit from inside the app (the editor on the right opens
 * this file). Its Model persists through `LiveStore`, so the count and the log come back after
 * every restart. Try:
 *
 * - a view edit (the title, a label) or an `init` edit (`step: 1` to `step: 5`): hot swaps, the
 *   running Model stays, so the step stays 1 (`init` only counts when there is no snapshot);
 * - `count: Schema.Number` to `count: Schema.String`: the Model schema changed, so the script
 *   restarts; the snapshot no longer fits, the counter starts fresh and the editor lists the
 *   fallback; Undo restarts again and the old count comes back;
 * - `count: String(model.count)` in `Increment`: the type check rejects it and nothing reloads.
 */
import { LiveStore, component } from "@just-be/effect-rune"
import { UiSchema } from "effect/ui"
import * as Schema from "effect/Schema"

const Model = Schema.Struct({
  count: Schema.Number,
  step: Schema.Number,
  log: Schema.Array(Schema.String)
})
type Model = typeof Model.Type

const Message = UiSchema.TaggedEnum({
  Increment: {},
  Decrement: {},
  Reset: {}
})

const logged = (model: Model, line: string): Model["log"] => [line, ...model.log].slice(0, 8)

export const Counter = LiveStore.persist(component({
  name: "Counter",
  model: Model,
  message: Message
}).make({
  init: () => ({ count: 0, step: 1, log: [] }),
  update: {
    Increment: ({ model }) => ({ ...model, count: model.count + model.step, log: logged(model, `+${model.step}`) }),
    Decrement: ({ model }) => ({ ...model, count: model.count - model.step, log: logged(model, `−${model.step}`) }),
    Reset: ({ model }) => ({ ...model, count: 0, log: logged(model, "reset") })
  },
  view: (h, model) =>
    h.col.style({ gap: 12, pad: 16, radius: 10, fill: "card", w: "full" }).children(
      h.text.style({ font: "bodyMedium", size: 18 }).children("Counter"),
      h.text.key("count").style({ size: 40, font: "mono" }).children(String(model.count)),
      h.row.style({ gap: 8 }).children(
        h.kit.button.key("dec").prop("label", `−${model.step}`).on("press", Message.Decrement()),
        h.kit.button.key("inc").prop("label", `+${model.step}`).prop("variant", "submit").on("press", Message.Increment()),
        h.kit.button.key("reset").prop("label", "Reset").prop("variant", "ghost").on("press", Message.Reset())
      ),
      h.col.key("log").style({ gap: 2 }).children(
        ...model.log.map((line, i) => h.text.key(`log-${i}`).style({ font: "small", color: "muted" }).children(line))
      )
    )
}))
