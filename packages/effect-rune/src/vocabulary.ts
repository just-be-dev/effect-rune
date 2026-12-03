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
import { Component, View } from "effect/ui"
import type { RuneNode } from "./adapter.ts"
import * as Schema from "effect/Schema"
import type {
  ButtonProps,
  CheckboxProps,
  ErrorCardProps,
  ListProps,
  ListRowProps,
  LiveBinding,
  LiveProp,
  PaneChange,
  SegmentedProps,
  SelectProps,
  SheetProps,
  SliderProps,
  SplitViewProps,
  SpringSpec,
  Style,
  TextFieldProps,
  ToggleProps
} from "./protocol/index.ts"

const withStyle = <B extends View.ElementBuilder<any, any, any, any>>(b: B, style: Style): B => {
  const current = b.elementProps["style"] as Style | undefined
  return b.prop("style", current === undefined ? style : { ...current, ...style })
}

const withLive = <B extends View.ElementBuilder<any, any, any, any>>(
  b: B,
  prop: LiveProp,
  live: string,
  smooth: SpringSpec | undefined
): B => {
  const current = (b.elementProps["live"] ?? []) as ReadonlyArray<LiveBinding>
  const binding: LiveBinding = smooth === undefined ? { prop, live } : { prop, live, smooth }
  return b.prop("live", [...current.filter(l => l.prop !== prop), binding])
}

