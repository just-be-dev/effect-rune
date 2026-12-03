// RuneHostFn.stream against a fake host: batching, waking, decoding, typed errors, closing.
import * as Effect from "effect/Effect"
import * as Exit from "effect/Exit"
import * as Fiber from "effect/Fiber"
import * as Schema from "effect/Schema"
import * as Stream from "effect/Stream"
import { describe, expect, test } from "bun:test"
import { type HostStream, RuneHost, RuneHostFn, type StreamBatch, type StreamBuffer } from "../src/index.ts"

/** A host stream the test pushes into by hand. */
class FakeStream implements HostStream {
  queue: Array<unknown> = []
  end: StreamBatch["end"]
  waiting = false
  closed = false
  pulls = 0
  constructor(readonly wake: () => void, readonly args: unknown, readonly buffer: StreamBuffer) {}
  push(...items: Array<unknown>) {
    this.queue.push(...items)
    this.ping()
  }
  finish(end: NonNullable<StreamBatch["end"]>) {
    this.end = end
    this.ping()
  }
  private ping() {
    if (this.waiting) {
      this.waiting = false
      queueMicrotask(this.wake)
    }
  }
  pull = (): StreamBatch => {
    this.pulls++
    const items = this.queue
    this.queue = []
    if (items.length === 0 && this.end === undefined) this.waiting = true
    return { items, end: this.end }
  }
  close = () => {
    this.closed = true
  }
}

const fakeHost = () => {
  const opened: Array<FakeStream> = []
  const service = {
    request: () => {},
    setLive: () => {},
    call: () => () => {},
    stream: (name: string, args: unknown, buffer: StreamBuffer, wake: () => void) => {
      if (name !== "ticks") throw new Error(`no host stream "${name}"`)
      const s = new FakeStream(wake, args, buffer)
      opened.push(s)
      return s
    }
  }
  const run = <A, E>(effect: Effect.Effect<A, E, RuneHost>) =>
    Effect.runPromiseExit(Effect.provideService(effect, RuneHost, service))
  return { opened, run }
}

const Tick = Schema.Struct({ n: Schema.Number })
const TickError = Schema.TaggedStruct("TickError", { reason: Schema.String })
const ticks = RuneHostFn.stream("ticks", {
  args: Schema.Struct({ every: Schema.Number }),
  item: Tick,
  error: TickError,
  buffer: { capacity: 16 }
})

const tick = () => new Promise<void>(r => setTimeout(r, 0))

describe("RuneHostFn.stream", () => {
  test("items arrive in order, a batch per pull, and the stream completes", async () => {
    const { opened, run } = fakeHost()
    const done = run(Stream.runCollect(ticks({ every: 5 }, { strategy: "sliding" })))
    await tick()
    const s = opened[0]!
    expect(s.args).toEqual({ every: 5 })
    expect(s.buffer).toEqual({ capacity: 16, strategy: "sliding" })
    s.push(...Array.from({ length: 1000 }, (_, n) => ({ n })))
    await tick()
    s.push({ n: 1000 })
    s.finish({ _tag: "Done" })
    const exit = await done
    expect(Exit.isSuccess(exit)).toBe(true)
    const got = Exit.isSuccess(exit) ? exit.value.map(t => t.n) : []
    expect(got).toEqual(Array.from({ length: 1001 }, (_, n) => n))
    // 1001 items in a handful of pulls, not one per item.
    expect(s.pulls).toBeLessThan(10)
    expect(s.closed).toBe(true)
  })

  test("the producer's error fails the stream, decoded", async () => {
    const { opened, run } = fakeHost()
    const done = run(Stream.runCollect(ticks({ every: 1 })))
    await tick()
    opened[0]!.push({ n: 1 })
    opened[0]!.finish({ _tag: "Failed", error: { _tag: "TickError", reason: "socket gone" } })
    const exit = await done
    expect(exit).toEqual(Exit.fail({ _tag: "TickError", reason: "socket gone" }))
  })

  test("an item that does not decode, a broken stream and an unknown name fail with HostCallError", async () => {
    const { opened, run } = fakeHost()
    const bad = run(Stream.runCollect(ticks({ every: 1 })))
    await tick()
    opened[0]!.push({ n: "one" })
    const exit = await bad
    expect(Exit.isFailure(exit) && String(exit.cause)).toContain("an item did not decode")
    expect(opened[0]!.closed).toBe(true)

    const broken = run(Stream.runCollect(ticks({ every: 1 })))
    await tick()
    opened[1]!.finish({ _tag: "Broken", message: "bad arguments to ticks" })
    const brokenExit = await broken
    expect(Exit.isFailure(brokenExit) && String(brokenExit.cause)).toContain("bad arguments")

    const missing = await run(Stream.runCollect(RuneHostFn.callStream("nope")))
    expect(Exit.isFailure(missing) && String(missing.cause)).toContain("no host stream")
  })

  test("taking enough closes the host stream", async () => {
    const { opened, run } = fakeHost()
    const done = run(Stream.runCollect(Stream.take(ticks({ every: 1 }), 3)))
    await tick()
    opened[0]!.push({ n: 1 }, { n: 2 }, { n: 3 }, { n: 4 })
    const exit = await done
    expect(Exit.isSuccess(exit) && exit.value.map(t => t.n)).toEqual([1, 2, 3])
    expect(opened[0]!.closed).toBe(true)
  })

  test("interrupting a parked pull closes the host stream", async () => {
    const { opened } = fakeHost()
    const service = {
      request: () => {},
      setLive: () => {},
      call: () => () => {},
      stream: (_: string, args: unknown, buffer: StreamBuffer, wake: () => void) => {
        const s = new FakeStream(wake, args, buffer)
        opened.push(s)
        return s
      }
    }
    const fiber = Effect.runFork(Effect.provideService(Stream.runDrain(ticks({ every: 1 })), RuneHost, service))
    await tick()
    expect(opened[0]!.waiting).toBe(true)
    await Effect.runPromise(Fiber.interrupt(fiber))
    expect(opened[0]!.closed).toBe(true)
  })
})
