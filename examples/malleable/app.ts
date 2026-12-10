/**
 * A minimal malleable app (docs/DESIGN.md section 8, "Live state and live code"): the counter on
 * the left is code you edit in the editor on the right, inside the running app. Apply type-checks
 * the project and reloads it; state comes back through `LiveStore`; a type error blocks the swap.
 */
import { component } from "@just-be/effect-rune"
import { UiSchema } from "effect/ui"
import * as Schema from "effect/Schema"
import { Counter } from "./counter.ts"
import { Editor } from "./editor.ts"

const Message = UiSchema.TaggedEnum({ ToggledEditor: {} })

export const App = component({
  name: "Malleable",
  model: Schema.Struct({ editor: Schema.Boolean }),
  message: Message
}).make({
  init: () => ({ editor: true }),
  update: { ToggledEditor: ({ model }) => ({ editor: !model.editor }) },
  view: (h, model) =>
    h.row.style({ w: "full", h: "full", gap: 16, pad: 16, pt: 40, fill: "bg", align: "start" }).children(
      h.menu.title("View").children(
        h.menuItem.key("menu-editor").label("Show Editor").keys("mod+e").checked(model.editor)
          .on("select", Message.ToggledEditor())
      ),
      h.box.style({ w: model.editor ? 300 : "full" }).children(Counter(h, { key: "counter" })),
      model.editor ? h.box.style({ grow: 1, h: "full" }).children(Editor(h, { key: "editor" })) : null
    )
})
