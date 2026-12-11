// The effect-rune-js boundary on Porffor: the bundle calls Rust through node:ffi (dlopen of the
// host library) and runs the same loop as effect-rune-js's `effect-js` thread, inverted: a pump
// macrotask runs one due timer or blocks in rune_wait(next deadline), then returns so Porffor
// drains microtasks before the next pump.
import { dlopen } from "node:ffi";

const lib = dlopen(process.env.RUNE_HOST_LIB, {
  rune_start: { arguments: ["i32", "i32", "i32"], return: "void" },
  rune_wait: { arguments: ["f64", "buffer", "i32"], return: "i32" },
  rune_commit: { arguments: ["string"], return: "void" },
  rune_report: { arguments: [], return: "void" },
});
const F = lib.functions;
const N = Number(process.env.PRESSES || 200), GAP = Number(process.env.GAP_MS || 2);

// Timers live in JS so the pump knows the next deadline (prelude.js does the same).
const timers = [];
let nextTimer = 1, seq = 0;
const insert = (t) => {
  let i = timers.length;
  while (i > 0 && (timers[i - 1].at > t.at || (timers[i - 1].at === t.at && timers[i - 1].seq > t.seq))) i--;
  timers.splice(i, 0, t);
};
globalThis.setTimeout = (fn, ms, ...args) => {
  const t = { id: nextTimer++, at: performance.now() + Math.max(0, Number(ms) || 0), seq: seq++, fn, args };
  insert(t);
  return t.id;
};
globalThis.clearTimeout = (id) => {
  const i = timers.findIndex((t) => t.id === id);
  if (i >= 0) timers.splice(i, 1);
};

let started = false, closing = false, done = false, commits = 0;
globalThis.__rune = {
  native: true,
  hello(h) {},
  commit(c) {
    commits++;
    F.rune_commit(JSON.stringify(c));
    if (!started) {
      started = true;
      let node;
      for (const n of c.upsert) if (n.key === "increment") node = n.id;
      F.rune_start(node, N, GAP);
    }
  },
  call(name, args, done) { return 0; }, cancelCall() {},
  openStream() { return 0; }, pullStream() { return { items: [] }; }, closeStream() {},
  setLive() {}, dispatch: undefined, close: undefined, hot: undefined,
};

const buf = new Uint8Array(1 << 16);
const dec = new TextDecoder();
const pump = () => {
  const now = performance.now();
  if (timers.length > 0 && timers[0].at <= now) {
    const t = timers.shift();
    t.fn(...t.args);
  } else {
    const wait = closing ? 0 : timers.length > 0 ? timers[0].at - now : -1;
    const n = F.rune_wait(wait, buf, buf.length);
    if (n > 0) {
      const msg = JSON.parse(dec.decode(buf.subarray(0, n)));
      if (msg._tag === "Event") __rune.dispatch({ id: msg.id, node: msg.node, name: msg.name, payload: msg.payload, rev: msg.rev });
      else if (msg._tag === "Shutdown") {
        closing = true;
        __rune.close().then(() => { done = true; F.rune_report(); console.log("js: closed after", commits, "commits"); });
      }
    }
  }
  // setImmediate, not setTimeout(0): nested setTimeout(0) is clamped to ~1.6 ms.
  if (!done) setImmediate(pump);
};
setImmediate(pump);
