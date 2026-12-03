/**
 * Host functions (docs/DESIGN.md section 5.3): the app's async Rust (`HostFunctions::add`). The
 * call runs off the JS thread and its result comes back as a reply. `RuneHostFn` wraps one as an
 * Effect, cancelled when the fiber is interrupted.
 *
 * ```ts
 * const fetchFeed = RuneHostFn.make("fetchFeed", { args: Page, success: Schema.Array(Story) })
 * const Load = Command.make("feed/Load", { args: { page: Schema.Number } }, ({ page }) =>
 *   fetchFeed({ page }).pipe(Effect.map(stories => Message.Loaded({ stories }))))
 * ```
 *
 * Host streams (`HostFunctions::add_stream`): Rust pushes many values and the script reads them
 * as a `Stream`, in batches, with a bounded buffer between them. Closing the Stream's scope stops
 * the producer.
 *
 * ```ts
 * const events = RuneHostFn.stream("daemon.events", { args: Filter, item: DaemonEvent, error: DaemonError })
 * Subscription.make("events", events({ kind: "all" }).pipe(Stream.map(e => Message.Event({ e }))))
 * ```
 */
import * as Arr from "effect/Array"
import * as Cause from "effect/Cause"
import * as Effect from "effect/Effect"
import * as Exit from "effect/Exit"
import * as Schema from "effect/Schema"
import * as Stream from "effect/Stream"
import { RuneHost, type StreamBuffer, type StreamEnd } from "./command.ts"

/** A JSON value, as host function arguments travel. */
export type Json = string | number | boolean | null | ReadonlyArray<Json> | { readonly [k: string]: Json }

/** A host function failed: it returned `Err`, it does not exist, or its result did not decode. */
export class HostCallError extends Schema.TaggedError<HostCallError>()("HostCallError", {
  name: Schema.String,
  message: Schema.String
}) {}

/**
 * Calls host function `name` with `args` (JSON). Succeeds with what it returned; fails with a
 * `HostCallError` when it returned `Err` or is not registered. Interrupting the fiber cancels the
 * call: the Rust future is dropped at its next wake.
 */
export const call = (name: string, args?: Json): Effect.Effect<unknown, HostCallError, RuneHost> =>
  Effect.flatMap(RuneHost, host =>
    Effect.callback<unknown, HostCallError>(resume => {
      let cancel: () => void
      try {
        cancel = host.call(name, args ?? null, (ok: boolean, value: unknown) =>
          resume(ok ? Effect.succeed(value) : Effect.fail(new HostCallError({ name, message: String(value) }))))
      } catch (e) {
        resume(Effect.fail(new HostCallError({ name, message: e instanceof Error ? e.message : String(e) })))
        return
      }
      return Effect.sync(cancel)
    }))

/** A typed host function: its `args` encoded and its result decoded with the given schemas. */
export interface HostFn<Args, A> {
  readonly fnName: string
  (args: Args): Effect.Effect<A, HostCallError, RuneHost>
}

/**
 * Declares host function `name`, as `HostFunctions::add(name, ..)` registers it in Rust. A
 * result that does not decode fails with `HostCallError`: the Rust and TS sides disagree.
 */
export const make = <A, Args = void>(
  name: string,
  schemas: {
    readonly args?: Schema.Codec<Args, any> | undefined
    readonly success: Schema.Codec<A, any>
  }
): HostFn<Args, A> => {
  // What goes over the bridge is JSON; Rust decodes it with the function's own types.
  const encode: (a: Args) => Json = schemas.args === undefined
    ? a => a as Json
    : a => Schema.encodeUnknownSync(schemas.args!)(a) as Json
  const decode = Schema.decodeUnknownEffect(schemas.success)
  const fn = (args: Args) =>
    Effect.suspend(() => call(name, encode(args))).pipe(
      Effect.flatMap(v =>
        Effect.mapError(decode(v), e => new HostCallError({ name, message: `result did not decode: ${e.message}` }))
      )
    )
  // SAFETY: `fn` has the call signature of `HostFn` and `fnName` is added here.
  return Object.assign(fn, { fnName: name }) as unknown as HostFn<Args, A>
}

// ---------------------------------------------------------------------------------------------
// Streams

const show = (v: unknown): string => typeof v === "string" ? v : JSON.stringify(v) ?? String(v)

const brokenBy = (name: string, e: unknown) =>
  new HostCallError({ name, message: e instanceof Error ? e.message : String(e) })

/**
 * Opens host stream `name` with `args` (JSON) and reads it: a `Stream` of what the producer
 * sends, in order, as untyped JSON. It fails with `HostCallError` when the producer returns
 * `Err` (the error as text), breaks, or is not registered. Closing the Stream's scope (it ends,
 * is interrupted, a `take` is satisfied) stops the producer: its sends fail from then on.
 */
export const callStream = (
  name: string,
  args?: Json,
  buffer: StreamBuffer = {}
): Stream.Stream<unknown, HostCallError, RuneHost> =>
  open(name, args ?? null, buffer, Exit.succeed, error => Effect.fail(new HostCallError({ name, message: show(error) })))

/**
 * The stream machinery: pulls batches from the host, decodes each item with `item`, and ends as
 * the host's `StreamEnd` says (`failed` turns a producer's `Err` into the Stream's failure).
 */
