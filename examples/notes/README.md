# Notes

A Markdown notes app in a real window: the example that uses the 0.3.0 pieces together. TypeScript
only; the runner draws it.

```sh
cargo build -p effect-rune-runner        # once, from the repo root
cd examples/notes && bun run dev         # effect-rune run main.ts --watch
```

| Piece | What it uses |
|---|---|
| Shell | `kit.splitView`: notes sidebar, editor/preview, comments inspector (⌥⌘I) |
| Sidebar | `virtualList` of `kit.listRow` (title, first line, time, comment-count badge), search `textField`, sort `kit.select` |
| Editor | controlled `kit.textArea`; ⌘S or ⌘↩ marks the note saved |
| Preview | `kit.markdown`: mermaid fences, images, code, tables; links go through the `link` event to `RuneShell.openUrl` |
| Find | ⌘F, ⌘G, ⇧⌘G; match count, `RuneCommand.scrollToHighlight`, Esc (a `focusWithin` shortcut) closes |
| Comments | select words in the preview → `popover.selection()` → Comment; stored as source offsets, kept in place while you edit; press a highlight for its `popover.highlight(id)` thread |
| Menu bar | File (⌘N new, ⇧⌘⌫ delete), Edit roles, Find, View (⌘1/2/3 modes, ⌥⌘I inspector, sort) |
| Delete | `kit.sheet` confirmation |
| Storage | `notes.json` through `RuneFiles`, window layout through `RunePrefs`; four notes on first run |

Files: `app.ts` (Model, Message, update, view), `notes.ts` (schemas and pure functions, including
`rebase`, which moves comment ranges when the text changes), `store.ts` (the two services),
`seed.ts` (the first-run notes). The headless test is
`crates/effect-rune-runner/tests/notes.rs`.

`shots/run.sh <name> [seconds]` takes a screenshot under Rune's `--script` (the scripts are the
`shots/*.json` files); it runs against a temporary data folder, so your own notes are untouched.
