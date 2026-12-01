//! Source maps (v3) for stack traces: `bundle.js:120:14` in an error or a `console` line becomes
//! `src/app.ts:31:9`. Only what that needs: VLQ `mappings`, `sources`, and a lookup.

use serde::Deserialize;

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default, rename = "sourceRoot")]
    source_root: Option<String>,
    mappings: String,
}

/// One generated line's segments: (generated column, source index, line, column), all 0-based,
/// sorted by generated column.
type Line = Vec<(u32, u32, u32, u32)>;

pub struct SourceMap {
    sources: Vec<String>,
    lines: Vec<Line>,
}

impl SourceMap {
    pub fn parse(json: &[u8]) -> Result<SourceMap, String> {
        let raw: Raw = serde_json::from_slice(json).map_err(|e| e.to_string())?;
        let root = raw.source_root.unwrap_or_default();
        let sources = raw
            .sources
            .into_iter()
            .map(|s| tidy(&format!("{root}{s}")))
            .collect();
        let mut lines = Vec::new();
        // Source index, line and column carry over between lines; the generated column does not.
        let (mut src, mut line, mut col) = (0i64, 0i64, 0i64);
        for text in raw.mappings.split(';') {
            let mut segs: Line = Vec::new();
            let mut gen_col = 0i64;
            for seg in text.split(',').filter(|s| !s.is_empty()) {
                let f = vlq(seg)?;
                gen_col += f[0];
                if f.len() >= 4 {
                    src += f[1];
                    line += f[2];
                    col += f[3];
                    if gen_col >= 0 && src >= 0 && line >= 0 && col >= 0 {
                        segs.push((gen_col as u32, src as u32, line as u32, col as u32));
                    }
                }
            }
            segs.sort_by_key(|s| s.0);
            lines.push(segs);
        }
        Ok(SourceMap { sources, lines })
    }

    /// The source position of generated `line` and `column`, both 1-based as QuickJS reports
    /// them; 1-based too.
    pub fn lookup(&self, line: u32, column: u32) -> Option<(&str, u32, u32)> {
        let segs = self.lines.get(line.checked_sub(1)? as usize)?;
        let col = column.saturating_sub(1);
        let i = segs.partition_point(|s| s.0 <= col);
        let &(_, src, l, c) = segs.get(i.checked_sub(1)?).or_else(|| segs.first())?;
        Some((self.sources.get(src as usize)?, l + 1, c + 1))
    }
}

/// `../../src/app.ts` from a map in `.effect-rune/` reads better as `src/app.ts`.
fn tidy(s: &str) -> String {
    let mut s = s.strip_prefix("webpack://").unwrap_or(s);
    while let Some(rest) = s.strip_prefix("../") {
        s = rest;
    }
    s.to_owned()
}

fn vlq(seg: &str) -> Result<Vec<i64>, String> {
    let mut out = Vec::with_capacity(5);
    let (mut value, mut shift) = (0i64, 0u32);
    for b in seg.bytes() {
        let d = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(format!("bad VLQ digit {:?}", b as char)),
        } as i64;
        value += (d & 31) << shift;
        if d & 32 != 0 {
            shift += 5;
            if shift > 60 {
                return Err("VLQ overflow".into());
            }
            continue;
        }
        out.push(if value & 1 == 1 {
            -(value >> 1)
        } else {
            value >> 1
        });
        value = 0;
        shift = 0;
    }
    if out.is_empty() {
        return Err("empty VLQ segment".into());
    }
    Ok(out)
}

/// Rewrites every `name:line:col` in `text` whose `name` has a map, keeping the rest.
pub fn remap<'a>(text: &str, maps: impl Fn(&str) -> Option<&'a SourceMap> + Copy) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Frames look like `at f (name:12:5)` or `at name:12:5`: find `:digits:digits` and take
    // the name back to the last space or `(`.
    while let Some((start, end, name, line, col)) = next_frame(rest) {
        out.push_str(&rest[..start]);
        match maps(name).and_then(|m| m.lookup(line, col)) {
            Some((src, l, c)) => out.push_str(&format!("{src}:{l}:{c}")),
            None => out.push_str(&rest[start..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn next_frame(s: &str) -> Option<(usize, usize, &str, u32, u32)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while let Some(off) = s[i..].find(':') {
        let colon = i + off;
        if let Some((line, after_line)) = digits(s, colon + 1)
            && bytes.get(after_line) == Some(&b':')
            && let Some((col, end)) = digits(s, after_line + 1)
        {
            let start = s[..colon]
                .rfind([' ', '(', '\n', '\t'])
                .map_or(0, |p| p + 1);
            if start < colon {
                return Some((start, end, &s[start..colon], line, col));
            }
        }
        i = colon + 1;
    }
    None
}

fn digits(s: &str, at: usize) -> Option<(u32, usize)> {
    let n = s[at..].bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    Some((s[at..at + n].parse().ok()?, at + n))
}

#[cfg(test)]
mod tests {
    use super::*;

    // `a.js` line 1 maps col 0 to src/app.ts 1:0 and col 6 to 3:2; line 2 col 2 to 10:4.
    const MAP: &str = r#"{"version":3,"sources":["../../src/app.ts"],"mappings":"AAAA,MAEE;EAQE"}"#;

    #[test]
    fn decodes_and_looks_up() {
        let m = SourceMap::parse(MAP.as_bytes()).unwrap();
        assert_eq!(m.lookup(1, 1), Some(("src/app.ts", 1, 1)));
        assert_eq!(m.lookup(1, 9), Some(("src/app.ts", 3, 3)));
        assert_eq!(m.lookup(2, 5), Some(("src/app.ts", 11, 5)));
        assert_eq!(m.lookup(9, 1), None);
    }

    #[test]
    fn remaps_frames_and_leaves_the_rest() {
        let m = SourceMap::parse(MAP.as_bytes()).unwrap();
        let text =
            "Error: boom\n    at f (/tmp/a.js:1:7)\n    at g (other.js:4:2)\n    at /tmp/a.js:2:3";
        let out = remap(text, |n| (n == "/tmp/a.js").then_some(&m));
        assert_eq!(
            out,
            "Error: boom\n    at f (src/app.ts:3:3)\n    at g (other.js:4:2)\n    at src/app.ts:11:5"
        );
        assert_eq!(remap("12:30 ok", |_| None), "12:30 ok");
    }
}
