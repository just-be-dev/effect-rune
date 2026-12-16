/**
 * `RuneAppOptions.layer`: services for the effect/ui runtime itself. A component's failure, which
 * the runtime logs in the context it was mounted in, reaches the app's logger; the layer can call
 * host functions and is closed with the app.
 */
import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"
import * as Logger from "effect/Logger"
import * as Schema from "effect/Schema"
import { UiSchema } from "effect/ui"
import { describe, expect, test } from "bun:test"
import { type Commit, component, type Event, RuneApp, RuneHost } from "../src/index.ts"

const Broken = component({ name: "Broken", model: Schema.Struct({}), message: UiSchema.TaggedEnum({ Noop: {} }) }).make({
  init: () => ({}),
  update: { Noop: ({ model }) => model },
  view: () => {
    throw new Error("boom")
  }
})

const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise(r => setTimeout(r, 0))
}

const start = (layer?: Layer.Layer<never, never, RuneHost>) => {
  const bridge: { dispatch: ((e: Event) => void) | undefined; close: (() => Promise<void>) | undefined } = {
    dispatch: undefined,
    close: undefined
  }
  const transport = { hello: () => {}, commit: (_: Commit) => {} }
  return RuneApp.runWith(transport, Broken, {}, bridge, undefined, { layer })
}

describe("RuneAppOptions.layer", () => {
  test("the runtime's own failure logs go to the app's logger", async () => {
    const logged: Array<string> = []
    const recording = Logger.layer([
      Logger.make(({ logLevel, message }) => {
        logged.push(`${logLevel} ${[message].flat().map(String).join(" ")}`)
      })
    ])
    const close = start(recording)
    await settle()
    await close()
    expect(logged.some(line => line.startsWith("Error") && line.includes("failed in view"))).toBe(true)
  })

  test("the layer reaches host functions and closes with the app", async () => {
    const events: Array<string> = []
    const layer = Layer.effectDiscard(
      Effect.gen(function*() {
        const host = yield* RuneHost
        events.push(typeof host.call)
        yield* Effect.addFinalizer(() => Effect.sync(() => events.push("closed")))
      })
    )
    const close = start(layer)
    await settle()
    expect(events).toEqual(["function"])
    await close()
    expect(events).toEqual(["function", "closed"])
  })
})
