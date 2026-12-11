import { Effect, Fiber, Queue } from "effect"

const program = Effect.gen(function* () {
  const q = yield* Queue.unbounded<number>()
  const producer = yield* Effect.forkChild(
    Effect.gen(function* () {
      for (let i = 1; i <= 3; i++) {
        yield* Effect.sleep(`${10 * i} millis`)
        yield* Queue.offer(q, i)
      }
    })
  )
  let sum = 0
  for (let i = 0; i < 3; i++) sum += yield* Queue.take(q)
  yield* Fiber.join(producer)
  yield* Effect.log(`sum=${sum}`)
  return sum
})

Effect.runPromise(program).then(
  (n) => console.log("done", n),
  (e) => console.log("failed", String(e))
)
