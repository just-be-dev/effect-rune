//! Text ranges in read-only text (docs/DESIGN.md section 4.9): the user's selection inside an
//! `h.text` or a `kit.markdown`, highlight ranges painted over them (find matches, the current
//! match, comment anchors), and presses on those highlights.
//!
//! Offsets cross in UTF-16 code units, as JS strings count them and as `kit.textArea`'s
//! `selection` does. An `h.text`'s offsets index its text; a `kit.markdown`'s index its `source`,
//! so a comment anchored at `source.slice(start, end)` stays put however the Markdown renders
//! (the window's width, the theme, `streaming`) and moves only when the source does.
//!
//! Rune keeps one text selection per window, which may run across several texts and Markdown
//! blocks. Each element hears the part inside it: an `h.text` its own range, a `kit.markdown`
//! the source range from the first selected character to the last (blocks between included).

use std::collections::HashMap;
use std::ops::Range;

use rune::{Color, ElementInfo, TextSelection};
use rune_kit::Kit;
use rune_kit::markdown::{Highlight, Rendered};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::utf16::{to_byte, to_utf16};

/// A highlight's color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HighlightTone {
    /// Find-in-page yellow (the default).
    #[default]
    Find,
    /// The theme's accent: a selection-like mark.
    Accent,
    /// Kit's info blue: comments.
    Info,
    Success,
    Warning,
    Danger,
}

/// A painted range of an `h.text`'s text or a `kit.markdown`'s `source`, in UTF-16 code units
/// (`text.slice(start, end)`). Paint only: it never moves text or line breaks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct TextHighlight {
    pub start: u32,
    pub end: u32,
    /// Names it: a press on it sends `highlightPress` with this id, `h.popover.anchor(key).highlight(id)`
    /// hangs from it and `RuneCommand.scrollToHighlight` scrolls to it. Unique within the element.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// `find` (yellow) by default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<HighlightTone>,
    /// The current find match: a stronger fill and a ring.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<bool>,
}

/// The user's selection inside an `h.text` or `kit.markdown` (its `selection` event), sent when
/// a drag releases, a double-click or the keyboard selects, and with no payload (`null`; JS
/// handlers get `undefined`) when it clears or leaves the element.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TextRangeSelection {
    /// Where it starts and ends in UTF-16 code units of the `h.text`'s text or the
    /// `kit.markdown`'s `source`; `start < end`. Pass them back as a [`TextHighlight`].
    pub start: u32,
    pub end: u32,
    /// What it selected here, as drawn (Markdown formatting dropped; blocks joined by `\n`).
    pub text: String,
    /// The box `[x, y, w, h]` around the texts holding it, in window points. To hang a popover
    /// from the selected words themselves, use `h.popover.selection()`.
    pub rect: [f32; 4],
    /// It was made right to left (the focus is at `start`).
    pub backward: bool,
}

/// `kit.markdown`'s `find` prop: matches of `query` in the text as drawn, painted as `find`
/// highlights with ids `find-0`, `find-1`, ….
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct MarkdownFind {
    pub query: String,
    /// Match case (default false: ASCII and Unicode case folded).
    pub case_sensitive: Option<bool>,
    /// The index of the current match, painted as `current`.
    pub current: Option<u32>,
}

/// What `kit.markdown`'s `find` matched (its `find` event), sent when the count changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FindResult {
    /// The query it answers.
    pub query: String,
    /// How many matches; their highlight ids are `find-0` … `find-{count - 1}`.
    pub count: u32,
}

/// `h.text`'s props (a layout tag that also takes these).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct TextProps {
    /// People can select and copy the text (default false). A selection may run on into other
    /// selectable texts.
    pub selectable: Option<bool>,
    pub highlights: Option<Vec<TextHighlight>>,
}

/// The highlight id of find match `i`.
pub fn find_id(i: usize) -> String {
    format!("find-{i}")
}

/// A highlight's fill and ring for `tone`.
pub fn tone_paint(tone: HighlightTone, current: bool, kit: &Kit) -> (Color, Option<(Color, f32)>) {
    let c = &kit.c;
    if tone == HighlightTone::Find {
        // rune-kit's MarkdownStyle match colors, so text and Markdown agree.
        return if current {
            let bg = if kit.dark {
                kit.alpha(c.warning.icon, 0.40)
            } else {
                rune::oklcha(0.82, 0.17, 75.0, 0.58)
            };
            let ring = if kit.dark {
                c.warning.icon
            } else {
                rune::oklch(0.66, 0.16, 70.0)
            };
            (bg, Some((ring, 1.0)))
        } else {
            let bg = if kit.dark {
                kit.alpha(c.warning.icon, 0.24)
            } else {
                rune::oklcha(0.86, 0.15, 85.0, 0.42)
            };
            (bg, None)
        };
    }
    let base = match tone {
        HighlightTone::Accent => c.icon_accent,
        HighlightTone::Info => c.info.icon,
        HighlightTone::Success => c.success.icon,
        HighlightTone::Warning => c.warning.icon,
        HighlightTone::Danger | HighlightTone::Find => c.danger.icon,
    };
    let a = if kit.dark { 0.30 } else { 0.22 };
    if current {
        (kit.alpha(base, a + 0.18), Some((base, 1.0)))
    } else {
        (kit.alpha(base, a), None)
    }
}

