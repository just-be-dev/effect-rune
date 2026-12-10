/**
 * `LiveStore` (experimental, docs/DESIGN.md section 8): component state that outlives the
 * script. The QuickJS runtime is disposable; the host keeps a store of JSON snapshots for the life
 * of the window and hands it to every runtime it starts. A persisted component writes its Model
 * to its slot after each `update` that changed it, and its `init` starts from the slot when there
 * is one, so a restart (in-app reload, a change that cannot hot swap) comes back where it was.
 *
 * ```ts
 * export const Counter = LiveStore.persist(component({ name: "Counter", model: Model, message: Message }).make({ ... }))
 * ```
 *
 * A snapshot that no longer decodes with the component's Model schema (a field renamed, a type
 * changed) does not fail the app: `init` runs as on a first start, the snapshot moves to a
 * `<key>~stale` slot, and `LiveStore.fallbacks()` says so, for the app to show. When the schema
 * comes back (an undo), the stale snapshot decodes again and is restored.
 */
import * as Cause from "effect/Cause"
import * as Exit from "effect/Exit"
import * as Schema from "effect/Schema"
import type { Component } from "effect/ui"
import { console } from "./globals.ts"

/** What `effect-rune-js`'s prelude installs as `__rune.store`: JSON text by key, synchronous. */
export interface StoreBridge {
  get(key: string): string | undefined
  /** `undefined` removes the slot. */
  set(key: string, json: string | undefined): void
  keys(): ReadonlyArray<string>
}

/** A slot whose snapshot did not decode with the current schema, so its component started fresh. */
export interface Fallback {
  readonly key: string
  /** Why it did not decode: the schema's first issue. */
  readonly reason: string
}

/** The props of a component, for a key per instance. */
export type PropsOf<C> = C extends Component.Members<string, infer P, any, any, any, any, any, any, never> ? P : never

export interface PersistOptions<Props> {
  /**
   * The slot. Defaults to the component's name, which suits a component mounted once; a
   * component with several instances names each from its props.
   */
  readonly key?: string | ((props: Props) => string) | undefined
}

// Without the native runtime (bun tests, a browser), slots live as long as this module.
const memory = new Map<string, string>()
const detached: StoreBridge = {
  get: key => memory.get(key),
  set: (key, json) => {
    if (json === undefined) memory.delete(key)
    else memory.set(key, json)
  },
  keys: () => [...memory.keys()]
}

interface StoreGlobal {
  readonly __rune?: { readonly native?: boolean; readonly store?: StoreBridge } | undefined
}

const bridge = (): StoreBridge => {
  const native = (globalThis as StoreGlobal).__rune
  return native?.native === true && native.store !== undefined ? native.store : detached
}

let fallbacks: ReadonlyArray<Fallback> = []

const STALE = "~stale"

const firstLine = (cause: Cause.Cause<unknown>): string => {
  const error = Cause.squash(cause)
  const text = error instanceof Error ? error.message : String(error)
  return text.split("\n").find(line => line.trim() !== "")?.trim() ?? text
}

/** Parses and decodes `json`, or says why it does not. */
const decode = <A>(codec: Schema.Codec<A, any>, json: string): { readonly ok: true; readonly value: A } | {
  readonly ok: false
  readonly reason: string
} => {
  let parsed: unknown
  try {
    parsed = JSON.parse(json)
  } catch (e) {
    return { ok: false, reason: `not JSON: ${e instanceof Error ? e.message : String(e)}` }
  }
  const exit = Schema.decodeUnknownExit(codec)(parsed)
  return Exit.isSuccess(exit) ? { ok: true, value: exit.value } : { ok: false, reason: firstLine(exit.cause) }
}

const encode = <A>(codec: Schema.Codec<A, any>, key: string, value: A): string | undefined => {
  try {
    return JSON.stringify(Schema.encodeUnknownSync(codec)(value))
  } catch (e) {
    console.warn(`LiveStore ${JSON.stringify(key)}: not saved: ${e instanceof Error ? e.message : String(e)}`)
    return undefined
  }
}

/**
 * Reads slot `key` with `codec`, falling back to its stale slot. A snapshot that does not decode
 * moves to the stale slot (swapping with it) and is recorded in `fallbacks()`.
 */
const restore = <A>(codec: Schema.Codec<A, any>, key: string): A | undefined => {
  const store = bridge()
  const current = store.get(key)
  if (current === undefined) return undefined
  const fresh = decode(codec, current)
  if (fresh.ok) return fresh.value
  const staleKey = key + STALE
  const stale = store.get(staleKey)
  store.set(staleKey, current)
  if (stale !== undefined) {
    const old = decode(codec, stale)
    if (old.ok) {
      store.set(key, stale)
      return old.value
    }
  }
  fallbacks = [...fallbacks.filter(f => f.key !== key), { key, reason: fresh.reason }]
  console.warn(`LiveStore ${JSON.stringify(key)}: the snapshot does not fit the Model; started fresh (${fresh.reason})`)
  return undefined
}

type AnyComponent = Component.Members<string, any, any, any, any, any, any, any, never>

export const LiveStore = {
  /**
   * Makes `component` keep its Model in the host store, and returns it. It changes the
   * component in place (its `init` and `update`), as `effect/ui`'s hot swap does, so call it
   * once, where the component is defined.
   */
  persist<C extends AnyComponent>(component: C, options: PersistOptions<PropsOf<C>> = {}): C {
    const named = options.key
    const keyOf: (props: PropsOf<C>) => string = typeof named === "function"
      ? named
      : () => named ?? component.definition.name
    const codec: Schema.Codec<unknown, any> = Schema.toCodecJson(component.model)
    const init = component.init
    const update = component.update
    const save = (key: string, model: unknown) => {
      const json = encode(codec, key, model)
      if (json !== undefined) bridge().set(key, json)
    }
    const members: Pick<AnyComponent, "init" | "update"> = {
      init: props => {
        const next = init(props)
        const key = keyOf(props)
        const restored = restore(codec, key)
        if (restored === undefined) {
          save(key, next.model)
          return next
        }
        return { ...next, model: restored }
      },
      update: (model, msg, props, ...rest) => {
        const next = update(model, msg, props, ...rest)
        if (next.model !== model) save(keyOf(props), next.model)
        return next
      }
    }
    // SAFETY: `effect/ui` defines a component's fields writable (its hot swap replaces them),
    // and the runtime reads `init` and `update` from the component on every call.
    Object.assign(component, members)
    return component
  },

  /** The snapshot under `key`, decoded with `schema`; `undefined` when there is none or it does not fit. */
  get<A>(key: string, schema: Schema.Codec<A, any>): A | undefined {
    const json = bridge().get(key)
    if (json === undefined) return undefined
    const r = decode(Schema.toCodecJson(schema), json)
    return r.ok ? r.value : undefined
  },

  /** Replaces the snapshot under `key` with `value`, encoded with `schema`. */
  set<A>(key: string, schema: Schema.Codec<A, any>, value: A): void {
    const json = encode(Schema.toCodecJson(schema), key, value)
    if (json !== undefined) bridge().set(key, json)
  },

  /** Forgets the snapshot under `key` (and its stale one). */
  remove(key: string): void {
    bridge().set(key, undefined)
    bridge().set(key + STALE, undefined)
  },

  /** Every slot's key, stale ones included. */
  keys(): ReadonlyArray<string> {
    return bridge().keys()
  },

  /** The slots whose snapshot did not fit since this script started, newest last. */
  fallbacks(): ReadonlyArray<Fallback> {
    return fallbacks
  }
}
