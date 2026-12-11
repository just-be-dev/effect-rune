# Porffor spike

Can effect-rune run its bundle on [Porffor](https://github.com/CanadaHonk/porffor), an ahead-of-time
JS→C compiler, instead of rquickjs? Tested with `porffor@0.0.0-alpha.27` (09fd45a, 2026-11-28)
on macOS arm64. Findings and verdict: the report in the agent's Drive
(`reports/`, "Porffor instead of rquickjs").

| File | What |
| --- | --- |
| `effect-small.ts` | Effect v4 program: `Effect.gen`, `forkChild`, `Effect.sleep`, `Queue`, `Fiber.join` |
| `host-stub.js` | JS stand-in for the `__rune` bridge (commits kept in JS), for Porffor/Node |
| `qjs-host.js` | The same stand-in shaped as `__rune_host`, wrapped by the real `prelude.js` |
| `bench.js` | Mount, then N sequential `increment` presses (dispatch → commit), then close |
| `qjs-bench/` | rquickjs 0.15 baseline: host stub + crate prelude + bundle + bench, effect-rune-js loop |
| `ffi-host.js` + `host-dylib/` | The boundary on Porffor: bundle calls a Rust cdylib via `node:ffi`; a pump blocks in `rune_wait(next timer)` |

## Run

```sh
npm i -g porffor@0.0.0-alpha.27          # or npx porf, from a scratch dir
ln -sfn ../../examples/counter/node_modules node_modules   # effect for effect-small.ts
bun build effect-small.ts --target=browser --format=iife --conditions=production --minify --outfile /tmp/p/effect-small.js
(cd ../.. && bun build examples/counter/main.ts --target=browser --format=iife --conditions=production --minify --outfile /tmp/p/counter.js)

# Engine-only bench, Porffor vs rquickjs
cat host-stub.js /tmp/p/counter.js bench.js > /tmp/p/bench-porf.js
porf native -O2 /tmp/p/bench-porf.js -o /tmp/p/bench-porf && /tmp/p/bench-porf
(cd qjs-bench && cargo build --release)
qjs-bench/target/release/qjs-bench qjs-host.js ../../crates/effect-rune-js/src/prelude.js /tmp/p/counter.js bench.js

# Boundary prototype: Rust inbox + commits over FFI
(cd host-dylib && cargo build --release)
cat ffi-host.js /tmp/p/counter.js > /tmp/p/counter-ffi.js
porf native -O2 /tmp/p/counter-ffi.js -o /tmp/p/counter-ffi
RUNE_HOST_LIB=$PWD/host-dylib/target/release/librune_host.dylib PRESSES=200 GAP_MS=2 /tmp/p/counter-ffi
```
