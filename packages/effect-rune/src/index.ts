/**
 * `@just-be/effect-rune`: render `effect/ui` components natively with Rune.
 *
 * ```ts
 * import { component, RuneApp } from "@just-be/effect-rune"
 * const Counter = component({ ... }).make({ ... })
 * RuneApp.run(Counter, {})
 * ```
 */
import type { Component } from "effect/ui"
import { Renderer } from "effect/ui"
import * as Cause from "effect/Cause"
import * as Effect from "effect/Effect"
import * as Fiber from "effect/Fiber"
import * as Layer from "effect/Layer"
import type * as Scope from "effect/Scope"
import { type Adapter, makeAdapter, type Transport } from "./adapter.ts"
import { type HostStream, type LiveValue, RuneHost, type StreamBatch, type StreamBuffer } from "./command.ts"
import { console, queueMicrotask } from "./globals.ts"
import type { Commit, Event, Hello } from "./protocol/index.ts"
import type { Elements } from "./vocabulary.ts"

export {
  ADAPTER_VERSION,
  type Adapter,
  makeAdapter,
  motionOf,
  PROTOCOL_VERSION,
  RuneNode,
  type Transport
} from "./adapter.ts"
export type * from "./protocol/index.ts"
export type { Chord, ChordKey, ChordMods, Chords, PlatformChords } from "./chord.ts"
export * as RuneCommand from "./command.ts"
export {
  type HostStream,
  type LiveValue,
  RuneHost,
  type StreamBatch,
  type StreamBuffer,
  type StreamEnd
} from "./command.ts"
export * as RuneHostFn from "./host.ts"
export * as RuneLive from "./live.ts"
export { HostCallError } from "./host.ts"
export { RuneClipboard, RuneFiles, RuneHttp, RuneNotify, RunePrefs, RuneShell } from "./services.ts"
export * as RuneServices from "./services.ts"
export {
  component,
  type ContainerControl,
  type Control,
  dataUrl,
  defineRuneContainer,
  defineRuneView,
  type Elements,
  type ImageControl,
  type Kit,
  Layout,
  Leaf,
  Menu,
  MenuItem,
  Popover,
  Shortcut,
  type MarkdownEvents,
  Text,
  type TextAreaEvents,
  type TextRangeEvents,
  type RuneContainer,
  type RuneView,
  type RuneViewOptions,
  VirtualList,
  vocabulary
} from "./vocabulary.ts"

/** A root component: no requirements beyond what `RuneApp` provides. */
export type Root<Props> = Component.Members<
  string,
  Props,
  any,
  any,
  any,
  Renderer.Renderer | Scope.Scope,
  Elements,
  any
>

/**
 * Mounts `root` into `adapter`'s surface for the current scope: sends the `Hello`, renders, and
 * commits once per flush. A root that fails shows its cause as text instead.
 */
export const mount = <Props>(
  adapter: Adapter,
  root: Root<Props>,
  props: Component.PropsInput<NoInfer<Props>>,
  native: NativeHost = detached
) =>
  Effect.suspend(() => {
    adapter.hello()
    return Renderer.mount(root, props, adapter.root, {
      fallback: (failure, h) =>
        h.kit.errorCard
          .prop("title", `${root.definition.name} failed`)
          .prop("message", Cause.pretty(failure.cause))
    })
  }).pipe(
    Effect.provideService(Renderer.Renderer, { host: adapter.host }),
    Effect.provideService(RuneHost, runeHost(adapter, native))
  )

const runeHost = (adapter: Adapter, native: NativeHost): RuneHost["Service"] => ({
  request: r => adapter.request(r),
  setLive: native.setLive,
  call: native.call,
  stream: native.stream
})

/** What the native runtime offers besides commits: `Live` values, host calls and streams. */
export interface NativeHost {
  readonly setLive: (name: string, value: LiveValue) => void
  readonly call: (name: string, args: unknown, done: (ok: boolean, value: unknown) => void) => () => void
  readonly stream?: ((name: string, args: unknown, buffer: StreamBuffer, wake: () => void) => HostStream) | undefined
}

/** A surface with no native runtime: `Live` values go nowhere, host calls fail. */
const detached: NativeHost = {
  setLive: () => {},
  call: (name, _args, done) => {
    queueMicrotask(() => done(false, `no host function ${JSON.stringify(name)} outside effect-rune-js`))
    return () => {}
  },
  stream: name => ({
    pull: () => ({
      items: [],
      end: { _tag: "Broken", message: `no host stream ${JSON.stringify(name)} outside effect-rune-js` }
    }),
    close: () => {}
  })
}

/** `bridge` as a `NativeHost`. */
const nativeHost = (bridge: NativeBridge): NativeHost => ({
  setLive: (name, value) => bridge.setLive(name, value),
  call: (name, args, done) => {
    const id = bridge.call(name, args, done)
    return () => bridge.cancelCall(id)
  },
  stream: (name, args, buffer, wake) => {
    const id = bridge.openStream(name, args, buffer, wake)
    return { pull: () => bridge.pullStream(id), close: () => bridge.closeStream(id) }
  }
})

