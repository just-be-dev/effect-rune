/** The notes a first run starts with: one of everything the preview draws. */
import type { Comment, Note } from "./notes.ts"

const F = "```"

const WELCOME = `# Welcome to Notes

A small Markdown notebook built with **effect-rune**: Effect UI on the Model/Message loop, drawn by
Rune in a real window. Everything you see is a \`kit\` control or a Markdown block.

## Try this

- Edit this note on the left and watch the preview follow. Press **⌘S** to save it.
- Press **⌘F** to find in the preview; **↩** goes to the next match and **Esc** closes the bar.
- Select some words in the preview and press **Comment**. The words stay highlighted; press them
  to read or change the comment. The inspector on the right lists every comment on the note.
- **⌘N** starts a new note, **⇧⌘⌫** deletes the one you are reading, **⌥⌘I** hides the inspector.

## Shortcuts

| Keys | Does |
|---|---|
| ⌘N | New note |
| ⌘S or ⌘↩ | Save |
| ⌘1 ⌘2 ⌘3 | Edit, Preview, Split |
| ⌘F, ⌘G, ⇧⌘G | Find, next, previous |
| ⇧⌘⌫ | Delete the note |
| ⌥⌘I | Show or hide the inspector |

> Notes live in the app's data folder. Quit and open the app again: they are still here.
`

const ARCHITECTURE = `# Architecture sketch

How a key press becomes pixels. The Model never leaves TypeScript; Rune only ever sees a tree.

${F}mermaid
flowchart LR
  Key[Key press] --> Rune[Rune window]
  Rune -->|event| Msg[Message]
  Msg --> Update[update]
  Update -->|Model| View[view]
  View -->|commit| Rune
  Update -.->|Command| Disk[(notes.json)]
${F}

## The loop in code

${F}ts
const update = {
  Typed: ({ model }, { text }) => ({ ...model, body: text }),
  Saved: ($) => $.evolve({ dirty: false })
}
${F}

## Who talks to whom

${F}mermaid
sequenceDiagram
  participant You
  participant Rune
  participant App as effect/ui app
  You->>Rune: select words
  Rune->>App: selection { start, end }
  App->>Rune: commit (highlight + popover)
  You->>Rune: press Comment
  Rune->>App: press
${F}

Comments are ranges of this Markdown source, so they stay on their words when the window resizes.
`

const READING = `# Reading list

Things to read next, and why.

- [x] [Effect](https://effect.website): the runtime under everything here
- [x] [Rune](https://github.com/anomalyco/rune): the Rust UI framework
- [ ] [effect-swiftui](https://github.com/tanvesh01/effect-swiftui): the design this one follows
- [ ] The CommonMark spec, once, end to end

## Pictures

An image from the web, drawn inline (with no network it falls back to its description):

![The Rune organisation's avatar](https://github.com/anomalyco.png?size=160)

## Status

| Book | Pages | Done |
|---|---:|:---:|
| Types and Programming Languages | 623 | ~~yes~~ not yet |
| The Rust Programming Language | 560 | yes |
`

const paragraph = (i: number): string =>
  [
    `A program is a description of work. An effect is that description as a value, so it can be run, retried, interrupted or combined before anything happens.`,
    `Failures are values too. A typed error says what can go wrong in the signature, and the code that handles it says what to do about it.`,
    `Services are named in the type of the effect that needs them, and a layer builds them once. Tests swap a layer; the program does not change.`,
    `A UI is a function of its Model. The update function is pure, so what it asks for is data: a command, run by the runtime, answered with a message.`
  ][i % 4]!

const LONG = `# Why effects? A long read

A longer note, long enough to scroll, with a few repeated words for find.

${Array.from({ length: 4 }, (_, s) =>
  `## Part ${s + 1}\n\n${Array.from({ length: 4 }, (_, p) => paragraph(s + p)).join("\n\n")}\n`
).join("\n")}
## Closing

The effect is the plan; the runtime is the one who carries it out. Say it once more: an effect
is a value.
`

const HOUR = 3_600_000

const comment = (body: string, quote: string, text: string, id: string, at: number): Comment => {
  const start = body.indexOf(quote)
  return { id, start, end: start + quote.length, quote, text, at }
}

/** Four notes, the first edited most recently. `now` is the clock at the first run. */
export const seedNotes = (now: number): ReadonlyArray<Note> => {
  const note = (id: string, body: string, ago: number, comments: ReadonlyArray<Comment> = []): Note => ({
    id,
    body,
    saved: body,
    updatedAt: now - ago,
    comments
  })
  return [
    note("welcome", WELCOME, 0),
    note("architecture", ARCHITECTURE, 2 * HOUR, [
      comment(ARCHITECTURE, "The Model never leaves TypeScript", "Worth a diagram of its own.", "c-architecture-1", now - HOUR),
      comment(ARCHITECTURE, "stay on their words", "Say how: the range is in source offsets.", "c-architecture-2", now - HOUR)
    ]),
    note("reading", READING, 26 * HOUR),
    note("long-read", LONG, 5 * 24 * HOUR)
  ]
}
