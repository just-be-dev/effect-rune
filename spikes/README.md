# Spikes

Throwaway checks behind claims in [`docs/DESIGN.md`](../docs/DESIGN.md). Not part of any build.

Both crates load an IIFE bundle of an effect-swiftui example (Effect `4.1.7` + `@effect/ui`), install
a JS prelude (console, `performance.now`, `setTimeout`/`setInterval` driven from Rust, and mock
`__su*` host ops that record every op), evaluate the bundle, drain microtasks and timers, then
press the counter button three times through the registered listener.

`quickjs-effect` also has a `threaded` binary: QuickJS on its own thread with its own event loop
(channel inbox, timers via `recv_timeout`), sending one batch per flush back to the calling
thread. It measures the event → batch round trip as the UI thread would see it.

| Crate | Engine | Toolchain |
| --- | --- | --- |
| `quickjs-effect` | `rquickjs` 0.15 (quickjs-ng 0.18) | stable |
| `boa-effect` | `boa_engine` 0.22 | 1.95 (Boa needs ≥ 1.91) |

## Build a bundle

```sh
git clone https://github.com/tanvesh01/effect-swiftui /tmp/effect-swiftui
cd /tmp/effect-swiftui && bun install
bun build src/counter.ts Tests/compatibility/lifetime.ts Tests/compatibility/failures.ts \
  --target=browser --format=iife --conditions=production --minify --outdir=dist
```

## Run

```sh
cd spikes/quickjs-effect
cargo run --release -- /tmp/effect-swiftui/dist/counter.js
cargo run --release --bin threaded -- /tmp/effect-swiftui/dist/counter.js
cargo run --release -- /tmp/effect-swiftui/dist/lifetime.js Replace     # press "Replace…" twice
cargo run --release -- /tmp/effect-swiftui/dist/failures.js "Fail child"
IPHONEOS_DEPLOYMENT_TARGET=17.0 cargo build --release --target aarch64-apple-ios

cd ../boa-effect
cargo run --release -- /tmp/effect-swiftui/dist/counter.js
```

## Results (M-series Mac, release builds)

| | rquickjs | Boa |
| --- | --- | --- |
| Stripped binary (spike + engine) | 1.09 MB | 7.2 MB |
| Context + prelude | 0.6–2.1 ms | 0.9–7 ms |
| Eval 182 KB counter bundle + first mount (31 host ops) | 15–38 ms (varies by run) | 152 ms |
| Button press → patched title | 0.1–0.21 ms | 0.43–1.05 ms |
| Press → batch back with JS on its own thread (200 presses) | p50 82 µs, p99 129 µs | not run |
| JS heap after mount + 4 events | 1.17 MB | n/a |
| `lifetime.js`: scoped acquire/release across root replacement, `Effect.sleep` in finalizer | correct order | harness did not find button (not investigated) |
| `failures.js`: child command dies, parent shows fallback | correct (`Child unavailable`) | not run |
| Cross-compiles to `aarch64-apple-ios` | yes (`bindgen` feature, set deployment target) | not tried |

## `node-transport`: the app's JS in a Node or Bun child process

Behind [`docs/design/node-backend.md`](../docs/design/node-backend.md). The Rust binary spawns
`node` or `bun` on `peer.mjs`, which installs a `__rune` bridge that speaks length-prefixed
(u32 LE + body) JSON or MessagePack over stdio, a Unix socket or loopback TCP, then imports an
effect-rune IIFE bundle. Rust finds the counter's `increment` button in the mount commit and
presses it, timing each event → reply commit round trip. `quickjs` runs the same bundle on
`effect-rune-js` in process for comparison; `echo` answers each event with a fixed commit and no
Effect (the transport floor, and big commits).

```sh
cd spikes/node-transport && npm install && cargo build --release
node ../../packages/effect-rune/cli/main.js bundle ../../examples/counter/main.ts -o out/counter.js
B=target/release/node-transport
$B quickjs out/counter.js 1000
$B app node uds json out/counter.js 1000          # node|bun, stdio|uds|tcp, json|msgpack
node make-fixtures.mjs                             # after one `app` run: out/commit-{1000,10000}.json
$B echo bun uds json out/commit-1000.json 300
node --expose-gc rss.mjs out/counter.js; bun rss.mjs out/counter.js
```

Results (M1-class Mac, release, Node 24.22.1, Bun 1.3.1, 1000 presses after 50 warm-up) are in
the design doc's section 3.
