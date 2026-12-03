/**
 * The `effect/ui` host for Rune (docs/DESIGN.md section 3).
 *
 * The node tree lives here, in JS, because `parentOf`/`nextOf` must answer synchronously. Host
 * calls mark the nodes they touch; `commit()` (called by `effect/ui` once per flush) sends the
 * full records of those nodes, and the ids of removed ones, through a `Transport`. Events from
 * Rust come back through `dispatch`.
 *
 * Nothing here knows about QuickJS: `RuneApp.run` connects it to the native `__rune` bridge, and
 * the tests connect it to a fake transport.
 */
import type { Renderer, View } from "effect/ui"
import { queueMicrotask } from "./globals.ts"
import type { Commit, Event, Hello, Kind, LiveBinding, Motion, NodeRecord, Request, Style } from "./protocol/index.ts"

/** The current protocol version. Must match `effect_rune::PROTOCOL_VERSION`. */
export const PROTOCOL_VERSION = 7

/** This package's version, sent in the `Hello`. */
export const ADAPTER_VERSION = "0.0.0"

/** Where the adapter sends what it produces: the native bridge, or a test's recorder. */
export interface Transport {
  hello(hello: Hello): void
  commit(commit: Commit): void
}

/** Layout tags, and the `Kind` each becomes. */
const layoutKinds: Readonly<Record<string, Kind>> = {
  row: { _tag: "Row" },
  col: { _tag: "Col" },
  box: { _tag: "Box" },
  text: { _tag: "Text" },
  spacer: { _tag: "Spacer" },
  virtualList: { _tag: "VirtualList" },
  shortcut: { _tag: "Shortcut" },
  menu: { _tag: "Menu" },
  menuItem: { _tag: "MenuItem" },
  menuSeparator: { _tag: "MenuSeparator" },
  popover: { _tag: "Popover" }
}

/** Kinds whose record carries `props`. */
const takesProps = (kind: Kind) =>
  kind._tag === "Registered" || kind._tag === "Text" || kind._tag === "VirtualList" || kind._tag === "Shortcut" ||
  kind._tag === "Menu" || kind._tag === "MenuItem" || kind._tag === "Popover"

/**
 * The `Motion` a flush's `$.viewTransition(types)` asks for (section 4.7): `"instant"` lands it
 * at once, `"spring:<secs>[:<bounce>]"` animates on that spring, anything else (or `[]`) animates
 * on Rune's default spring. The first type that names a motion wins.
 */
export const motionOf = (types: ReadonlyArray<string>): Motion => {
  for (const t of types) {
    if (t === "instant") return { _tag: "Instant" }
    if (t.startsWith("spring:")) {
      const [d, b] = t.slice(7).split(":").map(Number)
      if (d !== undefined && Number.isFinite(d) && d > 0) {
        return { _tag: "Spring", duration: d, bounce: b !== undefined && Number.isFinite(b) ? b : 0 }
      }
    }
  }
  return { _tag: "Animated" }
}

/** Tags that take children. Registered views decide for themselves on the Rust side. */
const leafTags: ReadonlySet<string> = new Set(["spacer", "shortcut", "menuItem", "menuSeparator"])

/** The host's node: one record's worth of state plus tree links. */
export class RuneNode {
  parent: RuneNode | undefined = undefined
  readonly children: Array<RuneNode> = []
  text: string | undefined
  key: string | undefined = undefined
  style: Style = {}
  props: Record<string, unknown> = {}
  live: Array<LiveBinding> = []
  handlers: Readonly<Record<string, View.Handler<unknown, any>>> = {}
  dispatch: Renderer.Dispatch | undefined = undefined
  /** Sent to Rust at least once, so removing it needs a `drop`. */
  sent = false
  /** In the tree (or not yet inserted); false once removed. */
  alive = true
  /**
   * For controlled inputs: the latest input revision an event from this node carried
   * (docs/DESIGN.md section 4.3). Sent with every record so Rust can tell a reply to its latest
   * edit from a stale one.
   */
  rev = 0
  constructor(
    readonly id: number,
    readonly tag: string,
    readonly kind: Kind,
    text?: string
  ) {
    this.text = text
  }

  /** The events JS listens to, in a stable order. */
  get on(): Array<string> {
    return Object.keys(this.handlers).sort()
  }
}

