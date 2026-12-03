/**
 * Focus and scroll Commands (docs/DESIGN.md section 3.2, `Commit.requests`): Rune's versions of
 * `HtmlCommand.focus`/`blur`/`scrollIntoView`. Each runs after the render its `update` caused has
 * committed, finds the node its ref names, and queues a request that Rust carries out through `Tx`
 * once it has applied that commit.
 *
 * ```ts
 * const Name = Renderer.ref<RuneNode>("name")
 * // view:   h.kit.textField.ref(Name)
 * // update: $.run(RuneCommand.focus(Name, () => Message.Focused()))
 * ```
 *
 * `setSelection` and `insertText` edit a text input's selection and text in place (an
 * @-mention completing); offsets are UTF-16 code units, as JS strings count them.
 * `scrollToHighlight` and `clearSelection` serve read-only text (section 4.9): find next, and
 * dropping the selection a comment was made on.
 */
import { Command, Renderer } from "effect/ui"
import * as Context from "effect/Context"
import * as Effect from "effect/Effect"
import * as Option from "effect/Option"
import * as Schema from "effect/Schema"
import type { RuneNode } from "./adapter.ts"
import type { Request } from "./protocol/index.ts"

/**
 * The Rune host marker: what the ref Commands use to reach the surface. `RuneApp` provides it;
 * a test fakes it with `Layer.succeed(RuneHost, { request })`.
 */
export class RuneHost extends Context.Service<RuneHost, {
  /** Queues `request` for the next commit. */
  readonly request: (request: Request) => void
  /**
   * Sets the `Live` value `name` (docs/DESIGN.md section 4.7): no commit, Rune samples it on the
   * next frame. A number, or a point `[x, y]` for `offset`.
   */
  readonly setLive: (name: string, value: LiveValue) => void
  /**
   * Starts host function `name` with `args`; `done(ok, value)` is called once when it settles.
   * Returns a function that cancels it (then `done` is never called).
   */
  readonly call: (name: string, args: unknown, done: (ok: boolean, value: unknown) => void) => () => void
  /**
   * Opens host stream `name` with `args` (docs/DESIGN.md, "Host streams"). `wake` is called
   * (on the JS thread) after a pull that found nothing, once there is more. Throws when `name` is
   * not registered. Optional so hosts that predate streams still type-check; `RuneHostFn.stream`
   * fails with `HostCallError` without it.
   */
  readonly stream?: ((name: string, args: unknown, buffer: StreamBuffer, wake: () => void) => HostStream) | undefined
}>()("@just-be/effect-rune/RuneHost") {}

/** What a `Live` value holds: a number, or a point for `offset`. */
export type LiveValue = number | readonly [number, number]

/**
 * The bounded buffer between a host stream's producer and the script. When it is full,
 * `suspend` holds the producer back (nothing is lost), `dropping` drops the new value, `sliding`
 * drops the oldest. Defaults: 256, `suspend`.
 */
export interface StreamBuffer {
  readonly capacity?: number | undefined
  readonly strategy?: "suspend" | "dropping" | "sliding" | undefined
}

/** How a host stream ended: its producer returned `Ok`, returned `Err(error)`, or broke. */
export type StreamEnd =
  | { readonly _tag: "Done" }
  | { readonly _tag: "Failed"; readonly error: unknown }
  | { readonly _tag: "Broken"; readonly message: string }

/** One pull: everything buffered, and the end once nothing is left before it. */
export interface StreamBatch {
  readonly items: ReadonlyArray<unknown>
  readonly end?: StreamEnd | undefined
}

/** An open host stream. */
export interface HostStream {
  /** Takes what arrived. No items and no end arms the stream's `wake`. */
  readonly pull: () => StreamBatch
  /** Stops listening: the producer's sends fail from now on. */
  readonly close: () => void
}

declare module "effect/ui/Command" {
  interface FrameworkServices {
    readonly RuneHost: RuneHost
  }
}

/** What the ref Commands report: whether the ref named a node in the tree. */
export interface Found {
  readonly found: boolean
}

