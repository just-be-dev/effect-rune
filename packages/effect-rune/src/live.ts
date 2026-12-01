/**
 * `Live` values (docs/DESIGN.md section 4.7) move paint-only properties (opacity, offset, scale,
 * rotation, blur) without a commit: the JS thread sets the value, Rune samples it on its next
 * frame. Bind a property with `.live("opacity", "pulse")` in the view, then drive it with
 * `RuneLive.set` or a `RuneLive.drive` Subscription.
 */
import * as Subscription from "@effect/ui/Subscription"
import * as Effect from "effect/Effect"
import * as Stream from "effect/Stream"
import { type LiveValue, RuneHost } from "./command.ts"

/** Sets `Live` value `name` now. Rune shows it on its next frame; nothing rerenders. */
export const set = (name: string, value: LiveValue): Effect.Effect<void, never, RuneHost> =>
  Effect.flatMap(RuneHost, host => Effect.sync(() => host.setLive(name, value)))

/**
 * A Subscription that sets `Live` value `name` to each element of `values` while the component
 * asks for it, and sends no messages. Key it like any Subscription.
 */
export const drive = <R>(
  key: string,
  name: string,
  values: Stream.Stream<LiveValue, never, R>
): Subscription.Subscription<never, R | RuneHost> =>
  Subscription.make(
    key,
    values.pipe(
      Stream.mapEffect(v => set(name, v)),
      Stream.drain
    )
  ) as Subscription.Subscription<never, R | RuneHost>
