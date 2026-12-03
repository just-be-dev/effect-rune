/**
 * The runner's standard services (docs/DESIGN.md section 6.2): HTTP, preferences, files,
 * shell, clipboard, notifications and socket streams, as typed Effects over host functions. `effect-rune run` (and any runner built with
 * `effect_rune_runner::Runner`) registers them; a library app gets them by calling
 * `effect_rune_runner::services::install` on its `HostFunctions`.
 *
 * ```ts
 * const todos = RuneFiles.readJson("~/todos.json", Schema.Array(Todo))
 * const res = yield* RuneHttp.get("https://example.com/api", { headers: { accept: "application/json" } })
 * ```
 *
 * Every call fails with `HostCallError` (the function's name and the Rust error) and is cancelled
 * with its fiber.
 */
import * as Base64 from "effect/encoding/Base64"
import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"
import * as KeyValueStore from "effect/persistence/KeyValueStore"
import * as Result from "effect/Result"
import * as Schema from "effect/Schema"
import * as Stream from "effect/Stream"
import { RuneHost, type StreamBuffer } from "./command.ts"
import { utf8 } from "./globals.ts"
import { HostCallError, type Json, make, stream } from "./host.ts"

type Run<A> = Effect.Effect<A, HostCallError, RuneHost>

const fail = (name: string, message: string) => Effect.fail(new HostCallError({ name, message }))

const optional = <S extends Schema.Top>(s: S) => Schema.optional(Schema.NullOr(s))
const Headers = Schema.Array(Schema.Tuple([Schema.String, Schema.String]))

// ---------------------------------------------------------------------------------------------
// HTTP

const HttpRequest = Schema.Struct({
  method: Schema.String,
  url: Schema.String,
  headers: Schema.optional(Headers),
  body: optional(Schema.String),
  bodyBase64: optional(Schema.String),
  timeoutMs: optional(Schema.Number)
})

/** What came back. A non-2xx status is a response, not a failure. */
export const HttpResponse = Schema.Struct({
  status: Schema.Number,
  headers: Headers,
  /** The body when it is UTF-8; otherwise `null` and `bodyBase64` has it. */
  body: Schema.NullOr(Schema.String),
  bodyBase64: Schema.NullOr(Schema.String)
})
export type HttpResponse = typeof HttpResponse.Type

const httpRequest = make("effect-rune/http.request", { args: HttpRequest, success: HttpResponse })

/** Options of an HTTP call. */
export interface HttpOptions {
  readonly headers?: Readonly<Record<string, string>> | undefined
  /** Fails the call after this many milliseconds; 30 s by default. */
  readonly timeoutMs?: number | undefined
}

/** A request body: text, bytes, or a value sent as JSON (with `content-type: application/json`). */
export type HttpBody = string | Uint8Array | { readonly json: unknown }

const request = (method: string, url: string, body: HttpBody | undefined, options: HttpOptions = {}) => {
  const headers = Object.entries(options.headers ?? {})
  let text: string | undefined
  let bytes: string | undefined
  if (typeof body === "string") text = body
  else if (body instanceof Uint8Array) bytes = Base64.encode(body)
  else if (body !== undefined) {
    text = JSON.stringify(body.json)
    if (!headers.some(([k]) => k.toLowerCase() === "content-type")) headers.push(["content-type", "application/json"])
  }
  return httpRequest({
    method,
    url,
    headers,
    body: text,
    bodyBase64: bytes,
    timeoutMs: options.timeoutMs
  })
}

/** The body as text (decoded from base64 when it was not UTF-8). */
export const text = (r: HttpResponse): string =>
  r.body ?? (r.bodyBase64 === null ? "" : Result.getOrElse(Base64.decodeString(r.bodyBase64), () => ""))

/** The body as bytes. */
export const bytes = (r: HttpResponse): Uint8Array =>
  r.bodyBase64 !== null
    ? Result.getOrElse(Base64.decode(r.bodyBase64), () => new Uint8Array())
    : utf8(r.body ?? "")

/** A response header (case-insensitive), or `undefined`. */
export const header = (r: HttpResponse, name: string): string | undefined =>
  r.headers.find(([k]) => k.toLowerCase() === name.toLowerCase())?.[1]

