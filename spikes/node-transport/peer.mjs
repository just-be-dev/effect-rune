// The JS side of the node-transport spike: runs under Node or Bun as a child of the Rust
// `node-transport` binary and speaks a length-prefixed protocol (u32 LE length + body) to it.
//
// Env:
//   ER_TRANSPORT  stdio | uds:<path> | tcp:<port>
//   ER_ENC        json | msgpack
//   ER_MODE       app (run ER_BUNDLE, an effect-rune IIFE bundle, behind a socket `__rune`)
//                 echo (answer every event with the commit in ER_FIXTURE, no Effect)
import net from "node:net"
import { readFileSync } from "node:fs"
import { pathToFileURL } from "node:url"
import { Packr } from "msgpackr"

const t0 = performance.now()
const transport = process.env.ER_TRANSPORT ?? "stdio"
const enc = process.env.ER_ENC ?? "json"
const mode = process.env.ER_MODE ?? "app"

const packr = new Packr({ useRecords: false, encodeUndefinedAsNil: true })
const encode = enc === "json"
  ? v => Buffer.from(JSON.stringify(v))
  : v => packr.pack(v)
const decode = enc === "json"
  ? b => JSON.parse(b.toString("utf8"))
  : b => packr.unpack(b)

/** @type {{ write(b: Buffer): void, onData(f: (b: Buffer) => void): void }} */
let io
if (transport === "stdio") {
  io = { write: b => process.stdout.write(b), onData: f => process.stdin.on("data", f) }
} else {
  const sock = transport.startsWith("uds:")
    ? net.connect(transport.slice(4))
    : net.connect({ port: Number(transport.slice(4)), host: "127.0.0.1", noDelay: true })
  await new Promise((ok, err) => { sock.once("connect", ok); sock.once("error", err) })
  sock.setNoDelay?.(true)
  io = { write: b => sock.write(b), onData: f => sock.on("data", f) }
}

function send(msg) {
  const body = encode(msg)
  const head = Buffer.allocUnsafe(4)
  head.writeUInt32LE(body.length, 0)
  io.write(Buffer.concat([head, body]))
}

let buf = Buffer.alloc(0)
let onMessage = () => {}
io.onData(chunk => {
  buf = buf.length === 0 ? chunk : Buffer.concat([buf, chunk])
  while (buf.length >= 4) {
    const n = buf.readUInt32LE(0)
    if (buf.length < 4 + n) break
    const body = buf.subarray(4, 4 + n)
    buf = buf.subarray(4 + n)
    onMessage(decode(body))
  }
})

if (mode === "echo") {
  const fixture = JSON.parse(readFileSync(process.env.ER_FIXTURE, "utf8"))
  onMessage = msg => {
    if (msg.t === "event") send({ t: "commit", v: { ...fixture, repliesTo: msg.v.id } })
    else if (msg.t === "shutdown") process.exit(0)
  }
  send({ t: "hello", v: { protocol: 3, adapter: "echo" } })
} else {
  const calls = new Map()
  let nextCall = 1
  globalThis.__rune = {
    native: true,
    hello: h => send({ t: "hello", v: h }),
    commit: c => send({ t: "commit", v: c }),
    call(name, args, done) {
      const id = nextCall++
      calls.set(id, done)
      send({ t: "call", v: { id, name, args: args ?? null } })
      return id
    },
    cancelCall(id) {
      if (calls.delete(id)) send({ t: "cancel", v: { id } })
    },
    setLive: (name, value) => send({ t: "live", v: { name, value } }),
    dispatch: undefined,
    close: undefined,
    hot: undefined
  }
  onMessage = msg => {
    switch (msg.t) {
      case "event": return globalThis.__rune.dispatch?.(msg.v)
      case "reply": {
        const done = calls.get(msg.v.id)
        calls.delete(msg.v.id)
        return done?.(msg.v.ok, msg.v.value)
      }
      case "shutdown":
        return Promise.resolve(globalThis.__rune.close?.()).then(() => process.exit(0))
    }
  }
  const t1 = performance.now()
  await import(pathToFileURL(process.env.ER_BUNDLE).href)
  // Timing of the JS side, for the report (stderr; stdout may be the transport).
  process.stderr.write(`peer: runtime ${typeof Bun === "undefined" ? "node " + process.version : "bun " + Bun.version}, setup ${(t1 - t0).toFixed(1)} ms, bundle eval ${(performance.now() - t1).toFixed(1)} ms\n`)
}
