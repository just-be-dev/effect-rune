//! Text offsets across the thread: Rune's `TextEdit` counts UTF-8 bytes, JS strings count UTF-16
//! code units. Selections and insertions cross in UTF-16 so `text.slice(anchor, focus)` in TS
//! is what the field selected (docs/DESIGN.md section 4.5).

/// The UTF-16 offset of byte `byte` of `text` (clamped to the text, rounded down to a character
/// boundary).
pub fn to_utf16(text: &str, byte: usize) -> u32 {
    let mut b = byte.min(text.len());
    while !text.is_char_boundary(b) {
        b -= 1;
    }
    text[..b].chars().map(|c| c.len_utf16() as u32).sum()
}

/// The byte offset of UTF-16 offset `unit` of `text`, clamped to the text. An offset between the
/// two halves of a surrogate pair rounds down to the character's start.
pub fn to_byte(text: &str, unit: u32) -> usize {
    let mut at = 0u32;
    for (i, c) in text.char_indices() {
        let next = at + c.len_utf16() as u32;
        if next > unit {
            return i;
        }
        at = next;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_offsets_are_the_same() {
        assert_eq!(to_utf16("hello", 3), 3);
        assert_eq!(to_byte("hello", 3), 3);
        assert_eq!(to_byte("hello", 99), 5);
        assert_eq!(to_utf16("hello", 99), 5);
    }

    #[test]
    fn multi_byte_and_astral_characters() {
        // "é" is 2 bytes / 1 unit, "😀" 4 bytes / 2 units, "あ" 3 bytes / 1 unit.
        let t = "é😀あb";
        assert_eq!(to_utf16(t, 0), 0);
        assert_eq!(to_utf16(t, 2), 1);
        assert_eq!(to_utf16(t, 6), 3);
        assert_eq!(to_utf16(t, 9), 4);
        assert_eq!(to_utf16(t, t.len()), 5);
        assert_eq!(to_byte(t, 1), 2);
        assert_eq!(to_byte(t, 3), 6);
        assert_eq!(to_byte(t, 4), 9);
        assert_eq!(to_byte(t, 5), 10);
        // Inside the surrogate pair: the emoji's start.
        assert_eq!(to_byte(t, 2), 2);
        // Inside a UTF-8 sequence: the character's start.
        assert_eq!(to_utf16(t, 4), 1);
    }

    #[test]
    fn round_trips_at_every_boundary() {
        let t = "a👩‍👩‍👧b\nc😀";
        for (i, _) in t.char_indices().chain([(t.len(), ' ')]) {
            assert_eq!(to_byte(t, to_utf16(t, i)), i, "byte {i}");
        }
        assert_eq!(to_utf16(t, t.len()) as usize, t.encode_utf16().count());
    }
}
