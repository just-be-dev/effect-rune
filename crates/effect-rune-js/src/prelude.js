// What a browser or Node would give Effect, evaluated before the bundle (docs/DESIGN.md section 2).
// Rust installs `__log(level, message)`, `__now()` and `__rune_host` ({ hello, commit, call,
// cancel, live, streamOpen, streamPull, streamClose, storeGet, storeSet, storeKeys }) first.
;(function (g) {
  "use strict"
  var log = g.__log, now = g.__now, host = g.__rune_host
  delete g.__log
  delete g.__now
  delete g.__rune_host

  // console → the runtime's log sink.
  function show(v) {
    if (typeof v === "string") return v
    if (v instanceof Error) return v.stack ? v.name + ": " + v.message + "\n" + v.stack : String(v)
    try {
      var s = JSON.stringify(v)
      return s === undefined ? String(v) : s
    } catch {
      return String(v)
    }
  }
  function logger(level) {
    return function () {
      var parts = []
      for (var i = 0; i < arguments.length; i++) parts.push(show(arguments[i]))
      log(level, parts.join(" "))
    }
  }
  g.console = {
    log: logger("info"), info: logger("info"), debug: logger("debug"), trace: logger("debug"),
    warn: logger("warn"), error: logger("error"),
    group: function () {}, groupEnd: function () {}, table: logger("info"),
    assert: function (ok) {
      if (!ok) logger("error").apply(null, ["Assertion failed"].concat([].slice.call(arguments, 1)))
    }
  }

  g.performance = { now: now, timeOrigin: Date.now() - now() }

  // Timers: a min-heap the event loop runs through `__rune.runTimers(now)`.
  var heap = [], byId = new Map(), nextId = 1, seq = 0
  function less(a, b) { return a.at < b.at || (a.at === b.at && a.seq < b.seq) }
  function up(i) {
    while (i > 0) {
      var p = (i - 1) >> 1
      if (!less(heap[i], heap[p])) break
      var t = heap[i]; heap[i] = heap[p]; heap[p] = t; i = p
    }
  }
  function down(i) {
    for (;;) {
      var l = 2 * i + 1, r = l + 1, m = i
      if (l < heap.length && less(heap[l], heap[m])) m = l
      if (r < heap.length && less(heap[r], heap[m])) m = r
      if (m === i) return
      var t = heap[i]; heap[i] = heap[m]; heap[m] = t; i = m
    }
  }
  function pop() {
    var top = heap[0], last = heap.pop()
    if (heap.length > 0) { heap[0] = last; down(0) }
    return top
  }
  function schedule(fn, ms, args, repeat) {
    if (typeof fn !== "function") throw new TypeError("timer callback must be a function")
    var delay = Math.max(0, Number(ms) || 0)
    var t = { id: nextId++, at: now() + delay, seq: seq++, fn: fn, args: args, every: repeat ? Math.max(1, delay) : 0 }
    byId.set(t.id, t)
    heap.push(t)
    up(heap.length - 1)
    return t.id
  }
  function cancel(id) {
    var t = byId.get(id)
    if (t) { t.fn = null; byId.delete(id) }
  }
  g.setTimeout = function (fn, ms) { return schedule(fn, ms, [].slice.call(arguments, 2), false) }
  g.setInterval = function (fn, ms) { return schedule(fn, ms, [].slice.call(arguments, 2), true) }
  g.setImmediate = function (fn) { return schedule(fn, 0, [].slice.call(arguments, 1), false) }
  g.clearTimeout = g.clearInterval = g.clearImmediate = cancel
  g.queueMicrotask = g.queueMicrotask || function (fn) { Promise.resolve().then(fn) }

  // Runs the timers due at `t`; returns the next deadline, or -1 with none.
  function runTimers(t) {
    while (heap.length > 0 && heap[0].at <= t) {
      var timer = pop()
      if (timer.fn === null) continue
      if (timer.every > 0) {
        timer.at = Math.max(timer.at + timer.every, t)
        timer.seq = seq++
        heap.push(timer)
        up(heap.length - 1)
      } else {
        byId.delete(timer.id)
      }
      try {
        timer.fn.apply(undefined, timer.args)
      } catch (e) {
        g.console.error("Uncaught error in timer:", e)
      }
      // Run one timer per call so microtasks it queued settle first, as in a browser.
      return 0
    }
    while (heap.length > 0 && heap[0].fn === null) pop()
    return heap.length > 0 ? heap[0].at : -1
  }

  // UTF-8 TextEncoder/TextDecoder (QuickJS has neither; Effect makes codecs at module load).
  function TextEncoder() {}
  TextEncoder.prototype.encoding = "utf-8"
  TextEncoder.prototype.encode = function (s) {
    s = s === undefined ? "" : String(s)
    var out = []
    for (var i = 0; i < s.length; i++) {
      var c = s.charCodeAt(i)
      if (c >= 0xd800 && c < 0xdc00 && i + 1 < s.length) {
        var d = s.charCodeAt(i + 1)
        if (d >= 0xdc00 && d < 0xe000) { c = 0x10000 + ((c - 0xd800) << 10) + (d - 0xdc00); i++ }
        else c = 0xfffd
      } else if (c >= 0xd800 && c < 0xe000) c = 0xfffd
      if (c < 0x80) out.push(c)
      else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63))
      else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63))
      else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63))
    }
    return new Uint8Array(out)
  }
  TextEncoder.prototype.encodeInto = function (s, dest) {
    var bytes = this.encode(s), n = Math.min(bytes.length, dest.length)
    dest.set(bytes.subarray(0, n))
    return { read: s.length, written: n }
  }
  function TextDecoder(label) {
    if (label !== undefined && !/^utf-?8$/i.test(String(label))) throw new RangeError("only utf-8 is supported")
  }
  TextDecoder.prototype.encoding = "utf-8"
  TextDecoder.prototype.decode = function (input) {
    if (input === undefined) return ""
    var b = input instanceof Uint8Array ? input
      : ArrayBuffer.isView(input) ? new Uint8Array(input.buffer, input.byteOffset, input.byteLength)
      : new Uint8Array(input)
    var s = "", i = 0
    while (i < b.length) {
      var c = b[i++], n = 0
      if (c >= 0xf0 && c < 0xf8) { n = 3; c &= 7 }
      else if (c >= 0xe0) { n = 2; c &= 15 }
      else if (c >= 0xc0) { n = 1; c &= 31 }
      else if (c >= 0x80) { s += "\ufffd"; continue }
      for (var k = 0; k < n; k++) {
        if (i >= b.length || (b[i] & 0xc0) !== 0x80) { c = 0xfffd; n = 0; break }
        c = (c << 6) | (b[i++] & 63)
      }
      if (c >= 0x10000) { c -= 0x10000; s += String.fromCharCode(0xd800 + (c >> 10), 0xdc00 + (c & 1023)) }
      else s += String.fromCharCode(c)
    }
    return s
  }
  g.TextEncoder = g.TextEncoder || TextEncoder
  g.TextDecoder = g.TextDecoder || TextDecoder

  // Host function calls: `call(name, args, done)` starts one and returns its id; Rust settles
  // it through `settleCall(id, ok, value)`, which calls `done(ok, value)` once.
  var calls = new Map(), nextCall = 1
  function call(name, args, done) {
    var id = nextCall++
    calls.set(id, done)
    try {
      host.call(String(name), id, args === undefined ? null : args)
    } catch (e) {
      calls.delete(id)
      throw e
    }
    return id
  }
  function cancelCall(id) {
    if (calls.delete(id)) host.cancel(id)
  }
  function settleCall(id, ok, value) {
    var done = calls.get(id)
    if (done === undefined) return
    calls.delete(id)
    done(ok, value)
  }

  // Host streams: `openStream(name, args, buffer, wake)` starts the producer and returns its id;
  // `pullStream(id)` takes `{ items, end }` (everything buffered, and how it ended); a pull that
  // found nothing gets one `wake()` through `wakeStream(id)` once there is more.
  var streams = new Map(), nextStream = 1
  function openStream(name, args, buffer, wake) {
    var id = nextStream++
    streams.set(id, wake)
    try {
      host.streamOpen(String(name), id, args === undefined ? null : args, buffer === undefined ? null : buffer)
    } catch (e) {
      streams.delete(id)
      throw e
    }
    return id
  }
  function pullStream(id) {
    return host.streamPull(id)
  }
  function closeStream(id) {
    if (streams.delete(id)) host.streamClose(id)
  }
  function wakeStream(id) {
    var wake = streams.get(id)
    if (wake !== undefined) wake()
  }

  // Hot reload (docs/DESIGN.md section 6). A dev bundle's modules register their exports as they
  // evaluate (`effect-rune run --watch` adds the call). A reload evaluates the new app part
  // between `begin` and `finish`; `finish` swaps every exported component through
  // effect/ui's hook, which keeps the mounted Models, and says whether that worked.
  var hotModules = new Map(), hotNext = null
  function isComponent(v) {
    return typeof v === "function" && "~effect/ui/Component" in v
  }
  var hot = {
    register: function (id, ns) { (hotNext || hotModules).set(id, ns) },
    reloading: function () { return hotNext !== null },
    begin: function () { hotNext = new Map() },
    abort: function () { hotNext = null },
    finish: function () {
      var next = hotNext
      hotNext = null
      var swap = g[Symbol.for("effect/ui/hot/swap")]
      if (next === null || typeof swap !== "function") return false
      var first = {}, after = {}, names = []
      next.forEach(function (ns, id) {
        var old = hotModules.get(id)
        if (old === undefined) return
        Object.keys(ns).forEach(function (k) {
          if (isComponent(ns[k]) && isComponent(old[k])) {
            var key = id + "#" + k
            first[key] = old[k]
            after[key] = ns[k]
            names.push(key)
          }
        })
      })
      if (!swap(first, after, names)) return false
      // The first exports stay registered: swap mutated them, and the mounted tree holds them.
      next.forEach(function (ns, id) { if (!hotModules.has(id)) hotModules.set(id, ns) })
      return true
    }
  }

  // The bridge the adapter talks to. `dispatch` and `close` are the adapter's to set.
  g.__rune = {
    hot: hot,
    native: true,
    hello: host.hello,
    commit: host.commit,
    call: call,
    cancelCall: cancelCall,
    settleCall: settleCall,
    openStream: openStream,
    pullStream: pullStream,
    closeStream: closeStream,
    wakeStream: wakeStream,
    setLive: host.live,
    // Experimental: JSON snapshots the host keeps across restarts (`LiveStore`).
    store: { get: host.storeGet, set: host.storeSet, keys: host.storeKeys },
    runTimers: runTimers,
    dispatch: undefined,
    close: undefined
  }
})(globalThis)
