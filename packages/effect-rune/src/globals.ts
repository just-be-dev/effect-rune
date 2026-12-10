/**
 * The host globals the library uses, typed here rather than through `lib: ["dom"]` or
 * `@types/node`. Apps type-check the library's `.ts` sources with their own tsconfig, and the
 * one `effect-rune init` writes has `lib: ["es2022"]` and `types: []` (the JS thread is QuickJS,
 * neither a browser nor Node), where these names do not exist. `effect-rune-js`'s prelude, Bun
 * and Node all provide them at run time. `tsconfig.bare.json` checks the library under exactly
 * those settings.
 */
interface HostGlobals {
  queueMicrotask(callback: () => void): void
  readonly console: {
    debug(...data: ReadonlyArray<unknown>): void
    warn(...data: ReadonlyArray<unknown>): void
    error(...data: ReadonlyArray<unknown>): void
  }
  readonly TextEncoder: new() => { encode(input: string): Uint8Array }
}

// SAFETY: every runtime the library runs on (effect-rune-js's QuickJS prelude, Bun, Node) defines
// these three globals; es2022's `typeof globalThis` just does not declare them.
const host = (): HostGlobals => globalThis as unknown as HostGlobals

/** `globalThis.queueMicrotask`. */
export const queueMicrotask = (callback: () => void): void => host().queueMicrotask(callback)

/** `globalThis.console`, the methods the library logs with. */
export const console: HostGlobals["console"] = {
  debug: (...data) => host().console.debug(...data),
  warn: (...data) => host().console.warn(...data),
  error: (...data) => host().console.error(...data)
}

/** UTF-8 bytes of `text` (`globalThis.TextEncoder`). */
export const utf8 = (text: string): Uint8Array => new (host().TextEncoder)().encode(text)
