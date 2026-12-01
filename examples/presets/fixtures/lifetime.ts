/**
 * Headless fixture (tests/lifetimes.rs): scoped resources in child components and the root.
 * Every acquire and release is a `console.log` line the test reads back in order. Releases
 * sleep first, so they are async finalizers that teardown must wait for.
 */
import * as Command from "@effect/ui/Command"
import * as UiSchema from "@effect/ui/UiSchema"
import { component, RuneApp } from "@just-be/effect-rune"
import * as Duration from "effect/Duration"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"

const resource = (name: string) =>
  Effect.acquireRelease(
    Effect.sync(() => console.log(`acquire ${name}`)),
    () => Effect.sleep(Duration.millis(10)).pipe(Effect.andThen(Effect.sync(() => console.log(`release ${name}`))))
  )

/** Holds two resources until interrupted; they release in reverse order. */
const Hold = Command.make("Hold", { args: { name: Schema.String } }, ({ name }) =>
  Effect.scoped(Effect.gen(function*() {
    yield* resource(`${name}.a`)
    yield* resource(`${name}.b`)
    return yield* Effect.never
  })))

const Holder = component({
  name: "Holder",
  props: Schema.Struct({ id: Schema.Number }),
  model: Schema.Null,
  message: Schema.Never
}).make({
  init: $ => $.set(null).run(Hold.make({ name: String($.props.id) })),
  update: $ => $.model,
  view: (h) => h.text.key("holder").children(`holder ${h.props.id}`)
})

const Message = UiSchema.TaggedEnum({ Replace: {}, Hide: {} })

const Lifetime = component({
  name: "Lifetime",
  model: Schema.Struct({ gen: Schema.Number, shown: Schema.Boolean }),
  message: Message
}).make({
  init: $ => $.set({ gen: 1, shown: true }).run(Hold.make({ name: "root" })),
  update: {
    Replace: ({ model }) => ({ ...model, gen: model.gen + 1 }),
    Hide: ({ model }) => ({ ...model, shown: false })
  },
  view: (h, model) =>
    h.col.children(
      h.kit.button.key("replace").prop("label", "Replace").on("press", Message.Replace()),
      h.kit.button.key("hide").prop("label", "Hide").on("press", Message.Hide()),
      model.shown ? Holder(h, { key: `holder-${model.gen}`, props: { id: model.gen } }) : null
    )
})

RuneApp.run(Lifetime, {})