export const RuneHttp = {
  /** Any method. */
  request: (method: string, url: string, body?: HttpBody, options?: HttpOptions): Run<HttpResponse> =>
    request(method, url, body, options),
  get: (url: string, options?: HttpOptions): Run<HttpResponse> => request("GET", url, undefined, options),
  delete: (url: string, options?: HttpOptions): Run<HttpResponse> => request("DELETE", url, undefined, options),
  post: (url: string, body: HttpBody, options?: HttpOptions): Run<HttpResponse> => request("POST", url, body, options),
  put: (url: string, body: HttpBody, options?: HttpOptions): Run<HttpResponse> => request("PUT", url, body, options),
  patch: (url: string, body: HttpBody, options?: HttpOptions): Run<HttpResponse> =>
    request("PATCH", url, body, options),
  /** GETs `url` and decodes its JSON body with `schema`; a non-2xx status or a bad body fails. */
  getJson: <A>(url: string, schema: Schema.Codec<A, any>, options?: HttpOptions): Run<A> =>
    Effect.flatMap(request("GET", url, undefined, options), r =>
      r.status < 200 || r.status > 299
        ? fail("effect-rune/http.request", `GET ${url}: HTTP ${r.status}`)
        : decodeJson("effect-rune/http.request", schema, text(r))),
  text,
  bytes,
  header
}

const decodeJson = <A>(name: string, schema: Schema.Codec<A, any>, raw: string): Run<A> =>
  Effect.suspend(() => {
    let parsed: unknown
    try {
      parsed = JSON.parse(raw)
    } catch (e) {
      return fail(name, `not JSON: ${e instanceof Error ? e.message : String(e)}`)
    }
    return Effect.mapError(Schema.decodeUnknownEffect(schema)(parsed), e => new HostCallError({ name, message: e.message }))
  })

// ---------------------------------------------------------------------------------------------
// Preferences

const prefsGet = make("effect-rune/prefs.get", { args: Schema.Struct({ key: Schema.String }), success: Schema.Unknown })
const prefsSet = make("effect-rune/prefs.set", {
  args: Schema.Struct({ key: Schema.String, value: Schema.Unknown }),
  success: Schema.Unknown
})
const prefsRemove = make("effect-rune/prefs.remove", {
  args: Schema.Struct({ key: Schema.String }),
  success: Schema.Unknown
})

/**
 * Small values the app keeps between runs, in one JSON file in the platform's config folder
 * (`rune::prefs::Prefs` for the runner's `--app-id`). Each `set` is written at once.
 */
export const RunePrefs = {
  /** The value under `key` decoded with `schema`, or `undefined` when there is none. */
  get: <A>(key: string, schema: Schema.Codec<A, any>): Run<A | undefined> =>
    Effect.flatMap(prefsGet({ key }), v =>
      v === null || v === undefined
        ? Effect.succeed(undefined)
        : Effect.mapError(
          Schema.decodeUnknownEffect(schema)(v),
          e => new HostCallError({ name: "effect-rune/prefs.get", message: `${key}: ${e.message}` })
        )),
  set: (key: string, value: Json): Run<void> => Effect.asVoid(prefsSet({ key, value })),
  remove: (key: string): Run<void> => Effect.asVoid(prefsRemove({ key })),
  keys: (): Run<ReadonlyArray<string>> => prefsKeys(undefined)
}

const prefsKeys = make("effect-rune/prefs.keys", { success: Schema.Array(Schema.String) })

/**
 * Effect's `KeyValueStore` over the preferences file, for code written against it (string
 * values; a value `RunePrefs.set` stored as JSON reads back as its JSON text).
 */
