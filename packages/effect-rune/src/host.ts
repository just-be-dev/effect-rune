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
 */
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import { RuneHost } from "./command.ts"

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
