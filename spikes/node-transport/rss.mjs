// Resident memory of a runtime that has mounted the counter (stub bridge, no transport).
import { pathToFileURL } from "node:url"
globalThis.__rune = { native: true, hello() {}, commit() {}, call: () => 0, cancelCall() {}, setLive() {}, dispatch: undefined, close: undefined }
await import(pathToFileURL(process.argv[2]).href)
setTimeout(() => {
  globalThis.gc?.()
  const m = process.memoryUsage()
  process.stdout.write(`rss ${(m.rss / 2 ** 20).toFixed(1)} MB, heapUsed ${(m.heapUsed / 2 ** 20).toFixed(1)} MB\n`)
  process.exit(0)
}, 300)