export const layerKeyValueStore: Layer.Layer<KeyValueStore.KeyValueStore, never, RuneHost> = Layer.effect(
  KeyValueStore.KeyValueStore,
  Effect.map(Effect.context<RuneHost>(), ctx => {
    const err = (method: string, key?: string) => (e: HostCallError) =>
      new KeyValueStore.KeyValueStoreError({ method, message: e.message, cause: e, ...(key === undefined ? {} : { key }) })
    const run = <A>(eff: Run<A>, method: string, key?: string) =>
      eff.pipe(Effect.provideContext(ctx), Effect.mapError(err(method, key)))
    const keys = run(prefsKeys(undefined), "keys")
    return KeyValueStore.makeStringOnly({
      get: key =>
        run(prefsGet({ key }), "get", key).pipe(
          Effect.map(v => v === null || v === undefined ? undefined : typeof v === "string" ? v : JSON.stringify(v))
        ),
      set: (key, value) => run(Effect.asVoid(prefsSet({ key, value })), "set", key),
      remove: key => run(Effect.asVoid(prefsRemove({ key })), "remove", key),
      keys,
      size: Effect.map(keys, k => k.length),
      clear: Effect.flatMap(keys, ks => Effect.forEach(ks, key => run(prefsRemove({ key }), "clear", key), { discard: true }))
    })
  })
)

// ---------------------------------------------------------------------------------------------
// Files

const PathArg = Schema.Struct({ path: Schema.String })

/** What `RuneFiles.stat` finds. */
export const Stat = Schema.Struct({
  isFile: Schema.Boolean,
  isDir: Schema.Boolean,
  size: Schema.Number,
  /** Milliseconds since the Unix epoch. */
  modifiedMs: Schema.NullOr(Schema.Number)
})
export type Stat = typeof Stat.Type

export const DirEntry = Schema.Struct({ name: Schema.String, isDir: Schema.Boolean })
export type DirEntry = typeof DirEntry.Type

/** The app's folders (`rune::dirs::AppDirs` for the runner's `--app-id`). */
export const Dirs = Schema.Struct({
  config: Schema.String,
  data: Schema.String,
  cache: Schema.String,
  logs: Schema.String,
  home: Schema.optional(Schema.String),
  downloads: Schema.optional(Schema.String)
})
export type Dirs = typeof Dirs.Type

const filesDirs = make("effect-rune/files.dirs", { success: Dirs })
const readText = make("effect-rune/files.readText", { args: PathArg, success: Schema.String })
const readBase64 = make("effect-rune/files.readBase64", { args: PathArg, success: Schema.String })
const write = make("effect-rune/files.write", {
  args: Schema.Struct({ path: Schema.String, text: optional(Schema.String), base64: optional(Schema.String) }),
  success: Schema.Unknown
})
const stat = make("effect-rune/files.stat", { args: PathArg, success: Schema.NullOr(Stat) })
const list = make("effect-rune/files.list", { args: PathArg, success: Schema.Array(DirEntry) })
const makeDir = make("effect-rune/files.makeDir", { args: PathArg, success: Schema.Unknown })
const remove = make("effect-rune/files.remove", { args: PathArg, success: Schema.Unknown })

/** Options of a file dialog. */
export interface DialogOptions {
  readonly title?: string | undefined
  /** The folder it opens in (`~/` allowed). */
  readonly directory?: string | undefined
  /** The suggested name (save dialogs). */
  readonly fileName?: string | undefined
  /** Named extension lists, e.g. `[["JSON", ["json"]]]`. */
  readonly filters?: ReadonlyArray<readonly [string, ReadonlyArray<string>]> | undefined
}

const DialogArg = Schema.Struct({
  title: optional(Schema.String),
  directory: optional(Schema.String),
  fileName: optional(Schema.String),
  filters: Schema.optional(Schema.Array(Schema.Tuple([Schema.String, Schema.Array(Schema.String)])))
})
const dialog = (name: string) => make(name, { args: DialogArg, success: Schema.NullOr(Schema.String) })
const openDialog = dialog("effect-rune/files.openDialog")
const saveDialog = dialog("effect-rune/files.saveDialog")
const folderDialog = dialog("effect-rune/files.folderDialog")
const dialogArgs = (o: DialogOptions) => ({
  title: o.title,
  directory: o.directory,
  fileName: o.fileName,
  filters: o.filters
})

/**
 * The file system. Paths are absolute, or start with `~/` for the home folder. Writes create
 * missing folders and replace the file in one step (written beside it, then renamed).
 */
