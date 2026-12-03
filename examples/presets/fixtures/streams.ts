/**
 * Headless fixture (tests/streams.rs): host streams through the whole TS path, `RuneHostFn.stream`
 * with Schema decoding and `RuneSocket`, with no app mounted (`RuneApp.layer`). Each phase
 * reports a line through `console.log`; the Rust test reads them.
 */
import { RuneApp, RuneHostFn } from "@just-be/effect-rune"
import { RuneSocket } from "@just-be/effect-rune/services"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import * as Stream from "effect/Stream"

const Tick = Schema.Struct({ i: Schema.Number })
const TooFar = Schema.TaggedStruct("TooFar", { limit: Schema.Number })

/** Sends `{ i }` for i in 0..n, then ends; past `limit` it fails with `TooFar`. */
const count = RuneHostFn.stream("count", {
  args: Schema.Struct({ n: Schema.Number, limit: Schema.Number }),
  item: Tick,
  error: TooFar
})
/** Sends `{ i }` forever, `every` ms apart (0: as fast as it can). */
const forever = RuneHostFn.stream("forever", { args: Schema.Struct({ every: Schema.Number }), item: Tick })
const socketAddress = RuneHostFn.make("socketAddress", {
  success: Schema.Union([Schema.Struct({ unix: Schema.String }), Schema.Struct({ tcp: Schema.String })])
})

const Event = Schema.Struct({ kind: Schema.String, n: Schema.Number })

const now = () => performance.now()

const program = Effect.gen(function*() {
  // Order and throughput: 100k items through Schema decoding.
  const n = 100_000
  const t0 = now()
  const seen = yield* count({ n, limit: n }).pipe(
    Stream.runFold(() => ({ next: 0, ok: true }), (s, t) => ({ next: s.next + 1, ok: s.ok && t.i === s.next }))
  )
  console.log(`burst ${seen.next} ${(now() - t0).toFixed(1)} ${seen.ok}`)

  // Latency: one item at a time, 1 ms apart; Rust stamps the send, the log stamps the arrival.
  yield* forever({ every: 1 }).pipe(
    Stream.take(200),
    Stream.runForEach(t => Effect.sync(() => console.log(`item ${t.i}`)))
  )
  console.log("trickle done")

  // A producer's typed error.
  const failed = yield* Stream.runDrain(count({ n: 10, limit: 5 })).pipe(Effect.flip)
  console.log(`error ${JSON.stringify(failed)}`)

  // A `take` closes the stream and stops a producer that would run forever.
  const five = yield* forever({ every: 0 }).pipe(Stream.take(5), Stream.runCollect)
  console.log(`took ${five.map(t => t.i).join(",")}`)

  // A daemon's socket, as NDJSON events.
  const address = yield* socketAddress()
  const events = yield* RuneSocket.json(address, Event, { send: "subscribe\n" }).pipe(
    Stream.take(3),
    Stream.runCollect
  )
  console.log(`socket ${events.map(e => `${e.kind}:${e.n}`).join(",")}`)

  // 1000 open/close cycles; the test checks no producer thread outlives them.
  for (let c = 0; c < 1000; c++) {
    yield* forever({ every: 0 }).pipe(Stream.take(1), Stream.runDrain)
  }
  console.log("cycles done")
})

Effect.runFork(program.pipe(
  Effect.provide(RuneApp.layer),
  Effect.catchCause(cause => Effect.sync(() => console.log(`failed ${cause}`)))
))