/** The globals `effect-rune-js`'s prelude installs. */
export interface NativeBridge {
  readonly native: true
  hello(hello: Hello): void
  commit(commit: Commit): void
  /** Starts a host function call; returns its id. */
  call(name: string, args: unknown, done: (ok: boolean, value: unknown) => void): number
  cancelCall(id: number): void
  /** Starts a host stream; returns its id. `wake` runs once there is more after an empty pull. */
  openStream(name: string, args: unknown, buffer: StreamBuffer, wake: () => void): number
  pullStream(id: number): StreamBatch
  closeStream(id: number): void
  setLive(name: string, value: LiveValue): void
  dispatch: ((event: Event) => void) | undefined
  close: (() => Promise<void>) | undefined
  /** Hot reload: `enabled` under `effect-rune run --watch`; `reloading` while new code evaluates. */
  readonly hot?: { readonly enabled?: boolean; reloading(): boolean } | undefined
}

/** Options of `RuneApp.run`. */
export interface RuneAppOptions {
  /**
   * Lets `effect-rune run --watch` swap this app's components on a change and keep their
   * Models. Defaults to whether the runner watches. A component whose Model schema, structure
   * or children changed is not swapped: the runner restarts the script instead.
   */
  readonly hot?: boolean | undefined
  /**
   * Services for the effect/ui runtime itself, which reads them from the context it is mounted in
   * rather than from any component's: the `Logger` and `Tracer` its own failures and spans go to,
   * `MessageLog`, `Renderer.slowPhases`, `Clock`. Built once for the app's lifetime and closed with
   * it; it may use host functions through `RuneHost`. With a layer, a root that dies is logged
   * with `Effect.logError` in it instead of printed with `console.error`.
   */
  readonly layer?: Layer.Layer<never, never, RuneHost> | undefined
}

declare global {
  var __rune: NativeBridge | undefined
}

export const RuneApp = {
  /**
   * `RuneHost` from the native runtime without a mounted app: host calls, host streams and
   * `Live` values for a fiber of your own (a background job, a headless test). Ref Commands'
   * requests go nowhere: there is no surface.
   */
  layer: Layer.suspend(() => {
    const bridge = globalThis.__rune
    const native = bridge?.native === true ? nativeHost(bridge) : detached
    return Layer.succeed(RuneHost, { request: () => {}, ...native })
  }),

  /**
   * Runs `root` in the native surface until the window closes. Rust calls `__rune.close()` on
   * shutdown, which interrupts the app and waits for its finalizers. Returns that same close.
   */
  run<Props>(root: Root<Props>, props: Component.PropsInput<NoInfer<Props>>, options: RuneAppOptions = {}): () => Promise<void> {
    const bridge = globalThis.__rune
    if (bridge?.native !== true) {
      throw new Error("@just-be/effect-rune: RuneApp.run needs the effect-rune-js runtime")
    }
    // A hot reload evaluates the entry again: the app is mounted already.
    if (bridge.hot?.reloading() === true && bridge.close !== undefined) return bridge.close
    const native = nativeHost(bridge)
    return RuneApp.runWith(
      { hello: h => bridge.hello(h), commit: c => bridge.commit(c) },
      root,
      props,
      bridge,
      native,
      { hot: options.hot ?? bridge.hot?.enabled === true, layer: options.layer }
    )
  },

  /** `run` against any transport; `events` gets `dispatch` and `close` set. For tests. */
  runWith<Props>(
    transport: Transport,
    root: Root<Props>,
    props: Component.PropsInput<NoInfer<Props>>,
    events: Pick<NativeBridge, "dispatch" | "close">,
    native: NativeHost = detached,
    options: RuneAppOptions = {}
  ): () => Promise<void> {
    const adapter = makeAdapter(transport, {
      onStrayEvent: e => console.debug(`effect-rune: dropped '${e.name}' for node ${e.node}`),
      hot: options.hot
    })
    const app = Effect.andThen(mount(adapter, root, props, native), Effect.never)
    const layer = options.layer
    const fiber = Effect.runFork(
      Effect.scoped(
        layer === undefined
          ? app
          : app.pipe(
            Effect.tapCause(cause => Cause.hasInterruptsOnly(cause) ? Effect.void : Effect.logError(cause)),
            Effect.provide(layer.pipe(Layer.provide(Layer.succeed(RuneHost, runeHost(adapter, native)))))
          )
      )
    )
    fiber.addObserver(exit => {
      if (layer === undefined && exit._tag === "Failure" && !Cause.hasInterruptsOnly(exit.cause)) {
        console.error(Cause.pretty(exit.cause))
      }
    })
    let closing: Promise<void> | undefined
    const close = () => closing ??= Effect.runPromise(Fiber.interrupt(fiber)).then(() => undefined)
    events.dispatch = e => adapter.dispatch(e)
    events.close = close
    return close
  }
}
