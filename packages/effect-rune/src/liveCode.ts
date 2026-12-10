/**
 * `LiveCode` (experimental, docs/DESIGN.md section 8): the app edits its own source from inside
 * the window. `effect-rune run --live` (the runner's `--live-code`) turns it on.
 *
 * `apply` writes a file, type-checks the project, rebuilds the bundle and reloads the script: a
 * hot swap when the change allows one, a restart otherwise, with persisted components coming back
 * from `LiveStore`. A type error or a failed build puts the file back and returns why; the
 * running script is not touched. `undo` puts back the file of the last applied edit. The undo
 * stack and the last outcome live in the host, so the script that a reload started reads them
 * with `status`.
 *
 * A reload may replace the script that asked for it before the reply arrives: read the outcome
 * with `status` when the app starts rather than relying on the reply.
 */
import type * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import type { RuneHost } from "./command.ts"
import { type HostCallError, make } from "./host.ts"

/** One type error the checker reported. */
export const CheckDiagnostic = Schema.Struct({
  file: Schema.String,
  line: Schema.Number,
  column: Schema.Number,
  /** `TS2322`. */
  code: Schema.String,
  message: Schema.String
})
export type CheckDiagnostic = typeof CheckDiagnostic.Type

/** Milliseconds each phase took (0: it did not run). */
export const Timings = Schema.Struct({
  writeMs: Schema.Number,
  checkMs: Schema.Number,
  bundleMs: Schema.Number
})
export type Timings = typeof Timings.Type

/** How an edit, an undo or a rebuild went. */
export const ApplyResult = Schema.Union([
  /** Built; the script is reloading onto it. */
  Schema.TaggedStruct("Applied", { file: Schema.String, timings: Timings, undoDepth: Schema.Number }),
  /** The checker found errors; the file is as it was. */
  Schema.TaggedStruct("Rejected", {
    file: Schema.String,
    diagnostics: Schema.Array(CheckDiagnostic),
    /** The checker's whole output, for an error in no known shape. */
    output: Schema.String,
    timings: Timings
  }),
  /** The bundle did not build; the file is as it was. */
  Schema.TaggedStruct("BuildFailed", { file: Schema.String, message: Schema.String, timings: Timings })
])
export type ApplyResult = typeof ApplyResult.Type

export const LiveCodeStatus = Schema.Struct({
  /** The TypeScript files at the app's root. */
  files: Schema.Array(Schema.String),
  undoDepth: Schema.Number,
  /** The last edit, undo or rebuild, which may have started this script. */
  last: Schema.NullOr(ApplyResult),
  /** From the reload request to this script's first `status` call, when a reload started it. */
  reloadMs: Schema.NullOr(Schema.Number)
})
export type LiveCodeStatus = typeof LiveCodeStatus.Type

const read = make("effect-rune/liveCode.read", {
  args: Schema.Struct({ file: Schema.String }),
  success: Schema.String
})
const apply = make("effect-rune/liveCode.apply", {
  args: Schema.Struct({ file: Schema.String, source: Schema.String }),
  success: ApplyResult
})
const undo = make("effect-rune/liveCode.undo", { success: ApplyResult })
const rebuild = make("effect-rune/liveCode.rebuild", { success: ApplyResult })
const status = make("effect-rune/liveCode.status", { success: LiveCodeStatus })

type Run<A> = Effect.Effect<A, HostCallError, RuneHost>

export const LiveCode = {
  /** The source of `file`, a path relative to the app's root. */
  read: (file: string): Run<string> => read({ file }),
  /** Writes, checks, builds and reloads; see the module docs. */
  apply: (file: string, source: string): Run<ApplyResult> => apply({ file, source }),
  /** Puts back the last applied edit and reloads. Fails when there is none. */
  undo: (): Run<ApplyResult> => undo(undefined),
  /** Rebuilds from the files on disk (edited elsewhere) and reloads: the in-app reload. */
  reload: (): Run<ApplyResult> => rebuild(undefined),
  /** The editable files, the undo depth, the last outcome and the reload time. */
  status: (): Run<LiveCodeStatus> => status(undefined)
}
