//! Commands: app menus and keyboard shortcuts declared in the node tree (docs/DESIGN.md
//! section 4.8).
//!
//! JS renders `h.shortcut`, `h.menu`, `h.menuItem` and `h.menuSeparator` like any element; they
//! draw nothing. A shortcut or menu item is live while it is mounted, so state decides what is
//! bound (a pane's ⌘F exists while the pane does), and a hot reload or restart replaces the menu
//! bar with whatever the new tree declares. [`EffectView`](crate::EffectView) keeps the bindings
//! in tree order and answers the window's keys with them ([`EffectView::on_key`]), and builds
//! Rune [`MenuItem`]s for the native menu bar ([`EffectView::with_menu_bar`]).
//!
//! Precedence, in Rune's key routing order:
//!
//! 1. `focusWithin` shortcuts, while focus is inside their parent: the parent's key preview, so
//!    they come before the focused field (Escape in a search pane). Outer parents first.
//! 2. The focused element: a text field keeps what it types and its own ⌘/Ctrl chords (select
//!    all, undo, clipboard, rich-text formatting).
//! 3. Window shortcuts and menu items' keys, in tree order: the window's `on_key`. Every ⌘/Ctrl
//!    chord a field does not use gets here. With nothing focused they hear keys first.

use std::str::FromStr;

use rune::{Chord, Key, KeyEvent, KeyPlatform, Keybind, Mods, Tx};
use serde::Deserialize;
use ts_rs::TS;

/// One chord ("mod+shift+f") or several alternatives.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum Keys {
    One(String),
    Many(Vec<String>),
}

impl Default for Keys {
    fn default() -> Self {
        Keys::Many(Vec::new())
    }
}

impl Keys {
    fn chords(&self) -> Result<Vec<Chord>, String> {
        let specs: &[String] = match self {
            Keys::One(s) => std::slice::from_ref(s),
            Keys::Many(v) => v,
        };
        specs
            .iter()
            .filter(|s| !s.trim().is_empty())
            .map(|s| Chord::from_str(s).map_err(|e| e.to_string()))
            .collect()
    }
}

/// Other chords on one platform, in place of `keys` there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct PlatformKeys {
    pub mac: Option<Keys>,
    pub windows: Option<Keys>,
    pub linux: Option<Keys>,
}

/// Where a shortcut listens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ShortcutScope {
    /// Anywhere in the window, while the shortcut is mounted.
    #[default]
    Window,
    /// Only while keyboard focus is inside the shortcut's parent element.
    FocusWithin,
}

/// `h.shortcut`'s props.
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ShortcutProps {
    pub keys: Keys,
    pub platforms: Option<PlatformKeys>,
    pub scope: Option<ShortcutScope>,
    pub disabled: Option<bool>,
    /// Fire again while the key auto-repeats (off by default).
    pub repeat: Option<bool>,
}

/// `h.menu`'s props: a menu in the menu bar, or a submenu inside another menu.
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct MenuProps {
    pub title: String,
    /// Put the items in the application menu (macOS: the one named after the app).
    pub app: Option<bool>,
    pub disabled: Option<bool>,
}

/// A standard item: its action, label and keys are the platform's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum MenuRole {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Minimize,
    Close,
    Quit,
    ToggleFullScreen,
}

impl MenuRole {
    /// The editing roles send their key to the focused field.
    pub fn edits(self) -> bool {
        matches!(
            self,
            MenuRole::Undo
                | MenuRole::Redo
                | MenuRole::Cut
                | MenuRole::Copy
                | MenuRole::Paste
                | MenuRole::SelectAll
        )
    }

    /// Whether macOS already has this item in its standard menus (Rune's `standard_menus` and
    /// the app menu's Quit), so declaring it adds nothing there.
    pub fn native_on_mac(self) -> bool {
        self != MenuRole::ToggleFullScreen
    }

