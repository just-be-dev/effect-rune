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
import type { Chords, PlatformChords } from "./chord.ts"
import * as Schema from "effect/Schema"
import type {
  ButtonProps,
  CopyEvent,
  DropEvent,
  CheckboxProps,
  ErrorCardProps,
  FindResult,
  HighlightPress,
  ImageErrorEvent,
  ImageLoadEvent,
  ImageProps,
  LinkEvent,
  ListProps,
  ListRowProps,
  LiveBinding,
  LiveProp,
  MarkdownProps,
  MenuRole,
  MermaidErrorEvent,
  MermaidProps,
  PasteEvent,
  PopoverKey,
  PopoverPlacement,
  ShortcutScope,
  PaneChange,
  SegmentedProps,
  SelectProps,
  SheetProps,
  SliderProps,
  SplitViewProps,
  SpringSpec,
  Style,
  TextAreaProps,
  TextFieldProps,
  TextHighlight,
  TextRangeSelection,
  TextSelection,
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
 * What `h.text` and `kit.markdown` send about text ranges (section 4.9). `selection` is the
 * user's selection inside the element, in UTF-16 offsets of its text (an `h.text`) or `source`
 * (`kit.markdown`), sent when a drag releases or the keyboard selects, and `undefined` when it
 * clears or leaves (a unit payload); `highlightPress` names the highlight pressed.
 */
export interface TextRangeEvents {
  readonly selection: TextRangeSelection | undefined
  readonly highlightPress: HighlightPress
}

/**
 * `h.text`: a [`Layout`] whose text can be made selectable and carry highlights (section 4.9).
 *
 * ```ts
 * h.text.key("quote").selectable().highlights([{ start: 4, end: 9, id: "c1", tone: "info" }])
 *   .on("selection", s => Message.Selected({ selection: s }))
 *   .children(quote)
 * ```
 */
export class Text<Msg> extends View.ContainerBuilder<Msg, never, TextRangeEvents, RuneNode> {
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
  /** People can select and copy it; a selection may run on into other selectable texts. */
  selectable(selectable = true): this {
    return this.prop("selectable", selectable)
  }
  /**
   * Paints `highlights` (UTF-16 ranges of the text) behind it. Paint only: text and line breaks
   * stay put. A highlight with an `id` sends `highlightPress` when pressed, and a popover can
   * hang from it (`h.popover.anchor(key).highlight(id)`).
   */
  highlights(highlights: ReadonlyArray<TextHighlight>): this {
    return this.prop("highlights", highlights)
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

const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"

// No `btoa`: the runtime (QuickJS) and the bare tsconfig have no DOM.
const base64 = (bytes: Uint8Array): string => {
  const out: Array<string> = []
  for (let i = 0; i < bytes.length; i += 3) {
    const a = bytes[i]!, b = bytes[i + 1], c = bytes[i + 2]
    const n = (a << 16) | ((b ?? 0) << 8) | (c ?? 0)
    out.push(
      B64[n >> 18]! + B64[(n >> 12) & 63]! + (b === undefined ? "=" : B64[(n >> 6) & 63]!) +
        (c === undefined ? "=" : B64[n & 63]!)
    )
  }
  return out.join("")
}

/** A `data:` URL holding `bytes` (`kit.image`'s `src` for in-memory pictures). */
export const dataUrl = (bytes: Uint8Array, mime: string): string => `data:${mime};base64,${base64(bytes)}`

/** `kit.image`: a [`Control`] that also takes in-memory bytes. */
export interface ImageControl<Msg> extends Control<Msg, ImageProps, { load: ImageLoadEvent; error: ImageErrorEvent }> {
  /** Shows `bytes` (PNG, JPEG, GIF, WebP, SVG…) of type `mime`, sent as a `data:` URL. */
  bytes(bytes: Uint8Array, mime: string): this
}

class ImageBuilder<Msg> extends ControlBuilder<Msg> {
  bytes(bytes: Uint8Array, mime: string): this {
    return this.prop("src", dataUrl(bytes, mime))
  }
}

/** Kit controls (`effect_rune::kit`). `undefined` payloads are unit events. */
export interface Kit<Msg> {
  readonly button: Control<Msg, ButtonProps, { press: undefined }>
  readonly toggle: Control<Msg, ToggleProps, { change: boolean }>
  readonly slider: Control<Msg, SliderProps, { change: number }>
  /** A text field. Its `value` is controlled: answer each `change` by setting it (section 4.3). */
  readonly textField: Control<Msg, TextFieldProps, { change: string; submit: undefined }>
  /**
   * A multi-line editor (section 4.5): grows from `rows` to `maxRows` lines, then scrolls. Its
   * `value` is controlled like a text field's. Return types a newline; `submit` is sent on ⌘↩
   * (Ctrl+Enter off macOS) or `submitKeys`. `selection` carries the caret and selection in
   * UTF-16 code units (`value.slice(anchor, focus)`); `paste` an image (base64 PNG) or copied
   * files, while a text paste just edits; `drop` files dropped on it.
   */
  readonly textArea: Control<Msg, TextAreaProps, TextAreaEvents>
  /** The card failures show: a component's fallback can render one. */
  readonly errorCard: Control<Msg, ErrorCardProps, {}>
  /**
   * Rune Kit's list: `select` sends a row's index. With `searchPlaceholder`, a search field
   * above it; its `value` is controlled like a text field's and each edit sends `change`.
   */
  readonly list: Control<Msg, ListProps, { select: number; change: string }>
  /**
   * Markdown (`source`), selectable and wrapping. `link` sends the destination and its words:
   * route it yourself (`RuneServices.Url.open`, or navigate). Code blocks are highlighted and
   * get a copy button (`copy`); images that fail send `imageError`. `highlights` paint ranges of
   * `source`; `find` paints a query's matches (`find` sends their count); `selection` and
   * `highlightPress` as on `h.text`, with `source` offsets (section 4.9).
   */
  readonly markdown: Control<Msg, MarkdownProps, MarkdownEvents>
  /** A Mermaid diagram (`source`). One that does not draw shows its error and sends `error`. */
  readonly mermaid: Control<Msg, MermaidProps, { error: MermaidErrorEvent }>
  /**
   * A picture from a path, URL or `data:` URL (`src`), or bytes (`.bytes(data, mime)`).
   * `load` sends its size once it decodes, `error` why it will not show (alt text shows instead).
   */
  readonly image: ImageControl<Msg>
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

/**
 * `h.shortcut` (section 4.8): a keyboard shortcut, live while it is mounted. Draws nothing.
 * `fire` is sent when its keys are pressed in the window, unless the focused text field takes
 * them (what it types, and its own editing chords such as ⌘A).
 *
 * ```ts
 * h.shortcut.keys("mod+f").on("fire", Message.Find())
 * ```
 */
export class Shortcut<Msg> extends View.ElementBuilder<Msg, never, { fire: undefined }, RuneNode> {
  /** The chord(s) that fire it, with other chords on some platforms. */
  keys(keys: Chords, platforms?: PlatformChords): this {
    const b = this.prop("keys", keys)
    return platforms === undefined ? b : b.prop("platforms", platforms)
  }
  /**
   * `"window"` (the default): anywhere in the window. `"focusWithin"`: only while focus is inside
   * the shortcut's parent element, which then wins over a window shortcut with the same keys.
   */
  scope(scope: ShortcutScope): this {
    return this.prop("scope", scope)
  }
  disabled(disabled = true): this {
    return this.prop("disabled", disabled)
  }
  /** Fires again while the key auto-repeats. */
  repeat(repeat = true): this {
    return this.prop("repeat", repeat)
  }
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

/**
 * `h.menu` (section 4.8): a menu in the app's menu bar titled `title`, or a submenu when inside
 * another menu. Its children are `h.menuItem`s, `h.menuSeparator`s and submenus. Draws nothing.
 */
export class Menu<Msg> extends View.ContainerBuilder<Msg, never, {}, RuneNode> {
  title(title: string): this {
    return this.prop("title", title)
  }
  /** Puts the items in the application menu (macOS: the one named after the app). */
  app(app = true): this {
    return this.prop("app", app)
  }
  /** Disables every item in it. */
  disabled(disabled = true): this {
    return this.prop("disabled", disabled)
  }
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

/**
 * `h.menuItem` (section 4.8): `select` is sent when it is picked or its keys are pressed (keys
 * behave as an `h.shortcut`'s). A `role` makes it a standard item: label and keys come from the
 * platform, and the action runs (undo and the clipboard on the focused field, minimize, quit, …).
 * On macOS, standard items the system menus already have are not repeated.
 *
 * ```ts
 * h.menuItem.label("Run").keys("mod+r").disabled(!model.canRun).on("select", Message.Run())
 * ```
 */
export class MenuItem<Msg> extends View.ElementBuilder<Msg, never, { select: undefined }, RuneNode> {
  label(label: string): this {
    return this.prop("label", label)
  }
  /** The key equivalent: shown in the menu, and pressed anywhere in the window. */
  keys(keys: Chords, platforms?: PlatformChords): this {
    const b = this.prop("keys", keys)
    return platforms === undefined ? b : b.prop("platforms", platforms)
  }
  role(role: MenuRole): this {
    return this.prop("role", role)
  }
  disabled(disabled = true): this {
    return this.prop("disabled", disabled)
  }
  /** Shows a check mark. */
  checked(checked = true): this {
    return this.prop("checked", checked)
  }
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

/** What `kit.markdown` sends. */
export interface MarkdownEvents extends TextRangeEvents {
  readonly link: LinkEvent
  readonly copy: CopyEvent
  readonly imageError: ImageErrorEvent
  readonly find: FindResult
}

/** What `kit.textArea` sends. */
export interface TextAreaEvents {
  readonly change: string
  readonly selection: TextSelection
  readonly submit: undefined
  readonly focus: undefined
  readonly blur: undefined
  readonly paste: PasteEvent
  readonly drop: DropEvent
}

/**
 * `h.popover` (section 4.5): its children on a raised surface that hangs from the element keyed
 * `anchor`, or with `.caret()` from the caret of the text input there, following it. It sits
 * above the window (outside its parent's layout), flips to the other side at a window edge, and
 * is open while it is mounted. While focus is inside `anchor`, a popover listening to `key`
 * gets ↑ ↓ ↩ ⇥ and Esc (unmodified) before the focused field; letters still type.
 *
 * ```ts
 * h.popover.anchor("composer").caret().on("key", k => Message.MentionKey({ key: k })).children(...)
 * ```
 */
export class Popover<Msg> extends View.ContainerBuilder<Msg, never, { key: PopoverKey }, RuneNode> {
  /** The Rune key (`.key(..)`) of the element it hangs from. */
  anchor(key: string): this {
    return this.prop("anchor", key)
  }
  /** Hang from the caret of the focused text input at or inside the anchor. */
  caret(caret = true): this {
    return this.prop("caret", caret)
  }
  /**
   * Hang from the window's text selection in read-only text (the box around its lines) while
   * there is one, else from the anchor: a "Comment" button over the selected words.
   */
  selection(selection = true): this {
    return this.prop("selection", selection)
  }
  /** Hang from highlight `id` of the `h.text` or `kit.markdown` that is the anchor. */
  highlight(id: string): this {
    return this.prop("highlight", id)
  }
  /** Which side and end of the anchor (`"bottomStart"` by default). */
  placement(placement: PopoverPlacement): this {
    return this.prop("placement", placement)
  }
  /** Points between the anchor and the surface (4 by default). */
  gap(points: number): this {
    return this.prop("gap", points)
  }
  width(points: number): this {
    return this.prop("width", points)
  }
  /** Draw the children without Kit's raised surface. */
  bare(bare = true): this {
    return this.prop("bare", bare)
  }
  style(style: Style): this {
    return withStyle(this, style)
  }
  override key(key: string): this {
    return super.key(key).prop("key", key)
  }
}

type Tags<Msg> = {
  readonly row: View.Shorthand<Layout<Msg>>
  readonly col: View.Shorthand<Layout<Msg>>
  readonly box: View.Shorthand<Layout<Msg>>
  readonly text: View.Shorthand<Text<Msg>>
  readonly spacer: Leaf<Msg>
  readonly virtualList: View.Shorthand<VirtualList<Msg>>
  readonly kit: Kit<Msg>
  readonly shortcut: Shortcut<Msg>
  readonly menu: View.Shorthand<Menu<Msg>>
  readonly menuItem: MenuItem<Msg>
  readonly menuSeparator: View.ElementBuilder<Msg, never, {}, RuneNode>
  readonly popover: View.Shorthand<Popover<Msg>>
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
  textArea: new ControlBuilder("kit.textArea") as Control<never, TextAreaProps, TextAreaEvents>,
  errorCard: new ControlBuilder("kit.errorCard") as Control<never, ErrorCardProps, {}>,
  list: new ControlBuilder("kit.list") as Control<never, ListProps, { select: number; change: string }>,
  markdown: new ControlBuilder("kit.markdown") as Control<never, MarkdownProps, MarkdownEvents>,
  mermaid: new ControlBuilder("kit.mermaid") as Control<never, MermaidProps, { error: MermaidErrorEvent }>,
  // SAFETY: ImageBuilder has `bytes` and ControlBuilder's methods; the cast only narrows the
  // untyped `any` events and props to ImageControl's (as the other controls do).
  image: new ImageBuilder("kit.image") as unknown as ImageControl<never>,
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
    text: View.shorthand(new Text("text")),
    spacer: new Leaf("spacer"),
    virtualList: View.shorthand(new VirtualList("virtualList")),
    // SAFETY: not a builder but a group of them. effect/ui only copies `tags` onto the helper's
    // prototype (View.ts `Object.assign(Made.prototype, elements.tags)`), so `h.kit.button` works.
    kit: kit as unknown as View.ElementBuilder<any, any, any, any>,
    shortcut: new Shortcut("shortcut"),
    menu: View.shorthand(new Menu("menu")),
    menuItem: new MenuItem("menuItem"),
    menuSeparator: new View.ElementBuilder("menuSeparator"),
    popover: View.shorthand(new Popover("popover"))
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