/// The Rune key of highlight `id` of the node keyed `node`: unique in the window, so
/// `Tx::scroll_into_view` and `Cx::window_layout` find it wherever the node draws it (a Markdown
/// block keys its own texts).
pub fn highlight_key(node: &str, id: &str) -> String {
    format!("{node}~{id}")
}

/// `h` as Rune paints it over `content` (UTF-16 offsets made bytes) in the node keyed `node`, or
/// `None` when empty.
pub fn text_highlight(
    h: &TextHighlight,
    node: &str,
    content: &str,
    kit: &Kit,
) -> Option<rune::TextHighlight> {
    let (a, b) = (to_byte(content, h.start), to_byte(content, h.end));
    let range = a.min(b)..a.max(b);
    if range.is_empty() {
        return None;
    }
    let (bg, ring) = tone_paint(h.tone.unwrap_or_default(), h.current == Some(true), kit);
    let mut out = rune::TextHighlight::new(range, bg);
    if let Some((c, w)) = ring {
        out = out.ring(c, w);
    }
    if let Some(id) = &h.id {
        out = out.key(highlight_key(node, id));
    }
    Some(out)
}

/// `h` as rune-kit's Markdown paints it over `src` (UTF-16 source offsets made bytes) in the
/// node keyed `node`.
pub fn markdown_highlight(
    h: &TextHighlight,
    node: &str,
    src: &str,
    kit: &Kit,
) -> Option<(Range<usize>, Highlight)> {
    let (a, b) = (to_byte(src, h.start), to_byte(src, h.end));
    let range = a.min(b)..a.max(b);
    if range.is_empty() {
        return None;
    }
    let current = h.current == Some(true);
    let (bg, ring) = tone_paint(h.tone.unwrap_or_default(), current, kit);
    let mut out = Highlight::new().current_match(current).bg(bg);
    if let Some((c, w)) = ring {
        out = out.ring(c, w);
    }
    if let Some(id) = &h.id {
        out = out.key(highlight_key(node, id));
    }
    Some((range, out))
}

/// The matches of `find` in Markdown `src` as highlights (ids `find-{i}`), and how many.
pub fn markdown_find(
    find: &MarkdownFind,
    node: &str,
    src: &str,
    kit: &Kit,
) -> (Vec<(Range<usize>, Highlight)>, usize) {
    if find.query.is_empty() {
        return (Vec::new(), 0);
    }
    let case = if find.case_sensitive == Some(true) {
        rune_kit::markdown::Case::Sensitive
    } else {
        rune_kit::markdown::Case::Insensitive
    };
    let matches = Rendered::new(src).find(src, &find.query, case);
    let current = find.current.map(|c| c as usize);
    let mut out = Vec::new();
    for (i, ranges) in matches.iter().enumerate() {
        let is_current = current == Some(i);
        let (bg, ring) = tone_paint(HighlightTone::Find, is_current, kit);
        for r in ranges {
            let mut h = Highlight::new()
                .current_match(is_current)
                .bg(bg)
                .key(highlight_key(node, &find_id(i)));
            if let Some((c, w)) = ring {
                h = h.ring(c, w);
            }
            out.push((r.clone(), h));
        }
    }
    (out, matches.len())
}

/// The path of the element keyed `key` that `path` (an element path) is or sits inside: its
/// segments up to and including `key`. Keys hold no `/` in effect-rune, so a segment is a key.
fn scope_in<'a>(path: &'a str, key: &str) -> Option<&'a str> {
    let mut end = 0;
    for seg in path.split('/') {
        end += seg.len();
        if seg == key {
            return Some(&path[..end]);
        }
        end += 1;
    }
    None
}

/// `path` is `scope` or inside it.
fn under(path: &str, scope: &str) -> bool {
    path == scope
        || path
            .strip_prefix(scope)
            .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('#'))
}

fn union(a: Option<[f32; 4]>, b: [f32; 4]) -> [f32; 4] {
    let Some(a) = a else { return b };
    let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).max(b[0] + b[2]),
        (a[1] + a[3]).max(b[1] + b[3]),
    );
    [x0, y0, x1 - x0, y1 - y0]
}