    pub fn label(self) -> &'static str {
        match self {
            MenuRole::Undo => "Undo",
            MenuRole::Redo => "Redo",
            MenuRole::Cut => "Cut",
            MenuRole::Copy => "Copy",
            MenuRole::Paste => "Paste",
            MenuRole::SelectAll => "Select All",
            MenuRole::Minimize => "Minimize",
            MenuRole::Close => "Close Window",
            MenuRole::Quit => "Quit",
            MenuRole::ToggleFullScreen => "Toggle Full Screen",
        }
    }

    /// The role's keys: what its menu item shows and the window answers.
    pub fn keybind(self) -> Keybind {
        let spec = match self {
            MenuRole::Undo => "mod+z",
            MenuRole::Redo => {
                return Keybind::new("mod+y").on(KeyPlatform::Mac, "mod+shift+z");
            }
            MenuRole::Cut => "mod+x",
            MenuRole::Copy => "mod+c",
            MenuRole::Paste => "mod+v",
            MenuRole::SelectAll => "mod+a",
            MenuRole::Minimize => "mod+m",
            MenuRole::Close => "mod+w",
            MenuRole::Quit => "mod+q",
            MenuRole::ToggleFullScreen => {
                return Keybind::new("f11").on(KeyPlatform::Mac, "ctrl+mod+f");
            }
        };
        Keybind::new(spec)
    }

    /// Carries the role out after the current handler.
    pub fn run(self, tx: &mut Tx) {
        let mac = KeyPlatform::current() == KeyPlatform::Mac;
        let edit = |c: char, shift: bool| KeyEvent {
            key: Key::Command(c),
            mods: Mods {
                cmd: true,
                logo: mac,
                ctrl: !mac,
                shift,
                ..Mods::default()
            },
        };
        match self {
            MenuRole::Undo => tx.send_key(edit('z', false)),
            MenuRole::Redo if mac => tx.send_key(edit('z', true)),
            MenuRole::Redo => tx.send_key(edit('y', false)),
            MenuRole::Cut => tx.send_key(edit('x', false)),
            MenuRole::Copy => tx.send_key(edit('c', false)),
            MenuRole::Paste => tx.send_key(edit('v', false)),
            MenuRole::SelectAll => tx.send_key(edit('a', false)),
            MenuRole::Minimize => tx.minimize(),
            MenuRole::Close => tx.close_window(),
            MenuRole::Quit => tx.quit(),
            MenuRole::ToggleFullScreen => tx.toggle_full_screen(),
        }
    }
}

/// `h.menuItem`'s props. A role fills in the label, keys and action it leaves out.
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct MenuItemProps {
    pub label: Option<String>,
    pub keys: Option<Keys>,
    pub platforms: Option<PlatformKeys>,
    pub disabled: Option<bool>,
    pub checked: Option<bool>,
    pub role: Option<MenuRole>,
}

impl MenuItemProps {
    pub fn label(&self) -> String {
        match (&self.label, self.role) {
            (Some(l), _) => l.clone(),
            (None, Some(r)) => r.label().to_owned(),
            (None, None) => String::new(),
        }
    }
}

/// The keys `keys` and `platforms` bind, or why they don't parse.
pub fn keybind(keys: &Keys, platforms: Option<&PlatformKeys>) -> Result<Keybind, String> {
    let mut bind = Keybind::from(keys.chords()?.as_slice());
    if let Some(p) = platforms {
        for (platform, keys) in [
            (KeyPlatform::Mac, &p.mac),
            (KeyPlatform::Windows, &p.windows),
            (KeyPlatform::Linux, &p.linux),
        ] {
            if let Some(keys) = keys {
                bind = bind.on_chords(platform, &keys.chords()?);
            }
        }
    }
    Ok(bind)
}

/// One live key binding: a mounted shortcut, or a menu item with keys.
#[derive(Clone, Debug)]
pub(crate) struct Binding {
    pub node: crate::NodeId,
    pub keys: Keybind,
    /// `FocusWithin`: the parent node whose key preview hears it.
    pub scope: Option<crate::NodeId>,
    pub repeat: bool,
    pub event: &'static str,
    pub role: Option<MenuRole>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_parse_one_many_and_per_platform() {
        let one: ShortcutProps =
            serde_json::from_value(serde_json::json!({ "keys": "mod+f" })).unwrap();
        let b = keybind(&one.keys, None).unwrap();
        assert_eq!(b.spec_on(KeyPlatform::Mac), "mod+f");
        let many: ShortcutProps = serde_json::from_value(serde_json::json!({
            "keys": ["mod+r", "f5"],
            "platforms": { "windows": "ctrl+alt+r" },
            "scope": "focusWithin"
        }))
        .unwrap();
        let b = keybind(&many.keys, many.platforms.as_ref()).unwrap();
        assert_eq!(b.spec_on(KeyPlatform::Linux), "mod+r, f5");
        assert_eq!(b.spec_on(KeyPlatform::Windows), "ctrl+alt+r");
        assert_eq!(many.scope, Some(ShortcutScope::FocusWithin));
        assert!(keybind(&Keys::One("mod+nope+x".into()), None).is_err());
    }

    #[test]
    fn roles_fill_in_label_and_keys() {
        let p: MenuItemProps =
            serde_json::from_value(serde_json::json!({ "role": "selectAll" })).unwrap();
        assert_eq!(p.label(), "Select All");
        assert_eq!(MenuRole::Redo.keybind().label_on(KeyPlatform::Mac), "⇧⌘Z");
        assert_eq!(
            MenuRole::Redo.keybind().label_on(KeyPlatform::Windows),
            "Ctrl+Y"
        );
        assert!(MenuRole::Paste.edits() && !MenuRole::Quit.edits());
    }
}
