/**
 * The M2 presets demo. `PresetPicker` and `Panel` are this app's own Rust registrations
 * (`src/lib.rs`), declared here with `defineRuneView`/`defineRuneContainer`; the preview is
 * plain layout styled with Kit tokens (fonts, radii, elevations, palette colors). "Live preview"
 * mounts a child component whose Subscription ticks while it is shown: hiding it closes its
 * scope, which stops the stream and runs its finalizer.
 */
import * as Subscription from "@effect/ui/Subscription"
import * as UiSchema from "@effect/ui/UiSchema"
import { component, defineRuneContainer, defineRuneView, type Style } from "@just-be/effect-rune"
import * as Duration from "effect/Duration"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import * as Stream from "effect/Stream"

/** `PresetPicker`'s event, matching `PickerEvent` in `src/lib.rs`. */
export const Selected = Schema.TaggedStruct("Selected", { index: Schema.Number })

export const PresetPicker = defineRuneView<
  { readonly options: ReadonlyArray<string>; readonly selected: number },
  typeof Selected.Type
>("PresetPicker", { event: Selected })

export const Panel = defineRuneContainer<{ readonly title: string; readonly description?: string }>("Panel")

/** One look for the preview: spacing, type, corners and depth, all Kit tokens. */
interface Preset {
  readonly name: string
  readonly card: Style
  readonly title: Style
  readonly body: Style
}

export const presets: ReadonlyArray<Preset> = [
  {
    name: "Compact",
    card: { pad: 8, gap: 4, radius: "sm", fill: "card", border: 1 },
    title: { font: "uiMedium" },
    body: { font: "small", color: "muted" }
  },
  {
    name: "Comfortable",
    card: { pad: 16, gap: 8, radius: "md", fill: "card", shadow: "raised" },
    title: { font: "bodyMedium" },
    body: { font: "body", color: "muted" }
  },
  {
    name: "Spacious",
    card: { pad: 24, gap: 12, radius: "xl", fill: "card", shadow: "floating" },
    title: { size: 22, weight: "bold" },
    body: { font: "body", color: "text", lines: 2 }
  }
]

const LiveMessage = UiSchema.TaggedEnum({ Ticked: {} })

/** Ticks every 250 ms while mounted; its finalizer logs when the stream stops. */
export const Live = component({
  name: "Live",
  model: Schema.Number,
  message: LiveMessage
}).make({
  init: () => 0,
  update: { Ticked: ({ model }) => model + 1 },
  view: (h, ticks) =>
    h.row.style({ gap: 8, align: "center" }).children(
      h.text.style({ font: "mono", color: "accent" }).key("ticks").children(`tick ${ticks}`),
      h.text.style({ font: "small", color: "faint" }).children("(stops when hidden)")
    ),
  subscriptions: () => [
    Subscription.make(
      "ticks",
      Stream.tick(Duration.millis(250)).pipe(
        Stream.drop(1),
        Stream.map(() => LiveMessage.Ticked()),
        Stream.ensuring(Effect.sync(() => console.log("live: stopped")))
      )
    )
  ]
})

export const Message = UiSchema.TaggedEnum({
  Picked: { index: Schema.Number },
  ToggledLive: { on: Schema.Boolean }
})

export const Presets = component({
  name: "Presets",
  model: Schema.Struct({ preset: Schema.Number, live: Schema.Boolean }),
  message: Message
}).make({
  init: () => ({ preset: 1, live: false }),
  update: {
    Picked: ({ model }, { index }) => ({ ...model, preset: index }),
    ToggledLive: ({ model }, { on }) => ({ ...model, live: on })
  },
  view: (h, model) => {
    const p = presets[model.preset] ?? presets[0]!
    return h.col.style({ w: "full", h: "full", pad: 24, gap: 16, fill: "bg" }).children(
      h.text.style({ font: "bodyMedium", size: 20 }).children("Presets"),
      PresetPicker(
        { options: presets.map(p => p.name), selected: model.preset },
        ev => Message.Picked({ index: ev.index })
      ).key("picker"),
      Panel<typeof Message.Type>({ title: "Preview", description: `${p.name}: Kit tokens only` }).key("panel")
        .children(
          h.col.key("preview").style(p.card).children(
            h.text.key("preview-title").style(p.title).children(`${p.name} card`),
            h.text.style(p.body).children(
              "Spacing, type, corners and elevation come from the preset; colors from the Kit palette."
            ),
            h.row.style({ gap: 8 }).children(
              h.box.style({ w: 24, h: 24, radius: "full", fill: "accent" }),
              h.box.style({ w: 24, h: 24, radius: "sm", fill: "success" }),
              h.box.style({ w: 24, h: 24, radius: "sm", fill: "warning" }),
              h.box.style({ w: 24, h: 24, radius: "sm", fill: "danger", opacity: 0.6 })
            )
          )
        ),
      h.row.style({ gap: 12, align: "center" }).children(
        h.kit.toggle.key("live").prop("checked", model.live).prop("label", "Live preview")
          .on("change", on => Message.ToggledLive({ on }))
      ),
      model.live ? Live(h, { key: "live-child" }) : null
    )
  }
})