fn rect_of(els: &[ElementInfo], path: &str) -> Option<[f32; 4]> {
    els.iter().find(|e| e.path == path).map(|e| e.visible)
}

/// The part of `sel` inside the `h.text` keyed `key` showing `content`.
pub fn text_selection(
    sel: &TextSelection,
    key: &str,
    content: &str,
    els: &[ElementInfo],
) -> Option<TextRangeSelection> {
    let t = sel
        .texts()
        .iter()
        .find(|t| scope_in(t.path(), key).is_some_and(|s| s.len() == t.path().len()))?;
    let r = t.range();
    if r.is_empty() {
        return None;
    }
    Some(TextRangeSelection {
        start: to_utf16(content, r.start),
        end: to_utf16(content, r.end),
        text: content.get(r).unwrap_or_default().to_owned(),
        rect: rect_of(els, t.path()).unwrap_or_default(),
        backward: sel.backward(),
    })
}

/// Characters Markdown draws that are not in its visible text: the padding and bidi isolates
/// around inline code, joiners, and icon glyphs from the Private Use Area.
fn is_filler(c: char) -> bool {
    matches!(c,
        '\u{00a0}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202f}' | '\u{2060}'..='\u{2069}'
        | '\u{feff}' | '\u{e000}'..='\u{f8ff}')
}

/// For each byte offset of `drawn` (and its end), the byte offset of `vis` it shows, when
/// `drawn` is `vis` with only [`is_filler`] characters added; `None` otherwise.
fn align(drawn: &str, vis: &str) -> Option<Vec<usize>> {
    let mut map = vec![0; drawn.len() + 1];
    let mut v = vis.char_indices().peekable();
    for (i, c) in drawn.char_indices() {
        let at = v.peek().map_or(vis.len(), |&(j, _)| j);
        map[i..i + c.len_utf8()].fill(at);
        match v.peek() {
            Some(&(_, vc)) if vc == c => {
                v.next();
            }
            _ if is_filler(c) => {}
            _ => return None,
        }
    }
    if v.peek().is_some() {
        return None;
    }
    map[drawn.len()] = vis.len();
    Some(map)
}

/// The part of `sel` inside the `kit.markdown` keyed `key` drawing `src`, as a source range.
/// `els` are the window's elements ([`rune::Tx::read_elements`]), in tree order.
pub fn markdown_selection(
    sel: &TextSelection,
    key: &str,
    src: &str,
    els: &[ElementInfo],
) -> Option<TextRangeSelection> {
    let scope = sel.texts().iter().find_map(|t| scope_in(t.path(), key))?;
    let mine: Vec<_> = sel
        .texts()
        .iter()
        .filter(|t| under(t.path(), scope) && !t.range().is_empty())
        .collect();
    if mine.is_empty() {
        return None;
    }
    // Match the drawn texts to the blocks `Rendered` lists, in order, skipping drawn texts that
    // are no block (list markers) and blocks that draw no text (an image that loaded).
    let rendered = Rendered::new(src);
    let vis: Vec<&str> = rendered.texts().collect();
    let mut blocks: Vec<(&str, usize, Vec<usize>)> = Vec::new();
    let mut next = 0;
    for e in els
        .iter()
        .filter(|e| under(&e.path, scope) && e.path != scope)
    {
        let Some(text) = e.text.as_deref().filter(|t| !t.is_empty()) else {
            continue;
        };
        let found = (next..vis.len().min(next + 4)).find_map(|j| Some((j, align(text, vis[j])?)));
        if let Some((j, map)) = found {
            blocks.push((&e.path, j, map));
            next = j + 1;
        }
    }
    let (mut start, mut end, mut rect) = (usize::MAX, 0, None);
    let mut text = Vec::new();
    for t in &mine {
        if let Some(r) = rect_of(els, t.path()) {
            rect = Some(union(rect, r));
        }
        text.push(t.text().to_owned());
        let Some((_, j, map)) = blocks.iter().find(|(p, ..)| *p == t.path()) else {
            continue;
        };
        let r = t.range();
        let (a, b) = (
            map[r.start.min(map.len() - 1)],
            map[r.end.min(map.len() - 1)],
        );
        for s in rendered.source_ranges(src, *j, a..b) {
            start = start.min(s.start);
            end = end.max(s.end);
        }
    }
    if start >= end {
        return None;
    }
    Some(TextRangeSelection {
        start: to_utf16(src, start),
        end: to_utf16(src, end),
        text: text.join("\n"),
        rect: rect.unwrap_or_default(),
        backward: sel.backward(),
    })
}

/// A highlight was pressed (`highlightPress`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HighlightPress {
    /// The pressed highlight's `id` (`find-{i}` for a find match).
    pub id: String,
}