const open = <A, E>(
  name: string,
  args: Json,
  buffer: StreamBuffer,
  item: (u: unknown) => Exit.Exit<A, HostCallError>,
  failed: (error: unknown) => Effect.Effect<never, E | HostCallError>
): Stream.Stream<A, E | HostCallError, RuneHost> =>
  Stream.unwrap(Effect.gen(function*() {
    const host = yield* RuneHost
    const start = host.stream
    if (start === undefined) {
      return Stream.fail(new HostCallError({ name, message: "this host has no streams" }))
    }
    // The wake comes from the event loop after an empty pull; `woken` covers one that lands
    // before the pull's fiber has parked.
    let waiter: (() => void) | undefined
    let woken = false
    const wake = () => {
      const w = waiter
      waiter = undefined
      if (w === undefined) woken = true
      else w()
    }
    const handle = yield* Effect.acquireRelease(
      Effect.try({ try: () => start(name, args, buffer, wake), catch: e => brokenBy(name, e) }),
      h => Effect.sync(() => h.close())
    )
    const parked = Effect.callback<void>(resume => {
      if (woken) {
        woken = false
        resume(Effect.void)
        return
      }
      waiter = () => resume(Effect.void)
      return Effect.sync(() => {
        waiter = undefined
      })
    })
    const finish = (end: StreamEnd): Effect.Effect<never, E | HostCallError | Cause.Done> => {
      switch (end._tag) {
        case "Done":
          return Cause.done()
        case "Failed":
          return failed(end.error)
        case "Broken":
          return Effect.fail(new HostCallError({ name, message: end.message }))
      }
    }
    // An end that came with the last items, for the next pull.
    let ended: StreamEnd | undefined
    // Whether the last pull found items without parking. A producer that keeps the buffer full
    // would otherwise keep this fiber pulling inside one event-loop turn (the wake that resumed
    // it) past the runtime's time limit; yielding between such batches gives each its own turn.
    // A trickle parks every time and never pays for the yield.
    let flowing = false
    const pull: Effect.Effect<readonly [A, ...Array<A>], E | HostCallError | Cause.Done> = Effect.suspend(() =>
      flowing ? Effect.andThen(Effect.yieldNow, take) : take
    )
    const take: Effect.Effect<readonly [A, ...Array<A>], E | HostCallError | Cause.Done> = Effect.suspend(() => {
      flowing = false
      if (ended !== undefined) return finish(ended)
      woken = false
      const batch = handle.pull()
      if (batch.items.length === 0) {
        return batch.end === undefined ? Effect.andThen(parked, pull) : finish(batch.end)
      }
      ended = batch.end
      const out: Array<A> = []
      for (const u of batch.items) {
        const exit = item(u)
        if (Exit.isFailure(exit)) return Effect.failCause(exit.cause)
        out.push(exit.value)
      }
      if (!Arr.isArrayNonEmpty(out)) return Effect.andThen(parked, pull)
      flowing = true
      return Effect.succeed(out)
    })
    return Stream.fromPull(Effect.succeed(pull))
  }))

/** A typed host stream: `args` encoded, each item and the producer's error decoded. */
export interface HostStreamFn<Args, A, E> {
  readonly fnName: string
  /** Opens the stream; `buffer` overrides the declaration's. */
  (args: Args, buffer?: StreamBuffer): Stream.Stream<A, E | HostCallError, RuneHost>
}

/**
 * Declares host stream `name`, as `HostFunctions::add_stream(name, ..)` registers it in Rust.
 * Each item decodes with `item`; an item that does not decode fails the Stream with
 * `HostCallError` (the Rust and TS sides disagree). The producer's `Err(e)` fails it with `e`
 * decoded by `error`, or with `HostCallError` when there is no `error` schema or it does not
 * decode. `buffer` sets the bounded buffer between them (default 256, `suspend`).
 */
export const stream = <A, Args = void, E = never>(
  name: string,
  schemas: {
    readonly args?: Schema.Codec<Args, any> | undefined
    readonly item: Schema.Codec<A, any>
    readonly error?: Schema.Codec<E, any> | undefined
    readonly buffer?: StreamBuffer | undefined
  }
): HostStreamFn<Args, A, E> => {
  const encode: (a: Args) => Json = schemas.args === undefined
    ? a => (a === undefined ? null : a) as Json
    : a => Schema.encodeUnknownSync(schemas.args!)(a) as Json
  const decodeItem = Schema.decodeUnknownExit(schemas.item)
  const item = (u: unknown): Exit.Exit<A, HostCallError> =>
    Exit.mapError(decodeItem(u), e => new HostCallError({ name, message: `an item did not decode: ${e.message}` }))
  const decodeError = schemas.error === undefined ? undefined : Schema.decodeUnknownExit(schemas.error)
  const failed = (error: unknown): Effect.Effect<never, E | HostCallError> => {
    if (decodeError === undefined) return Effect.fail(new HostCallError({ name, message: show(error) }))
    const exit = decodeError(error)
    return Exit.isSuccess(exit)
      ? Effect.fail(exit.value)
      : Effect.fail(new HostCallError({ name, message: `${show(error)} (the error did not decode: ${exit.cause})` }))
  }
  const fn = (args: Args, buffer?: StreamBuffer) =>
    Stream.suspend(() => open(name, encode(args), { ...schemas.buffer, ...buffer }, item, failed))
  // SAFETY: `fn` has the call signature of `HostStreamFn` and `fnName` is added here.
  return Object.assign(fn, { fnName: name }) as unknown as HostStreamFn<Args, A, E>
}
