# Changelog

## Unreleased

- **`EffectView::set_theme`**: replaces the theme while the view runs, and the next build
  restyles every node, memoized ones included (the theme is part of each node's memo version).
  `with_theme` takes any `Fn(bool) -> Kit`, so a theme can be built from data (a closure over a
  loaded palette) rather than only a `fn`.

## 0.3.0

Protocol **v7**: the npm package and the Rust crates must both be 0.3.0.

- **Commands**: app menus and keyboard shortcuts as elements (`h.menu`, `h.menuItem`,
  `h.menuSeparator`, `h.shortcut`) with typed chords such as `"mod+shift+f"`.
- **Editor**: `h.kit.textArea` (multi-line, grows from `rows` to `maxRows`, `submitKeys`,
  `selection`, image `paste`, file `drop`), `h.popover` anchored to an element, a caret, a
  selection or a highlight, and `RuneCommand.setSelection` / `insertText`.
- **Rich text**: `h.kit.markdown`, `h.kit.mermaid`, `h.kit.image` with typed events. Markdown
  colors are typed `ColorProp`.
- **Text ranges**: `h.text.selectable()`, `highlights`, `selection` and `highlightPress`
  events, Markdown `find`, `RuneCommand.scrollToHighlight`.
- **Text wrapping**: text wraps at its container's width by default (`wrap: "word" |
  "anywhere" | "none"` or a boolean); colors are typed `ColorToken | #hex`; the runner's
  environment beats `package.json`.
- **Kit breadth**: `kit.listRow`, `kit.checkbox`, `kit.segmented`, `kit.tabs`, `kit.select`,
  `kit.sheet`, `kit.splitView`, secure `kit.textField`, typed `IconName`; new example
  `examples/app-shell`.
- **Host streams**: `HostFunctions::add_stream` / `add_stream_blocking`, `RuneHostFn.stream`,
  and `RuneSocket.lines` / `json` in the runner.

## 0.2.0

- Effect 4.2: Effect UI from core as `effect/ui`.
