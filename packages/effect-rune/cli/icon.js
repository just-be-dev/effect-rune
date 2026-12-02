// @ts-check
// App icons for `effect-rune package` (docs/DESIGN.md, "M7 as built"): one square PNG in, the
// sizes each platform wants out (`.icns` for macOS, `.ico` for Windows, a 256 px PNG for Linux).
// Plain JS with node:zlib, so packaging needs no image tools on any platform.
import * as zlib from "node:zlib"

/** @typedef {{ width: number, height: number, rgba: Uint8Array }} Image */

const SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])

/** Channels per pixel of a PNG colour type (palette images are not taken). */
const CHANNELS = /** @type {Record<number, number>} */ ({ 0: 1, 2: 3, 4: 2, 6: 4 })

/**
 * Decodes an 8-bit, non-interlaced greyscale, RGB or RGBA PNG (what image editors export).
 * @param {Uint8Array} bytes
 * @returns {Image}
 */
export const decodePng = bytes => {
  const buf = Buffer.from(bytes)
  if (!buf.subarray(0, 8).equals(SIGNATURE)) throw new Error("not a PNG")
  let width = 0
  let height = 0
  let channels = 0
  /** @type {Buffer[]} */
  const data = []
  for (let at = 8; at < buf.length;) {
    const len = buf.readUInt32BE(at)
    const type = buf.toString("latin1", at + 4, at + 8)
    const body = buf.subarray(at + 8, at + 8 + len)
    if (type === "IHDR") {
      width = body.readUInt32BE(0)
      height = body.readUInt32BE(4)
      const depth = body[8]
      const colour = body[9] ?? -1
      const interlace = body[12]
      channels = CHANNELS[colour] ?? 0
      if (depth !== 8 || channels === 0 || interlace !== 0) {
        throw new Error("the icon must be an 8-bit, non-interlaced RGB(A) or greyscale PNG")
      }
    } else if (type === "IDAT") data.push(body)
    else if (type === "IEND") break
    at += 12 + len
  }
  const raw = zlib.inflateSync(Buffer.concat(data))
  const stride = width * channels
  const px = new Uint8Array(stride * height)
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)]
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1))
    const out = y * stride
    for (let x = 0; x < stride; x++) {
      const a = x >= channels ? /** @type {number} */ (px[out + x - channels]) : 0
      const b = y > 0 ? /** @type {number} */ (px[out - stride + x]) : 0
      const c = x >= channels && y > 0 ? /** @type {number} */ (px[out - stride + x - channels]) : 0
      const v = /** @type {number} */ (line[x])
      let p
      switch (filter) {
        case 0: p = v; break
        case 1: p = v + a; break
        case 2: p = v + b; break
        case 3: p = v + ((a + b) >> 1); break
        case 4: {
          const q = a + b - c
          const pa = Math.abs(q - a)
          const pb = Math.abs(q - b)
          const pc = Math.abs(q - c)
          p = v + (pa <= pb && pa <= pc ? a : pb <= pc ? b : c)
          break
        }
        default: throw new Error(`bad PNG filter ${filter}`)
      }
      px[out + x] = p & 0xff
    }
  }
  const rgba = new Uint8Array(width * height * 4)
  for (let i = 0; i < width * height; i++) {
    const s = i * channels
    const g = /** @type {number} */ (px[s])
    const [r, gg, b, a] = channels === 1
      ? [g, g, g, 255]
      : channels === 2
      ? [g, g, g, px[s + 1]]
      : channels === 3
      ? [g, px[s + 1], px[s + 2], 255]
      : [g, px[s + 1], px[s + 2], px[s + 3]]
    rgba.set([r, /** @type {number} */ (gg), /** @type {number} */ (b), /** @type {number} */ (a)], i * 4)
  }
  return { width, height, rgba }
}

const CRC = (() => {
  const t = new Uint32Array(256)
  for (let n = 0; n < 256; n++) {
    let c = n
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    t[n] = c >>> 0
  }
  return t
})()

const crc32 = (/** @type {Buffer} */ b) => {
  let c = 0xffffffff
  for (const byte of b) c = /** @type {number} */ (CRC[(c ^ byte) & 0xff]) ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}

const chunk = (/** @type {string} */ type, /** @type {Buffer} */ body) => {
  const head = Buffer.alloc(8)
  head.writeUInt32BE(body.length, 0)
  head.write(type, 4, "latin1")
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), body])), 0)
  return Buffer.concat([head, body, crc])
}

/**
 * An RGBA PNG of `img`.
 * @param {Image} img
 */
export const encodePng = img => {
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(img.width, 0)
  ihdr.writeUInt32BE(img.height, 4)
  ihdr.set([8, 6, 0, 0, 0], 8)
  const stride = img.width * 4
  const raw = Buffer.alloc((stride + 1) * img.height)
  for (let y = 0; y < img.height; y++) {
    raw[y * (stride + 1)] = 0
    raw.set(img.rgba.subarray(y * stride, (y + 1) * stride), y * (stride + 1) + 1)
  }
  return Buffer.concat([
    SIGNATURE,
    chunk("IHDR", ihdr),
    chunk("IDAT", zlib.deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0))
  ])
}

/**
 * `img` scaled to `size` x `size`: each output pixel averages the source pixels it covers
 * (premultiplied, so transparent edges keep their colour). Scaling up repeats pixels.
 * @param {Image} img
 * @param {number} size
 * @returns {Image}
 */
