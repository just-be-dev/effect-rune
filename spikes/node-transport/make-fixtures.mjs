// Larger commits for the echo benchmark: the counter's mount records copied to n nodes.
import { readFileSync, writeFileSync } from "node:fs"
const strip = v => Array.isArray(v) ? v.map(strip) : v !== null && typeof v === "object" ? Object.fromEntries(Object.entries(v).filter(([, x]) => x !== null).map(([k, x]) => [k, strip(x)])) : v
const mount = strip(JSON.parse(readFileSync("out/mount-commit.json", "utf8")))
const press = strip(JSON.parse(readFileSync("out/press-commit.json", "utf8")))
writeFileSync("out/press-stripped.json", JSON.stringify(press))
console.log("press", JSON.stringify(press).length, "mount", JSON.stringify(mount).length)
for (const n of [1000, 10000]) {
  const upsert = []
  for (let i = 0; upsert.length < n; i++) {
    for (const r of mount.upsert) {
      if (upsert.length >= n) break
      upsert.push({ ...r, id: upsert.length + 1, key: r.key === undefined || r.key === null ? null : `${r.key}-${i}`, children: r.children.map(c => c + i * 100) })
    }
  }
  const c = { ...mount, upsert }
  writeFileSync(`out/commit-${n}.json`, JSON.stringify(c))
  console.log(n, JSON.stringify(c).length)
}