export const RuneFiles = {
  dirs: (): Run<Dirs> => filesDirs(undefined),
  readText: (path: string): Run<string> => readText({ path }),
  readBytes: (path: string): Run<Uint8Array> =>
    Effect.flatMap(readBase64({ path }), b64 =>
      Result.match(Base64.decode(b64), {
        onFailure: e => fail("effect-rune/files.readBase64", e.message),
        onSuccess: Effect.succeed
      })),
  /** The JSON in `path` decoded with `schema`. */
  readJson: <A>(path: string, schema: Schema.Codec<A, any>): Run<A> =>
    Effect.flatMap(readText({ path }), raw => decodeJson("effect-rune/files.readText", schema, raw)),
  writeText: (path: string, text: string): Run<void> => Effect.asVoid(write({ path, text })),
  writeBytes: (path: string, bytes: Uint8Array): Run<void> =>
    Effect.asVoid(write({ path, base64: Base64.encode(bytes) })),
  /** `value` as indented JSON. */
  writeJson: (path: string, value: unknown): Run<void> =>
    Effect.asVoid(write({ path, text: `${JSON.stringify(value, null, 2)}\n` })),
  /** What is at `path`, or `null` when nothing is. */
  stat: (path: string): Run<Stat | null> => stat({ path }),
  exists: (path: string): Run<boolean> => Effect.map(stat({ path }), s => s !== null),
  /** A folder's entries, sorted by name. */
  list: (path: string): Run<ReadonlyArray<DirEntry>> => list({ path }),
  makeDir: (path: string): Run<void> => Effect.asVoid(makeDir({ path })),
  /** Removes a file or a folder with everything in it; nothing there is fine. */
  remove: (path: string): Run<void> => Effect.asVoid(remove({ path })),
  /** The native open dialog: the picked file, or `null` when cancelled. */
  openDialog: (options: DialogOptions = {}): Run<string | null> => openDialog(dialogArgs(options)),
  /** The native save dialog: the chosen path, or `null` when cancelled. */
  saveDialog: (options: DialogOptions = {}): Run<string | null> => saveDialog(dialogArgs(options)),
  /** The native folder picker, or `null` when cancelled. */
  folderDialog: (options: DialogOptions = {}): Run<string | null> => folderDialog(dialogArgs(options))
}

// ---------------------------------------------------------------------------------------------
// Shell

export const ShellOutput = Schema.Struct({
  /** The exit code; `null` when a signal ended it. */
  code: Schema.NullOr(Schema.Number),
  stdout: Schema.String,
  stderr: Schema.String
})
export type ShellOutput = typeof ShellOutput.Type

const shellRun = make("effect-rune/shell.run", {
  args: Schema.Struct({
    command: Schema.String,
    args: Schema.Array(Schema.String),
    cwd: optional(Schema.String),
    env: Schema.optional(Schema.Record(Schema.String, Schema.String)),
    stdin: optional(Schema.String),
    timeoutMs: optional(Schema.Number)
  }),
  success: ShellOutput
})

export interface ShellOptions {
  readonly cwd?: string | undefined
  readonly env?: Readonly<Record<string, string>> | undefined
  readonly stdin?: string | undefined
  /** Kills it and fails after this many milliseconds. */
  readonly timeoutMs?: number | undefined
}

const openUrl = make("effect-rune/shell.openUrl", { args: Schema.Struct({ url: Schema.String }), success: Schema.Unknown })
const openPath = make("effect-rune/shell.openPath", { args: PathArg, success: Schema.Unknown })

/** Runs programs. No shell parses the command: `command` is the program, `args` its arguments. */
export const RuneShell = {
  run: (command: string, args: ReadonlyArray<string> = [], options: ShellOptions = {}): Run<ShellOutput> =>
    shellRun({
      command,
      args,
      cwd: options.cwd,
      env: options.env,
      stdin: options.stdin,
      timeoutMs: options.timeoutMs
    }),
  /** `run`, failing unless it exits 0; succeeds with its stdout. */
  output: (command: string, args: ReadonlyArray<string> = [], options: ShellOptions = {}): Run<string> =>
    Effect.flatMap(RuneShell.run(command, args, options), o =>
      o.code === 0
        ? Effect.succeed(o.stdout)
        : fail("effect-rune/shell.run", `${command} exited ${o.code ?? "on a signal"}: ${o.stderr.trim()}`)),
  /** Opens `url` in the default browser. */
  openUrl: (url: string): Run<void> => Effect.asVoid(openUrl({ url })),
  /** Opens a file or folder with its default app (Finder for a folder). */
  openPath: (path: string): Run<void> => Effect.asVoid(openPath({ path }))
}