export const resize = (img, size) => {
  const out = new Uint8Array(size * size * 4)
  const sx = img.width / size
  const sy = img.height / size
  for (let y = 0; y < size; y++) {
    const y0 = Math.floor(y * sy)
    const y1 = Math.max(y0 + 1, Math.floor((y + 1) * sy))
    for (let x = 0; x < size; x++) {
      const x0 = Math.floor(x * sx)
      const x1 = Math.max(x0 + 1, Math.floor((x + 1) * sx))
      let r = 0
      let g = 0
      let b = 0
      let a = 0
      for (let j = y0; j < y1; j++) {
        for (let i = x0; i < x1; i++) {
          const p = (j * img.width + i) * 4
          const alpha = /** @type {number} */ (img.rgba[p + 3])
          r += /** @type {number} */ (img.rgba[p]) * alpha
          g += /** @type {number} */ (img.rgba[p + 1]) * alpha
          b += /** @type {number} */ (img.rgba[p + 2]) * alpha
          a += alpha
        }
      }
      const n = (x1 - x0) * (y1 - y0)
      const o = (y * size + x) * 4
      out[o] = a === 0 ? 0 : Math.round(r / a)
      out[o + 1] = a === 0 ? 0 : Math.round(g / a)
      out[o + 2] = a === 0 ? 0 : Math.round(b / a)
      out[o + 3] = Math.round(a / n)
    }
  }
  return { width: size, height: size, rgba: out }
}

/**
 * The square icon in `bytes`, checked.
 * @param {Uint8Array} bytes
 * @param {string} name the file, for errors
 */
export const readIcon = (bytes, name) => {
  let img
  try {
    img = decodePng(bytes)
  } catch (e) {
    throw new Error(`${name}: ${e instanceof Error ? e.message : e}`)
  }
  if (img.width !== img.height) throw new Error(`${name}: the icon must be square (it is ${img.width}x${img.height})`)
  return img
}

/** The PNG of `img` at `size`, unscaled when it is that size already. */
const pngAt = (/** @type {Image} */ img, /** @type {number} */ size) =>
  encodePng(img.width === size ? img : resize(img, size))

/**
 * A macOS `.icns`: PNGs from 16 to 1024 px (each `OSType` holds one size, the `@2x` ones too).
 * @param {Image} img
 */
export const icns = img => {
  /** @type {Array<[string, number]>} */
  const types = [
    ["icp4", 16],
    ["icp5", 32],
    ["ic11", 32],
    ["ic12", 64],
    ["ic07", 128],
    ["ic13", 256],
    ["ic08", 256],
    ["ic14", 512],
    ["ic09", 512],
    ["ic10", 1024]
  ]
  /** @type {Map<number, Buffer>} */
  const pngs = new Map()
  const entries = types.map(([type, size]) => {
    const png = pngs.get(size) ?? pngAt(img, size)
    pngs.set(size, png)
    const head = Buffer.alloc(8)
    head.write(type, 0, "latin1")
    head.writeUInt32BE(png.length + 8, 4)
    return Buffer.concat([head, png])
  })
  const body = Buffer.concat(entries)
  const head = Buffer.alloc(8)
  head.write("icns", 0, "latin1")
  head.writeUInt32BE(body.length + 8, 4)
  return Buffer.concat([head, body])
}

/**
 * A Windows `.ico` with PNG images at 16, 24, 32, 48, 64 and 256 px.
 * @param {Image} img
 */
export const ico = img => {
  const sizes = [16, 24, 32, 48, 64, 256]
  const pngs = sizes.map(s => pngAt(img, s))
  const head = Buffer.alloc(6 + 16 * sizes.length)
  head.writeUInt16LE(0, 0)
  head.writeUInt16LE(1, 2)
  head.writeUInt16LE(sizes.length, 4)
  let offset = head.length
  sizes.forEach((s, i) => {
    const e = 6 + 16 * i
    const png = /** @type {Buffer} */ (pngs[i])
    head[e] = s >= 256 ? 0 : s
    head[e + 1] = s >= 256 ? 0 : s
    head.writeUInt16LE(1, e + 4)
    head.writeUInt16LE(32, e + 6)
    head.writeUInt32LE(png.length, e + 8)
    head.writeUInt32LE(offset, e + 12)
    offset += png.length
  })
  return Buffer.concat([head, ...pngs])
}

/** The PNG Linux desktops take (256 px). */
export const linuxPng = (/** @type {Image} */ img) => pngAt(img, 256)

/**
 * The default icon, for an app without `effectRune.icon`: a rounded indigo square with a white
 * ring, drawn here so the package needs no image file.
 * @param {number} [size]
 * @returns {Image}
 */
export const defaultIcon = (size = 1024) => {
  const rgba = new Uint8Array(size * size * 4)
  const half = size / 2
  const inset = size * 0.1
  const radius = size * 0.18
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const px = x + 0.5
      const py = y + 0.5
      // Signed distance to the rounded square (negative inside).
      const qx = Math.abs(px - half) - (half - inset - radius)
      const qy = Math.abs(py - half) - (half - inset - radius)
      const outside = Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - radius
      const cover = Math.min(1, Math.max(0, 0.5 - outside))
      // The ring: distance to a circle of radius 0.22 size, 0.07 size thick.
      const ring = Math.abs(Math.hypot(px - half, py - half) - size * 0.22) - size * 0.035
      const white = Math.min(1, Math.max(0, 0.5 - ring))
      const t = py / size
      const r = 79 - 30 * t
      const g = 70 - 20 * t
      const b = 229 - 40 * t
      const o = (y * size + x) * 4
      rgba[o] = Math.round(r + (255 - r) * white)
      rgba[o + 1] = Math.round(g + (255 - g) * white)
      rgba[o + 2] = Math.round(b + (255 - b) * white)
      rgba[o + 3] = Math.round(255 * cover)
    }
  }
  return { width: size, height: size, rgba }
}