/// The id of the highlight of the node keyed `node` under window point `(x, y)`.
pub fn highlight_at(els: &[ElementInfo], node: &str, x: f32, y: f32) -> Option<String> {
    let prefix = highlight_key(node, "");
    els.iter()
        .filter(|e| e.role == "mark")
        .filter_map(|e| Some((e, e.key.as_deref()?.strip_prefix(&prefix)?)))
        .find(|(e, _)| {
            let [rx, ry, w, h] = e.visible;
            x >= rx && x < rx + w && y >= ry && y < ry + h
        })
        .map(|(_, id)| id.to_owned())
}

/// Whether `sel` differs from what the node keyed `node` last sent as `selection` (nothing at
/// first), recording it: Rune repeats a selection when the drag making it releases.
pub(crate) fn selection_changed(node: &str, sel: Option<&TextRangeSelection>) -> bool {
    thread_local! {
        static SENT: std::cell::RefCell<HashMap<String, (u32, u32)>> = Default::default();
    }
    let now = sel.map(|s| (s.start, s.end));
    SENT.with_borrow_mut(|sent| {
        if sent.get(node).copied() == now {
            return false;
        }
        // Bounded: a forgotten node at worst sends its selection again.
        if sent.len() > 4096 {
            sent.clear();
        }
        match now {
            Some(r) => sent.insert(node.to_owned(), r),
            None => sent.remove(node),
        };
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn align_skips_inline_code_padding() {
        let drawn = "Hello world and \u{2066}\u{202f}\u{202f}\u{2066}code\u{2069}\u{202f}\u{202f}\u{2069} x.";
        let vis = "Hello world and code x.";
        let map = align(drawn, vis).unwrap();
        let code = drawn.find("code").unwrap();
        assert_eq!(map[code], vis.find("code").unwrap());
        assert_eq!(map[drawn.len()], vis.len());
        assert_eq!(align("•", "one item"), None);
        assert_eq!(align("one", "one item"), None, "the whole block");
    }

    #[test]
    fn scopes_by_key_segment() {
        assert_eq!(
            scope_in("kit-root/root/md/b1", "md"),
            Some("kit-root/root/md")
        );
        assert_eq!(scope_in("kit-root/root/mdx/b1", "md"), None);
        assert_eq!(scope_in("t", "t"), Some("t"));
        assert!(under("a/md/b0", "a/md"));
        assert!(under("a/md#mark-0", "a/md"));
        assert!(!under("a/mdx/b0", "a/md"));
    }

    #[test]
    fn highlights_decode_and_convert_utf16() {
        let h: TextHighlight = serde_json::from_value(serde_json::json!({
            "start": 2, "end": 4, "id": "c1", "tone": "info", "current": true
        }))
        .unwrap();
        assert_eq!(h.tone, Some(HighlightTone::Info));
        let kit = Kit::neutral(false);
        // "😀" is two UTF-16 units and four bytes.
        let t = text_highlight(&h, "n", "😀ab", &kit).unwrap();
        assert_eq!(t.range(), 4..6);
        assert_eq!(t.key.as_deref(), Some("n~c1"));
        assert!(text_highlight(&TextHighlight::default(), "n", "ab", &kit).is_none());
        let (r, _) = markdown_highlight(&h, "n", "😀ab", &kit).unwrap();
        assert_eq!(r, 4..6);
    }

    #[test]
    fn selection_sends_only_changes() {
        let s = |start, end| TextRangeSelection {
            start,
            end,
            text: String::new(),
            rect: [0.0; 4],
            backward: false,
        };
        assert!(
            !selection_changed("sel-n", None),
            "nothing to clear at first"
        );
        assert!(selection_changed("sel-n", Some(&s(1, 3))));
        assert!(
            !selection_changed("sel-n", Some(&s(1, 3))),
            "the release repeats it"
        );
        assert!(selection_changed("sel-n", Some(&s(1, 4))));
        assert!(selection_changed("sel-n", None));
        assert!(!selection_changed("sel-n", None));
    }

    #[test]
    fn find_names_matches() {
        let kit = Kit::neutral(false);
        let src = "Find **me** and me.";
        let f = MarkdownFind {
            query: "ME".into(),
            current: Some(1),
            ..Default::default()
        };
        let (hs, n) = markdown_find(&f, "n", src, &kit);
        assert_eq!(n, 2);
        assert_eq!(hs.len(), 2);
        assert_eq!(&src[hs[0].0.clone()], "me");
        let sensitive = MarkdownFind {
            case_sensitive: Some(true),
            ..f
        };
        assert_eq!(markdown_find(&sensitive, "n", src, &kit).1, 0);
    }
}