/** A layout tag: children, and `style` for layout and paint. */
export class Layout<Msg> extends View.ContainerBuilder<Msg, never, {}, RuneNode> {
  /** Merges `style` into this element's style (section 4.4). */
  style(style: Style): this {
    return withStyle(this, style)
  }
  /**
   * Binds paint-only `prop` to the `Live` value `live` (section 4.7): `RuneLive.set` moves it
   * on the next frame without a render. `smooth` eases each new value in on that spring.
   */
  live(prop: LiveProp, live: string, smooth?: SpringSpec): this {
    return withLive(this, prop, live, smooth)
  }
  /** Also tells Rune: the key becomes the element's Rune key (springs, focus, tests' `find`). */
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

/**
 * `virtualList`: a scrolling column whose children are its rows. Rune lays out (and, with
 * `EffectView::with_reader`, builds) only the rows in view (section 4.6). Give rows keys.
 */
export class VirtualList<Msg> extends Layout<Msg> {
  /** The estimated row height in points (32 by default); rows may differ, Rune measures them. */
  rowHeight(points: number): this {
    return this.prop("rowHeight", points)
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
  live(prop: LiveProp, live: string, smooth?: SpringSpec): this
}

/** A registered container view: a [`Control`] that also takes Effect children. */
export interface ContainerControl<Msg, Props, Events>
  extends View.ContainerBuilder<Msg, never, Events, RuneNode>
{
  prop<K extends keyof Props & string>(name: K, value: Props[K]): this
  style(style: Style): this
  live(prop: LiveProp, live: string, smooth?: SpringSpec): this
}

class ContainerControlBuilder<Msg> extends View.ContainerBuilder<Msg, never, any, RuneNode> {
  style(style: Style): this {
    return withStyle(this, style)
  }
  live(prop: LiveProp, live: string, smooth?: SpringSpec): this {
    return withLive(this, prop, live, smooth)
  }
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

class ControlBuilder<Msg> extends View.ElementBuilder<Msg, never, any, RuneNode> {
  style(style: Style): this {
    return withStyle(this, style)
  }
  live(prop: LiveProp, live: string, smooth?: SpringSpec): this {
    return withLive(this, prop, live, smooth)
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
  /** A text field. Its `value` is controlled: answer each `change` by setting it (section 4.3). */
  readonly textField: Control<Msg, TextFieldProps, { change: string; submit: undefined }>
  /** The card failures show: a component's fallback can render one. */
  readonly errorCard: Control<Msg, ErrorCardProps, {}>
  /**
   * Rune Kit's list: `select` sends a row's index. With `searchPlaceholder`, a search field
   * above it; its `value` is controlled like a text field's and each edit sends `change`.
   */
  readonly list: Control<Msg, ListProps, { select: number; change: string }>
  /**
   * A row: leading icon, label, optional second line, detail, badge and status. Also the row of
   * a `virtualList`. `select` is a press; a `close` handler adds a close button on hover.
   */
  readonly listRow: Control<Msg, ListRowProps, { select: undefined; close: undefined }>
  readonly checkbox: Control<Msg, CheckboxProps, { change: boolean }>
  /** One option selected by `value` (controlled); `change` sends the picked option's value. */
  readonly segmented: Control<Msg, SegmentedProps, { change: string }>
  /** `segmented` drawn as a tab strip; the panel below it is yours. */
  readonly tabs: Control<Msg, SegmentedProps, { change: string }>
  /**
   * A select. The listbox opens and closes on the Rust side; `value` is controlled and `change`
   * sends the chosen option's value.
   */
  readonly select: Control<Msg, SelectProps, { change: string }>
  /**
   * A modal sheet over the window; its children are the body. `open` is controlled: Escape, the
   * close button and an outside press send `close`.
   */
  readonly sheet: ContainerControl<Msg, SheetProps, { close: undefined }>
  /**
   * Sidebar, main pane and inspector. Children are `[sidebar?, main, inspector?]`, matching the
   * `sidebar` and `inspector` props. Panes resize and collapse on the Rust side; `resize` reports
   * each settled change so the Model can keep it.
   */
  readonly splitView: ContainerControl<Msg, SplitViewProps, { resize: PaneChange }>
}

type Tags<Msg> = {
  readonly row: View.Shorthand<Layout<Msg>>
  readonly col: View.Shorthand<Layout<Msg>>
  readonly box: View.Shorthand<Layout<Msg>>
  readonly text: View.Shorthand<Layout<Msg>>
  readonly spacer: Leaf<Msg>
  readonly virtualList: View.Shorthand<VirtualList<Msg>>
  readonly kit: Kit<Msg>
}

export interface Elements extends View.Elements {
  readonly Tags: Tags<this["Msg"]>
  readonly Host: never
}

const kit: Kit<never> = {
  button: new ControlBuilder("kit.button") as Control<never, ButtonProps, { press: undefined }>,
  toggle: new ControlBuilder("kit.toggle") as Control<never, ToggleProps, { change: boolean }>,
  slider: new ControlBuilder("kit.slider") as Control<never, SliderProps, { change: number }>,
  textField: new ControlBuilder("kit.textField") as Control<
    never,
    TextFieldProps,
    { change: string; submit: undefined }
  >,
  errorCard: new ControlBuilder("kit.errorCard") as Control<never, ErrorCardProps, {}>,
  list: new ControlBuilder("kit.list") as Control<never, ListProps, { select: number; change: string }>,
  listRow: new ControlBuilder("kit.listRow") as Control<
    never,
    ListRowProps,
    { select: undefined; close: undefined }
  >,
  checkbox: new ControlBuilder("kit.checkbox") as Control<never, CheckboxProps, { change: boolean }>,
  segmented: new ControlBuilder("kit.segmented") as Control<never, SegmentedProps, { change: string }>,
  tabs: new ControlBuilder("kit.tabs") as Control<never, SegmentedProps, { change: string }>,
  select: new ControlBuilder("kit.select") as Control<never, SelectProps, { change: string }>,
  sheet: new ContainerControlBuilder("kit.sheet") as ContainerControl<
    never,
    SheetProps,
    { close: undefined }
  >,
  splitView: new ContainerControlBuilder("kit.splitView") as ContainerControl<
    never,
    SplitViewProps,
    { resize: PaneChange }
  >
}

export const vocabulary: View.Vocabulary<Elements> = {
  name: "rune",
  tags: {
    row: View.shorthand(new Layout("row")),
    col: View.shorthand(new Layout("col")),
    box: View.shorthand(new Layout("box")),
    text: View.shorthand(new Layout("text")),
    spacer: new Leaf("spacer"),
    virtualList: View.shorthand(new VirtualList("virtualList")),
    // SAFETY: not a builder but a group of them. effect/ui only copies `tags` onto the helper's
    // prototype (View.ts `Object.assign(Made.prototype, elements.tags)`), so `h.kit.button` works.
    kit: kit as unknown as View.ElementBuilder<any, any, any, any>
  },
  textParents: ["text"]
}

/** Defines an `effect/ui` component whose `h` has the Rune vocabulary. */
export const component: Component.Define<Elements> = Component.withElements(vocabulary)

/** What `defineRuneView` takes besides the name. */
export interface RuneViewOptions<Ev> {
  /**
   * Decodes the view's `event` payload before the handler sees it. A payload that does not
   * decode is a contract bug between the Rust registration and the TS: the dispatch throws.
   */
  readonly event?: Schema.Codec<Ev, any> | undefined
}

/** An app's registered view (`Registration::leaf` in Rust), as a function of its props. */
export interface RuneView<Props, Ev> {
  /** The registration's name, as the Rust `Registry` knows it. */
  readonly viewName: string
  readonly event: Schema.Codec<Ev, any> | undefined
  <Msg = never>(props: Props, onEvent?: (event: Ev) => Msg | undefined): Control<Msg, Props, { event: Ev }>
}

/** An app's registered container (`Registration::container` in Rust). */
export interface RuneContainer<Props, Ev> {
  /** The registration's name, as the Rust `Registry` knows it. */
  readonly viewName: string
  readonly event: Schema.Codec<Ev, any> | undefined
  <Msg = never>(
    props: Props,
    onEvent?: (event: Ev) => Msg | undefined
  ): ContainerControl<Msg, Props, { event: Ev }>
}

const setUp = <B extends View.ElementBuilder<any, any, any, any>, Props extends object, Ev>(
  b: B,
  props: Props,
  event: Schema.Codec<Ev, any> | undefined,
  onEvent: ((event: Ev) => unknown) | undefined
): B => {
  let out = b
  for (const [name, value] of Object.entries(props)) out = out.prop(name, value)
  if (onEvent === undefined) return out
  const decode = event === undefined ? (u: unknown) => u as Ev : Schema.decodeUnknownSync(event)
  return out.on("event", (payload: unknown) => onEvent(decode(payload)))
}

/**
 * Declares a view the Rust side registers under `name` (docs/DESIGN.md section 5). Props become
 * the record's `props`; `onEvent` maps what the registration's `Emit::send` sends to a message.
 *
 * ```ts
 * const PresetPicker = defineRuneView<{ options: string[]; selected: number }, Picked>(
 *   "PresetPicker", { event: Picked }
 * )
 * PresetPicker({ options, selected }, ev => Message.Picked({ index: ev.index }))
 * ```
 */
export const defineRuneView = <Props extends object, Ev = never>(
  name: string,
  options: RuneViewOptions<Ev> = {}
): RuneView<Props, Ev> => {
  const base = new ControlBuilder(`view:${name}`)
  const view = (props: Props, onEvent?: (event: Ev) => unknown) =>
    setUp(base, props, options.event, onEvent)
  // SAFETY: `view` returns a builder of tag `view:<name>` with the props and the decoding
  // handler set; the call signature's Msg is only a type parameter of the result.
  return Object.assign(view, { viewName: name, event: options.event }) as unknown as RuneView<Props, Ev>
}

/**
 * [`defineRuneView`] for a registration that lays out Effect children. Without a handler, name
 * the component's message type so the children can send it: `Card<Message>({ title })`.
 */
export const defineRuneContainer = <Props extends object, Ev = never>(
  name: string,
  options: RuneViewOptions<Ev> = {}
): RuneContainer<Props, Ev> => {
  const base = new ContainerControlBuilder(`view:${name}`)
  const view = (props: Props, onEvent?: (event: Ev) => unknown) =>
    setUp(base, props, options.event, onEvent)
  // SAFETY: as in `defineRuneView`.
  return Object.assign(view, { viewName: name, event: options.event }) as unknown as RuneContainer<Props, Ev>
}
