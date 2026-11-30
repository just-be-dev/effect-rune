/**
 * The tags `h` gets in a Rune component (docs/DESIGN.md section 4.2): Rune's layout blocks, named
 * as rune-luau names them, and Kit controls under `h.kit`.
 *
 * ```ts
 * h.col.style({ gap: 12, pad: 24 }).children(
 *   h.text(`Count: ${model.count}`),
 *   h.kit.button.prop("label", "Increment").on("press", Message.Increment())
 * )
 * ```
 */
import * as Component from "@effect/ui/Component"
import * as View from "@effect/ui/View"
import type { RuneNode } from "./adapter.ts"
import type { ButtonProps, SliderProps, Style, ToggleProps } from "./protocol/index.ts"

const withStyle = <B extends View.ElementBuilder<any, any, any, any>>(b: B, style: Style): B => {
  const current = b.props["style"] as Style | undefined
  return b.prop("style", current === undefined ? style : { ...current, ...style })
}

/** A layout tag: children, and `style` for layout and paint. */
export class Layout<Msg> extends View.ContainerBuilder<Msg, never, {}, RuneNode> {
  /** Merges `style` into this element's style (section 4.4). */
  style(style: Style): this {
    return withStyle(this, style)
  }
  /** Also tells Rune: the key becomes the element's Rune key (springs, focus, tests' `find`). */
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

/** A leaf tag (`spacer`): `style` but no children. */
export class Leaf<Msg> extends View.ElementBuilder<Msg, never, {}, RuneNode> {
  style(style: Style): this {
    return withStyle(this, style)
  }
  /** Also tells Rune: the key becomes the element's Rune key (springs, focus, tests' `find`). */
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

/** A registered view: typed props, typed events, and `style` for its outer box. */
export interface Control<Msg, Props, Events> extends View.ElementBuilder<Msg, never, Events, RuneNode> {
  prop<K extends keyof Props & string>(name: K, value: Props[K]): this
  style(style: Style): this
}

class ControlBuilder<Msg> extends View.ElementBuilder<Msg, never, any, RuneNode> {
  style(style: Style): this {
    return withStyle(this, style)
  }
  /** Also tells Rune: the key becomes the element's Rune key (springs, focus, tests' `find`). */
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

/** Kit controls (`effect_rune::kit`). `undefined` payloads are unit events. */
export interface Kit<Msg> {
  readonly button: Control<Msg, ButtonProps, { press: undefined }>
  readonly toggle: Control<Msg, ToggleProps, { change: boolean }>
  readonly slider: Control<Msg, SliderProps, { change: number }>
}

type Tags<Msg> = {
  readonly row: View.Shorthand<Layout<Msg>>
  readonly col: View.Shorthand<Layout<Msg>>
  readonly box: View.Shorthand<Layout<Msg>>
  readonly text: View.Shorthand<Layout<Msg>>
  readonly spacer: Leaf<Msg>
  readonly kit: Kit<Msg>
}

export interface Elements extends View.Elements {
  readonly Tags: Tags<this["Msg"]>
  readonly Host: never
}

const kit: Kit<never> = {
  button: new ControlBuilder("kit.button") as Control<never, ButtonProps, { press: undefined }>,
  toggle: new ControlBuilder("kit.toggle") as Control<never, ToggleProps, { change: boolean }>,
  slider: new ControlBuilder("kit.slider") as Control<never, SliderProps, { change: number }>
}

export const vocabulary: View.Vocabulary<Elements> = {
  name: "rune",
  tags: {
    row: View.shorthand(new Layout("row")),
    col: View.shorthand(new Layout("col")),
    box: View.shorthand(new Layout("box")),
    text: View.shorthand(new Layout("text")),
    spacer: new Leaf("spacer"),
    // SAFETY: not a builder but a group of them. @effect/ui only copies `tags` onto the helper's
    // prototype (View.ts `Object.assign(Made.prototype, elements.tags)`), so `h.kit.button` works.
    kit: kit as unknown as View.ElementBuilder<any, any, any, any>
  },
  textParents: ["text"]
}

/** Defines an `@effect/ui` component whose `h` has the Rune vocabulary. */
export const component: Component.Define<Elements> = Component.withElements(vocabulary)