/** Where `scrollIntoView` puts the node: just into view (`nearest`), or centered. */
export interface ScrollOptions {
  readonly block?: "nearest" | "center" | undefined
}

// effect/ui runs Commands marked with this symbol right after the render commit (as its
// HtmlCommand ref Commands are), so the ref resolves to the node that render made. The symbol is
// internal to effect/ui; `Symbol.for` gives the same one.
const onCommit: unique symbol = Symbol.for("effect/ui/Command/onCommit") as any
const onCommitOptions = <const In extends Command.ArgsInput>(args: In): { readonly args: In } =>
  ({ args, [onCommit]: true }) as { readonly args: In }

const found = (
  ref: Renderer.Ref<any>,
  f: (node: RuneNode) => Request
): Effect.Effect<Found, never, Renderer.Refs | RuneHost> =>
  Effect.gen(function*() {
    const refs = yield* Renderer.Refs
    const node = (yield* refs.lookup(ref)) as Option.Option<RuneNode>
    if (Option.isNone(node) || !node.value.alive) return { found: false }
    const host = yield* RuneHost
    host.request(f(node.value))
    return { found: true }
  })

/** The Command behind `focus`, for a story's `.resolve(RuneCommand.Focus, { found })`. */
export const Focus: Command.Factory<{ readonly ref: Renderer.Ref<any>; readonly ring?: boolean | undefined }, Found> =
  Command.make(
    "RuneCommand.focus",
    onCommitOptions({ ref: Renderer.Ref, ring: Schema.optional(Schema.Boolean) }),
    ({ ref, ring }) => found(ref, node => ({ _tag: "Focus", node: node.id, ring: ring ?? false }))
  )

/** The Command behind `blur`. */
export const Blur: Command.Factory<{ readonly ref: Renderer.Ref<any> }, Found> = Command.make(
  "RuneCommand.blur",
  onCommitOptions({ ref: Renderer.Ref }),
  ({ ref }) => found(ref, () => ({ _tag: "Blur" }))
)

/** The Command behind `scrollIntoView`. */
export const ScrollIntoView: Command.Factory<
  { readonly ref: Renderer.Ref<any>; readonly center?: boolean | undefined },
  Found
> = Command.make(
  "RuneCommand.scrollIntoView",
  onCommitOptions({ ref: Renderer.Ref, center: Schema.optional(Schema.Boolean) }),
  ({ center, ref }) =>
    found(ref, node => center === true ? { _tag: "ScrollCenter", node: node.id } : { _tag: "ScrollIntoView", node: node.id })
)

/** The Command behind `scrollToBottom`. */
export const ScrollToBottom: Command.Factory<{ readonly ref: Renderer.Ref<any> }, Found> = Command.make(
  "RuneCommand.scrollToBottom",
  onCommitOptions({ ref: Renderer.Ref }),
  ({ ref }) => found(ref, node => ({ _tag: "ScrollToBottom", node: node.id }))
)

/** The Command behind `setSelection`. */
export const SetSelection: Command.Factory<
  { readonly ref: Renderer.Ref<any>; readonly anchor: number; readonly focus: number },
  Found
> = Command.make(
  "RuneCommand.setSelection",
  onCommitOptions({ ref: Renderer.Ref, anchor: Schema.Number, focus: Schema.Number }),
  ({ anchor, focus, ref }) => found(ref, node => ({ _tag: "SetSelection", node: node.id, anchor, focus }))
)

/** The Command behind `insertText`. */
export const InsertText: Command.Factory<
  {
    readonly ref: Renderer.Ref<any>
    readonly text: string
    readonly from?: number | undefined
    readonly to?: number | undefined
  },
  Found
> = Command.make(
  "RuneCommand.insertText",
  onCommitOptions({
    ref: Renderer.Ref,
    text: Schema.String,
    from: Schema.optional(Schema.Number),
    to: Schema.optional(Schema.Number)
  }),
  ({ from, ref, text, to }) =>
    found(ref, node => ({
      _tag: "InsertText",
      node: node.id,
      text,
      ...(from === undefined ? {} : { from }),
      ...(to === undefined ? {} : { to })
    }))
)

