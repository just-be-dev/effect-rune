/**
 * Where notes live: the notes themselves in `notes.json` in the app's data folder (`RuneFiles`,
 * written atomically by the runner), and the window's layout in preferences (`RunePrefs`). The
 * first run, with no file yet, starts with the sample notes.
 */
import { RuneFiles, RunePrefs } from "@just-be/effect-rune"
import * as Clock from "effect/Clock"
import * as Effect from "effect/Effect"
import { defaultUi, Library, type Note, Ui } from "./notes.ts"
import { seedNotes } from "./seed.ts"

const notesFile = Effect.map(RuneFiles.dirs(), dirs => `${dirs.data}/notes.json`)

/** Everything the app starts from; `seeded` says it made the sample notes (so they get saved). */
export const load = Effect.fn("Store.load")(function*() {
  const path = yield* notesFile
  const now = yield* Clock.currentTimeMillis
  const exists = yield* RuneFiles.exists(path)
  const notes: ReadonlyArray<Note> = exists ? (yield* RuneFiles.readJson(path, Library)).notes : seedNotes(now)
  const ui = (yield* RunePrefs.get("ui", Ui)) ?? defaultUi
  return { notes, ui, now, seeded: !exists }
})

export const saveNotes = Effect.fn("Store.saveNotes")(function*(notes: ReadonlyArray<Note>) {
  const path = yield* notesFile
  yield* RuneFiles.writeJson(path, { version: 1, notes } satisfies typeof Library.Type)
})

export const saveUi = Effect.fn("Store.saveUi")(function*(ui: Ui) {
  yield* RunePrefs.set("ui", ui)
})

/** The clock, for ids and "last edited". */
export const now = Clock.currentTimeMillis
