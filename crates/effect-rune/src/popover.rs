//! `h.popover` (docs/DESIGN.md section 4.5): a surface anchored to an element, or to the caret of
//! the text input inside it, drawn above the window while it is mounted. Its Effect children are
//! its content. While it listens to `key`, it takes ↑ ↓ ↩ ⇥ and Esc from the focused field under
//! its anchor (an @-mention list over a composer), before the field types them.

use rune::{Key, KeyEvent};
use rune_kit::Placement as KitPlacement;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Where the popover sits against its anchor. It flips to the other side when it does not fit,
/// and stays inside the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "PopoverPlacement")]
pub enum Placement {
    Top,
    TopStart,
    TopEnd,
    Bottom,
    #[default]
    BottomStart,
    BottomEnd,
    Left,
    LeftStart,
    LeftEnd,
    Right,
    RightStart,
    RightEnd,
}

impl From<Placement> for KitPlacement {
    fn from(p: Placement) -> Self {
        match p {
            Placement::Top => KitPlacement::Top,
            Placement::TopStart => KitPlacement::TopStart,
            Placement::TopEnd => KitPlacement::TopEnd,
            Placement::Bottom => KitPlacement::Bottom,
            Placement::BottomStart => KitPlacement::BottomStart,
            Placement::BottomEnd => KitPlacement::BottomEnd,
            Placement::Left => KitPlacement::Left,
            Placement::LeftStart => KitPlacement::LeftStart,
            Placement::LeftEnd => KitPlacement::LeftEnd,
            Placement::Right => KitPlacement::Right,
            Placement::RightStart => KitPlacement::RightStart,
            Placement::RightEnd => KitPlacement::RightEnd,
        }
    }
}

/// `h.popover`'s props.
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct PopoverProps {
    /// The Rune key of the element it hangs from (the JS `.key(..)` of an element).
    pub anchor: String,
    /// Hang from the caret line of the focused text input at or inside `anchor` instead of the
    /// element, following it as the caret moves and the text scrolls. Without a caret (the
    /// input is not focused) it hangs from the element.
    pub caret: Option<bool>,
    /// Hang from the window's text selection in read-only text (the box around its lines)
    /// instead of the element, while there is one: a "Comment" button over selected words.
    /// Pressing inside it leaves the selection (and the focus) as they are.
    pub selection: Option<bool>,
    /// Hang from highlight `highlight` (its `id`) of the `h.text` or `kit.markdown` keyed
    /// `anchor` instead of the whole element, while it is drawn: a comment's thread.
    pub highlight: Option<String>,
    pub placement: Option<Placement>,
    /// Points between the anchor and the surface (4 by default).
    pub gap: Option<f32>,
    /// Width of the surface in points; without it, its content's width.
    pub width: Option<f32>,
    /// Draw the content as is, without Kit's raised surface (fill, border, shadow).
    pub bare: Option<bool>,
}

/// The keys an open popover takes from the focused field under its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PopoverKey {
    Up,
    Down,
    Enter,
    Tab,
    Escape,
}

impl PopoverKey {
    /// The popover key `ev` is, when pressed without modifiers: ⌘↩ still submits the field
    /// under the popover, ⇧↩ still types a newline and ⇧⇥ still moves focus back.
    pub fn of(ev: &KeyEvent) -> Option<Self> {
        let m = ev.mods;
        if m.cmd || m.ctrl || m.alt || m.logo || m.shift {
            return None;
        }
        Some(match ev.key {
            Key::Up => PopoverKey::Up,
            Key::Down => PopoverKey::Down,
            Key::Enter => PopoverKey::Enter,
            Key::Tab => PopoverKey::Tab,
            Key::Escape => PopoverKey::Escape,
            _ => return None,
        })
    }
}

/// The caret anchor element's key for popover node `key`.
pub(crate) fn caret_key(key: &str) -> String {
    format!("{key}-caret")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn ev(key: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key, mods }
    }

    #[test]
    fn plain_navigation_keys_route_and_chords_do_not() {
        let none = Mods::default();
        assert_eq!(PopoverKey::of(&ev(Key::Down, none)), Some(PopoverKey::Down));
        assert_eq!(
            PopoverKey::of(&ev(Key::Escape, none)),
            Some(PopoverKey::Escape)
        );
        let cmd = Mods { cmd: true, ..none };
        assert_eq!(PopoverKey::of(&ev(Key::Enter, cmd)), None, "⌘↩ submits");
        let shift = Mods {
            shift: true,
            ..none
        };
        assert_eq!(PopoverKey::of(&ev(Key::Enter, shift)), None);
        assert_eq!(PopoverKey::of(&ev(Key::Tab, shift)), None);
        assert_eq!(PopoverKey::of(&ev(Key::Text("a".into()), none)), None);
    }

    #[test]
    fn props_decode() {
        let p: PopoverProps = serde_json::from_value(serde_json::json!({
            "anchor": "composer", "caret": true, "placement": "topStart", "gap": 6
        }))
        .unwrap();
        assert_eq!(p.anchor, "composer");
        assert_eq!(p.placement, Some(Placement::TopStart));
        assert_eq!(p.gap, Some(6.0));
    }
}