/** The Command behind `scrollToHighlight`. */
export const ScrollToHighlight: Command.Factory<
  { readonly ref: Renderer.Ref<any>; readonly id: string; readonly center?: boolean | undefined },
  Found
> = Command.make(
  "RuneCommand.scrollToHighlight",
  onCommitOptions({ ref: Renderer.Ref, id: Schema.String, center: Schema.optional(Schema.Boolean) }),
  ({ center, id, ref }) =>
    found(ref, node => ({ _tag: "ScrollToHighlight", node: node.id, id, center: center === true }))
)

/** The Command behind `clearSelection`. */
export const ClearSelection: Command.Factory<{}, void> = Command.make(
  "RuneCommand.clearSelection",
  onCommitOptions({}),
  () =>
    Effect.gen(function*() {
      const host = yield* RuneHost
      host.request({ _tag: "ClearSelection" })
    })
)

/**
 * Focuses the node `ref` names (a text field, a button), and sends `f`'s message. `ring` shows
 * the keyboard focus ring, as focus by Tab does.
 */
export const focus = <Msg>(
  ref: Renderer.Ref<RuneNode>,
  f: (result: Found) => Msg,
  options?: { readonly ring?: boolean | undefined }
) => Command.map(Focus.make(options?.ring === undefined ? { ref } : { ref, ring: options.ring }), f)

/** Takes focus away from whatever has it (Rune has one focus per window), if `ref` is shown. */
export const blur = <Msg>(ref: Renderer.Ref<RuneNode>, f: (result: Found) => Msg) =>
  Command.map(Blur.make({ ref }), f)

/** Scrolls the node `ref` names into view in every scroll container around it. */
export const scrollIntoView = <Msg>(
  ref: Renderer.Ref<RuneNode>,
  f: (result: Found) => Msg,
  options?: ScrollOptions
) => Command.map(ScrollIntoView.make(options?.block === "center" ? { ref, center: true } : { ref }), f)

/** Scrolls the scroll container `ref` names to its end. */
export const scrollToBottom = <Msg>(ref: Renderer.Ref<RuneNode>, f: (result: Found) => Msg) =>
  Command.map(ScrollToBottom.make({ ref }), f)

/**
 * Selects `anchor..focus` (UTF-16 code units; a caret when equal) in the text input `ref` names.
 * The input sends `selection` if it listens.
 */
export const setSelection = <Msg>(
  ref: Renderer.Ref<RuneNode>,
  selection: { readonly anchor: number; readonly focus: number },
  f: (result: Found) => Msg
) => Command.map(SetSelection.make({ ref, anchor: selection.anchor, focus: selection.focus }), f)

/**
 * Replaces `from..to` (UTF-16 code units; the selection when absent) in the text input `ref`
 * names with `text`, caret after it, as one undoable edit. The input then sends `change` (and
 * `selection`) as typing does: the Model hears the new text from it.
 */
export const insertText = <Msg>(
  ref: Renderer.Ref<RuneNode>,
  text: string,
  f: (result: Found) => Msg,
  range?: { readonly from?: number | undefined; readonly to?: number | undefined }
) => Command.map(InsertText.make({ ref, text, from: range?.from, to: range?.to }), f)

/**
 * Scrolls highlight `id` (a `highlights` entry's `id`, or `find-{i}` for a find match) of the
 * `h.text` or `kit.markdown` `ref` names into view: find next. `found` is false when `ref` names
 * nothing; a highlight that is not drawn is skipped.
 */
export const scrollToHighlight = <Msg>(
  ref: Renderer.Ref<RuneNode>,
  id: string,
  f: (result: Found) => Msg,
  options?: ScrollOptions
) => Command.map(ScrollToHighlight.make(options?.block === "center" ? { ref, id, center: true } : { ref, id }), f)

/**
 * Clears the window's text selection in read-only text (`h.text.selectable`, `kit.markdown`),
 * as clicking elsewhere does; each element that sent a selection sends `selection` with no payload.
 */
export const clearSelection = <Msg>(f: () => Msg) => Command.map(ClearSelection.make({}), f)
