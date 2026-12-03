/** Rich-text vocabulary helpers: `dataUrl` must match the platform's base64 (no `btoa` in QuickJS). */
import { describe, expect, test } from "bun:test"
import { dataUrl } from "../src/index.ts"

describe("dataUrl", () => {
  test("encodes every padding case like Buffer", () => {
    for (const n of [0, 1, 2, 3, 4, 5, 255, 256, 1000]) {
      const bytes = Uint8Array.from({ length: n }, (_, i) => (i * 37 + 11) & 0xff)
      expect(dataUrl(bytes, "image/png")).toBe(`data:image/png;base64,${Buffer.from(bytes).toString("base64")}`)
    }
  })
})