// ---------------------------------------------------------------------------------------------
// Socket

/** Where `RuneSocket` connects: a Unix socket path (`~` expands) or a TCP `host:port`. */
export type SocketAddress = { readonly unix: string } | { readonly tcp: string }

/** Why a socket stream failed. `decode` is `RuneSocket.json`'s: a line that is not the schema. */
export class SocketError extends Schema.TaggedError<SocketError>()("SocketError", {
  reason: Schema.Literals(["badAddress", "connect", "write", "read", "lineTooLong", "decode"]),
  message: Schema.String
}) {}

export interface SocketOptions {
  /** Written once connected (a subscribe request, say). End it with `\n` for a line protocol. */
  readonly send?: string | undefined
  /** A longer line fails the stream (`lineTooLong`). Default 1 MiB. */
  readonly maxLineBytes?: number | undefined
  /** Default 5000 (TCP). */
  readonly connectTimeoutMs?: number | undefined
  /** Lines waiting for the script; when full the socket is not read (`suspend`, the default). */
  readonly buffer?: StreamBuffer | undefined
}

const socketLines = stream("effect-rune/socket.lines", {
  args: Schema.Struct({
    address: Schema.Union([Schema.Struct({ unix: Schema.String }), Schema.Struct({ tcp: Schema.String })]),
    send: optional(Schema.String),
    maxLineBytes: optional(Schema.Number),
    connectTimeoutMs: optional(Schema.Number)
  }),
  item: Schema.String,
  error: SocketError
})

const jsonLine = <A>(schema: Schema.Codec<A, any>) => {
  const decode = Schema.decodeUnknownEffect(Schema.fromJsonString(schema))
  return (line: string) =>
    Effect.mapError(decode(line), e => new SocketError({ reason: "decode", message: e.message }))
}

/**
 * Reads a daemon's socket as a `Stream` (the `effect-rune/socket.lines` host stream): no
 * polling, no long-poll call held open. Each line arrives as it is read; closing the Stream's
 * scope (interrupting it, a `take`, the Subscription ending) shuts the socket down.
 *
 * ```ts
 * Subscription.make("daemon", RuneSocket.json({ unix: "~/.helm/daemon.sock" }, Event, { send: '{"subscribe":"*"}\n' })
 *   .pipe(Stream.map(e => Message.Event({ e }))))
 * ```
 */
export const RuneSocket = {
  /** Every line read (without its `\n`), until the other side closes the socket. */
  lines: (address: SocketAddress, options: SocketOptions = {}): Stream.Stream<string, SocketError | HostCallError, RuneHost> =>
    socketLines({
      address,
      send: options.send,
      maxLineBytes: options.maxLineBytes,
      connectTimeoutMs: options.connectTimeoutMs
    }, options.buffer),
  /** `lines`, each a JSON value decoded with `schema` (NDJSON). Blank lines are skipped. */
  json: <A>(address: SocketAddress, schema: Schema.Codec<A, any>, options: SocketOptions = {}): Stream.Stream<A, SocketError | HostCallError, RuneHost> => {
    const decode = jsonLine(schema)
    return RuneSocket.lines(address, options).pipe(
      Stream.filter(line => line.trim() !== ""),
      Stream.mapEffect(decode)
    )
  }
}

// ---------------------------------------------------------------------------------------------
// Clipboard

const clipboardWrite = make("effect-rune/clipboard.write", {
  args: Schema.Struct({ text: Schema.String }),
  success: Schema.Unknown
})
const clipboardRead = make("effect-rune/clipboard.read", { success: Schema.String })

