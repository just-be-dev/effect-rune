/**
 * Key chords as typed strings (docs/DESIGN.md section 4.8), checked against what Rune's `Chord`
 * parses: modifiers in the order `mod`, `ctrl`, `alt`, `shift`, `super`, then one key.
 *
 * `mod` is the platform's primary modifier: ⌘ on macOS, Ctrl on Windows and Linux. `ctrl` is
 * always Control, and `super` is ⌘ on macOS and the Windows/Super key elsewhere, so cross-platform
 * shortcuts use `mod`.
 *
 * ```ts
 * const find: Chord = "mod+f"
 * const findInFiles: Chord = "mod+shift+f"
 * const merge: Chord = "mod+alt+m"
 * ```
 */

type Letter =
  | "a" | "b" | "c" | "d" | "e" | "f" | "g" | "h" | "i" | "j" | "k" | "l" | "m"
  | "n" | "o" | "p" | "q" | "r" | "s" | "t" | "u" | "v" | "w" | "x" | "y" | "z"
type Digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
type Punctuation = "," | "." | "/" | ";" | "'" | "[" | "]" | "\\" | "-" | "=" | "`" | "+"
type FunctionKey = `f${1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 20 | 21 | 22 | 23 | 24}`
type NamedKey =
  | "space" | "enter" | "tab" | "escape" | "backspace" | "delete" | "insert"
  | "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown"

/** One key a chord ends with. */
export type ChordKey = Letter | Digit | Punctuation | FunctionKey | NamedKey

type Opt<M extends string> = "" | `${M}+`

/** The modifiers a chord starts with, in canonical order (each optional). */
export type ChordMods = `${Opt<"mod">}${Opt<"ctrl">}${Opt<"alt">}${Opt<"shift">}${Opt<"super">}`

/** A key chord: `"mod+f"`, `"mod+shift+f"`, `"f5"`, `"escape"`. */
export type Chord = `${ChordMods}${ChordKey}`

/** One chord, or alternatives (any of them fires). An empty list binds nothing. */
export type Chords = Chord | ReadonlyArray<Chord>

/** Other chords on a platform, in place of the default there. */
export interface PlatformChords {
  readonly mac?: Chords
  readonly windows?: Chords
  readonly linux?: Chords
}