export interface Adapter {
  readonly host: Renderer.Host<RuneNode>
  /** The container to mount into: node 0, `Kind::Root` on the Rust side. */
  readonly root: RuneNode
  /** Delivers an input event from Rust to the handler of its node. */
  dispatch(event: Event): void
  /** Sends the `Hello` handshake. `RuneApp.run` calls it before mounting. */
  hello(): void
  /** Sends what changed since the last commit, if anything. `effect/ui` calls it per flush. */
  commit(): void
  /**
   * Queues a focus or scroll request for Rust to carry out once it has applied the commit that
   * carries it. The ref Commands call it after a render commit, so it schedules a commit of its
   * own on a microtask.
   */
  request(request: Request): void
  /** The node with `id`, while it's alive. For tests. */
  node(id: number): RuneNode | undefined
}

export interface AdapterOptions {
  /** Called when an event arrives for a node that is gone or has no handler for it. */
  readonly onStrayEvent?: ((event: Event) => void) | undefined
  /**
   * Registers mounted roots with `effect/ui`'s hot swap hook, so a reloaded module's components
   * replace the mounted ones and keep their Models (`effect-rune run --watch`).
   */
  readonly hot?: boolean | undefined
}

/** Makes one adapter: one surface, one node tree, one sequence of commits. */
export const makeAdapter = (transport: Transport, options: AdapterOptions = {}): Adapter => {
  let nextId = 1
  let seq = 0
  let replyTo: number | undefined
  const nodes = new Map<number, RuneNode>()
  const dirty = new Set<RuneNode>()
  const dropped = new Set<number>()
  let requests: Array<Request> = []
  let commitQueued = false
  let motion: Motion = { _tag: "Default" }

  const root = new RuneNode(0, "root", { _tag: "Root" })
  nodes.set(0, root)
  dirty.add(root)

  const touch = (node: RuneNode) => {
    if (node.alive) dirty.add(node)
  }

  const make = (tag: string, kind: Kind, text?: string) => {
    const node = new RuneNode(nextId++, tag, kind, text)
    nodes.set(node.id, node)
    dirty.add(node)
    return node
  }

  const unlink = (node: RuneNode) => {
    const parent = node.parent
    if (parent === undefined) return
    parent.children.splice(parent.children.indexOf(node), 1)
    node.parent = undefined
    touch(parent)
  }

  const kill = (node: RuneNode) => {
    node.alive = false
    node.dispatch = undefined
    nodes.delete(node.id)
    dirty.delete(node)
    if (node.sent) dropped.add(node.id)
    for (const child of node.children) kill(child)
  }

  const revive = (node: RuneNode) => {
    node.alive = true
    nodes.set(node.id, node)
    dropped.delete(node.id)
    dirty.add(node)
    for (const child of node.children) revive(child)
  }

  const record = (node: RuneNode): NodeRecord => {
    const rec: NodeRecord = {
      id: node.id,
      kind: node.kind,
      style: node.style,
      props: takesProps(node.kind) ? node.props : null,
      on: node.on,
      children: node.children.map(c => c.id),
      rev: node.rev,
      live: node.live
    }
    if (node.key !== undefined) rec.key = node.key
    if (node.text !== undefined) rec.text = node.text
    return rec
  }

  const host: Renderer.Host<RuneNode> = {
    elements: ["rune"],
    // Toggles, sliders and text fields show what the Model says; effect/ui re-sets these
    // every flush, and after an event whose update did not follow the edit.
    controlled: new Set(["checked", "value"]),
    runsMounts: true,
    hot: options.hot === true,
    createElement(tag) {
      const kind = layoutKinds[tag] ?? (tag.startsWith("kit.") || tag.startsWith("view:")
        ? { _tag: "Registered" as const, name: tag.startsWith("view:") ? tag.slice(5) : tag }
        : undefined)
      if (kind === undefined) throw new Error(`effect-rune: unknown element <${tag}>`)
      return make(tag, kind)
    },
    createText: text => make("#text", { _tag: "Text" }, text),
    setText(node, text) {
      if (node.tag !== "#text") throw new Error("effect-rune: setText on an element")
      if (node.text === text) return
      node.text = text
      touch(node)
    },
    setAttr(node, name) {
      throw new Error(`effect-rune: <${node.tag}> has no attribute '${name}'; use prop() or style()`)
    },
    setProp(node, name, value) {
      if (name === "key") {
        const key = value === undefined ? undefined : String(value)
        if (node.key === key) return
        node.key = key
      } else if (name === "style") {
        const next = (value ?? {}) as Style
        if (sameJson(node.style, next)) return
        node.style = next
      } else if (name === "live") {
        const next = (value ?? []) as Array<LiveBinding>
        if (sameJson(node.live, next)) return
        node.live = next
      } else {
        if (!takesProps(node.kind)) {
          throw new Error(`effect-rune: <${node.tag}> has no prop '${name}'; layout tags take style()`)
        }
        if (sameJson(node.props[name], value)) return
        if (value === undefined) {
          const { [name]: _, ...rest } = node.props
          node.props = rest
        } else {
          node.props = { ...node.props, [name]: value }
        }
      }
      touch(node)
    },
    insertBefore(parent, node, ref) {
      if (leafTags.has(parent.tag) || parent.tag === "#text") {
        throw new Error(`effect-rune: <${parent.tag}> cannot hold children`)
      }
      if (ref !== undefined && ref.parent !== parent) {
        throw new Error("effect-rune: insertion reference is not a child of the parent")
      }
      if (ref === node) return
      for (let a: RuneNode | undefined = parent; a !== undefined; a = a.parent) {
        if (a === node) throw new Error("effect-rune: cannot insert a node into its own subtree")
      }
      unlink(node)
      if (!node.alive) revive(node)
      parent.children.splice(ref === undefined ? parent.children.length : parent.children.indexOf(ref), 0, node)
      node.parent = parent
      touch(parent)
    },
    remove(node) {
      if (node === root) throw new Error("effect-rune: cannot remove the root")
      unlink(node)
      kill(node)
    },
    parentOf: node => node.parent,
    nextOf(node) {
      const siblings = node.parent?.children
      if (siblings === undefined) return undefined
      return siblings[siblings.indexOf(node) + 1]
    },
    setEvents(node, handlers, dispatch, options) {
      for (const name in options) {
        if (options[name]?.preventDefault) throw new Error(`effect-rune: '${name}' is not cancellable`)
      }
      const before = node.on.join(",")
      node.handlers = handlers
      node.dispatch = dispatch
      if (node.on.join(",") !== before) touch(node)
    },
    commit: () => adapter.commit(),
    // A flush whose update asked for `$.viewTransition(types)`. `effect/ui` renders the rest of
    // the flush after `update` (deferred), so the motion rides on the next commit that sends
    // anything, then goes back to Default.
    viewTransition(update, types) {
      motion = motionOf(types)
      update()
    }
  }

  const adapter: Adapter = {
    host,
    root,
    node: id => nodes.get(id),
    hello() {
      transport.hello({ protocol: PROTOCOL_VERSION, adapter: ADAPTER_VERSION })
    },
    dispatch(event) {
      const node = nodes.get(event.node)
      const handler = node?.handlers[event.name]
      if (node === undefined || handler === undefined || node.dispatch === undefined) {
        options.onStrayEvent?.(event)
        return
      }
      replyTo = event.id
      // An edit of a controlled input: the next record of this node answers it, whatever the
      // Model makes of the edit (section 4.3), so it goes out even when nothing else changed.
      if (event.rev > node.rev) {
        node.rev = event.rev
        touch(node)
      }
      // Unit payloads (a press) arrive as null.
      node.dispatch(event.name, handler, event.payload === null ? undefined : event.payload)
    },
    request(request) {
      requests.push(request)
      if (commitQueued) return
      commitQueued = true
      queueMicrotask(() => {
        commitQueued = false
        adapter.commit()
      })
    },
    commit() {
      if (dirty.size === 0 && dropped.size === 0 && requests.length === 0) return
      const upsert: Array<NodeRecord> = []
      for (const node of dirty) {
        node.sent = true
        upsert.push(record(node))
      }
      const commit: Commit = { seq: ++seq, upsert, drop: [...dropped], motion, requests }
      requests = []
      motion = { _tag: "Default" }
      if (replyTo !== undefined) commit.repliesTo = replyTo
      dirty.clear()
      dropped.clear()
      replyTo = undefined
      transport.commit(commit)
    }
  }
  return adapter
}

/** Structural equality for JSON-like values (props and styles are plain data). */
const sameJson = (a: unknown, b: unknown): boolean => {
  if (Object.is(a, b)) return true
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false
  if (Array.isArray(a) !== Array.isArray(b)) return false
  const ka = Object.keys(a), kb = Object.keys(b)
  if (ka.length !== kb.length) return false
  for (const k of ka) {
    if (!sameJson((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k])) return false
  }
  return true
}