/** The system clipboard (text). */
export const RuneClipboard = {
  write: (text: string): Run<void> => Effect.asVoid(clipboardWrite({ text })),
  read: (): Run<string> => clipboardRead(undefined)
}

// ---------------------------------------------------------------------------------------------
// Notifications

/**
 * Whether the system lets the app notify: `allowed`, `provisional` (macOS: quietly, to
 * Notification Center), `notDetermined` (macOS: not asked yet), `denied`, or `unavailable` (see
 * `RuneNotify.available`).
 */
export const NotificationPermission = Schema.Literals(["allowed", "provisional", "notDetermined", "denied", "unavailable"])
export type NotificationPermission = typeof NotificationPermission.Type

/** A click on one of the app's notifications. */
export const NotificationClick = Schema.Struct({
  /** The notification's id. */
  id: Schema.String,
  /** The button clicked (`NotificationOptions.actions`), or `null` for the notification itself. */
  action: Schema.NullOr(Schema.String),
  /** The notification's `info`, plus Rune's own keys (`rune.action`, ...). */
  info: Headers
})
export type NotificationClick = typeof NotificationClick.Type

/** What a notification says. Posting another with the same `id` replaces it. */
export interface NotificationOptions {
  readonly id: string
  readonly title: string
  readonly body?: string | undefined
  /** Plays the system's notification sound; silent by default. */
  readonly sound?: boolean | undefined
  /** Strings a click hands back (`NotificationClick.info`), such as what to open. */
  readonly info?: Readonly<Record<string, string>> | undefined
  /** Buttons, as `{ id: label }`; a click on one comes back with `action` = its id. */
  readonly actions?: Readonly<Record<string, string>> | undefined
}

const notifyAvailable = make("effect-rune/notify.available", { success: Schema.Boolean })
const notifyPermission = make("effect-rune/notify.permission", { success: NotificationPermission })
const notifyRequest = make("effect-rune/notify.requestPermission", { success: NotificationPermission })
const notifyPost = make("effect-rune/notify.post", {
  args: Schema.Struct({
    id: Schema.String,
    title: Schema.String,
    body: optional(Schema.String),
    sound: optional(Schema.Boolean),
    info: Headers,
    actions: Headers
  }),
  success: Schema.Boolean
})
const notifyRemove = make("effect-rune/notify.remove", {
  args: Schema.Struct({ ids: Schema.Array(Schema.String) }),
  success: Schema.Unknown
})
const notifyNextClick = make("effect-rune/notify.nextClick", { success: NotificationClick })

/**
 * System notifications: macOS Notification Center, Windows toasts, Linux
 * `org.freedesktop.Notifications`.
 *
 * On macOS only a packaged app (`effect-rune package`) can notify: under `effect-rune run`
 * `available` is false and `post` does nothing. On Windows the runner registers the app's id, name
 * and icon for its toasts at startup; on Linux a notification server has to answer on the session
 * bus.
 */
export const RuneNotify = {
  /** Whether this process can post at all. */
  available: (): Run<boolean> => notifyAvailable(undefined),
  /** The current permission, without asking. */
  permission: (): Run<NotificationPermission> => notifyPermission(undefined),
  /** Asks for permission (macOS prompts once) without posting anything. */
  requestPermission: (): Run<NotificationPermission> => notifyRequest(undefined),
  /**
   * Posts a notification; succeeds with whether it was handed to the system (false when the app
   * cannot notify). On macOS the first post asks for permission.
   */
  post: (n: NotificationOptions): Run<boolean> =>
    notifyPost({
      id: n.id,
      title: n.title,
      body: n.body,
      sound: n.sound,
      info: Object.entries(n.info ?? {}),
      actions: Object.entries(n.actions ?? {})
    }),
  /** Takes the app's delivered notifications with these ids back out of the system's list. */
  remove: (...ids: ReadonlyArray<string>): Run<void> => Effect.asVoid(notifyRemove({ ids })),
  /**
   * Clicks on the app's notifications, from launch on (a click that started the app included).
   * Each click goes to one consumer: run one fiber over it.
   */
  clicks: Stream.fromEffectRepeat(notifyNextClick(undefined))
}
