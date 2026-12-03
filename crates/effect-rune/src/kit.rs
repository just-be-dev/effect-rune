//! The built-in Kit controls, registered with the same [`Registration`] API an app uses.
//!
//! | name | Rune | props | events |
//! | --- | --- | --- | --- |
//! | `kit.button` | `rune_kit::Button` | `label`, `variant`, `size`, `disabled` | `press` |
//! | `kit.toggle` | `rune_kit::Switch` | `checked`, `label`, `size`, `disabled` | `change: boolean` |
//! | `kit.slider` | `rune_kit::Slider` | `value`, `min`, `max`, `step`, `label`, `width`, `disabled` | `change: number` |
//! | `kit.textField` | `rune_kit::TextInput` (in a `Field` when labelled) | controlled `value`, `placeholder`, `label`, `error`, `width`, `secure`, `large`, `disabled`, `clearButton` | `change: string`, `submit` |
//! | `kit.textArea` | `rune_kit::TextArea` (in a `Field` when labelled) | controlled `value`, `placeholder`, `label`, `error`, `width`, `rows`, `maxRows`, `maxHeight`, `plain`, `readOnly`, `disabled`, `submitKeys` | `change: string`, `selection: TextSelection`, `submit`, `focus`, `blur`, `paste: PasteEvent`, `drop: DropEvent` |
//! | `kit.errorCard` | the error card failures show | `title`, `message` | |
//! | `kit.markdown`, `kit.mermaid`, `kit.image` | see [`crate::rich`] | | |
//! | `kit.list` | `rune_kit::List` under an optional search field | `items`, `active`, `divider`, `emptyMessage`, controlled `value` (the search text), `searchPlaceholder` | `select: number`, `change: string` |

use base64::Engine;
use rune::{El, col, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Field, Kit, List, ListItem, Slider, Switch, TextArea,
    TextInput,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Registration;
use crate::commands::{Keys, keybind};

pub const BUTTON: &str = "kit.button";
pub const TOGGLE: &str = "kit.toggle";
pub const SLIDER: &str = "kit.slider";
pub const TEXT_FIELD: &str = "kit.textField";
pub const TEXT_AREA: &str = "kit.textArea";
pub const ERROR_CARD: &str = "kit.errorCard";
pub const LIST: &str = "kit.list";

/// `ControlSize`, by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "ControlSize")]
pub enum Size {
    Mini,
    Small,
    #[default]
    Regular,
    Large,
    ExtraLarge,
}

impl From<Size> for ControlSize {
    fn from(s: Size) -> Self {
        match s {
            Size::Mini => ControlSize::Mini,
            Size::Small => ControlSize::Small,
            Size::Regular => ControlSize::Regular,
            Size::Large => ControlSize::Large,
            Size::ExtraLarge => ControlSize::ExtraLarge,
        }
    }
}

/// `ButtonVariant`, by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "ButtonVariant")]
pub enum Variant {
    #[default]
    Neutral,
    Danger,
    Warning,
    Outline,
    Contrast,
    Submit,
    Ghost,
}

impl From<Variant> for ButtonVariant {
    fn from(v: Variant) -> Self {
        match v {
            Variant::Neutral => ButtonVariant::Neutral,
            Variant::Danger => ButtonVariant::Danger,
            Variant::Warning => ButtonVariant::Warning,
            Variant::Outline => ButtonVariant::Outline,
            Variant::Contrast => ButtonVariant::Contrast,
            Variant::Submit => ButtonVariant::Submit,
            Variant::Ghost => ButtonVariant::Ghost,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ButtonProps {
    pub label: String,
    pub variant: Option<Variant>,
    pub size: Option<Size>,
    pub disabled: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ToggleProps {
    pub checked: bool,
    pub label: Option<String>,
    pub size: Option<Size>,
    pub disabled: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SliderProps {
    pub value: f32,
    pub min: Option<f32>,
    pub max: Option<f32>,
    /// 0 drags continuously.
    pub step: Option<f32>,
    pub label: Option<String>,
    pub width: Option<f32>,
    pub size: Option<Size>,
    pub disabled: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct TextFieldProps {
    /// The controlled text (docs/DESIGN.md section 4.3).
    pub value: String,
    pub placeholder: Option<String>,
    /// A visible label above the field; also its accessible name.
    pub label: Option<String>,
    /// A validation message under the field; marks it invalid.
    pub error: Option<String>,
    /// Width in points; without it the field fills its parent.
    pub width: Option<f32>,
    /// A password field: the text is masked and never read out.
    pub secure: Option<bool>,
    /// 32 points tall instead of 28.
    pub large: Option<bool>,
    pub disabled: Option<bool>,
    /// A trailing button that clears the text (a `change` to `""`).
    pub clear_button: Option<bool>,
}

/// `kit.textArea`'s props: a multi-line editor (section 4.5).
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct TextAreaProps {
    /// The controlled text (docs/DESIGN.md section 4.3).
    pub value: String,
    pub placeholder: Option<String>,
    /// A visible label above the editor; also its accessible name.
    pub label: Option<String>,
    /// A validation message under the editor; marks it invalid.
    pub error: Option<String>,
    /// Width in points; without it the editor fills its parent.
    pub width: Option<f32>,
    /// Lines tall (3 by default). With `maxRows`, the least it shrinks to.
    pub rows: Option<u32>,
    /// Grow with the text from `rows` up to this many lines, then scroll inside.
    pub max_rows: Option<u32>,
    /// Cap the height in points and scroll overflowing text.
    pub max_height: Option<f32>,
    /// No border, fill or focus outline: for an editor inside a box of its own (a composer).
    pub plain: Option<bool>,
    /// Selectable and copyable, but not editable.
    pub read_only: Option<bool>,
    pub disabled: Option<bool>,
    /// The chord(s) that send `submit`, in place of ⌘↩ (Ctrl+Enter off macOS). Plain Enter
    /// always types a newline unless it is listed here (`"enter"` for chat-style sending, with
    /// Shift+Enter still a newline).
    pub submit_keys: Option<Keys>,
}

/// A text input's selection in UTF-16 code units, as JS strings count them: `anchor` stays put
/// while `focus` moves; equal when it is a caret. `text.slice(min, max)` is the selected text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TextSelection {
    pub anchor: u32,
    pub focus: u32,
}

/// An image on the clipboard, as PNG.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PastedImage {
    /// The PNG's bytes, base64: `data:image/png;base64,${png}` shows it in `kit.image` or an
    /// `<img>`; decode it to upload it.
    pub png: String,
    /// Size in pixels.
    pub width: u32,
    pub height: u32,
}

/// What `paste` carries: a paste of something other than text. A text paste edits the text and
/// sends `change` as typing does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, TS)]
#[ts(export, optional_fields)]
pub struct PasteEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<PastedImage>,
    /// Absolute paths of copied files (Finder, Explorer).
    pub files: Vec<String>,
}

/// What `drop` carries: files dropped on the editor.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct DropEvent {
    /// Absolute paths.
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ErrorCardProps {
    pub title: String,
    /// The message, with its stack or cause below it.
    pub message: String,
}

/// One row of a `kit.list`.
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ListItemProps {
    pub label: String,
    /// Consecutive rows with the same group share a header.
    pub group: Option<String>,
    /// Shows a check at the end of the row.
    pub selected: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ListProps {
    pub items: Vec<ListItemProps>,
    /// The highlighted row; none when absent.
    pub active: Option<u32>,
    /// A hairline between rows.
    pub divider: Option<bool>,
    /// What an empty list says ("No results").
    pub empty_message: Option<String>,
    /// The search text, controlled like a text field's `value` (section 4.3). Filtering is
    /// the Model's job.
    pub value: String,
    /// Shows a search field over the rows, with this placeholder.
    pub search_placeholder: Option<String>,
}

pub fn button<S: 'static>() -> Registration<S> {
    Registration::leaf(BUTTON, |p: &ButtonProps, emit, kit| {
        Button::new(p.label.clone())
            .variant(p.variant.unwrap_or_default().into())
            .control_size(p.size.unwrap_or_default().into())
            .disabled(p.disabled.unwrap_or(false))
            .on_press_tx(move |_: &mut S, tx| emit.send_tx("press", (), tx))
            .build(kit)
    })
}

pub fn toggle<S: 'static>() -> Registration<S> {
    Registration::leaf(TOGGLE, |p: &ToggleProps, emit, kit| {
        let next = !p.checked;
        let mut s = Switch::new(p.checked)
            .control_size(p.size.unwrap_or(Size::Mini).into())
            .disabled(p.disabled.unwrap_or(false))
            .on_toggle_tx(move |_: &mut S, tx| emit.send_tx("change", next, tx));
        if let Some(label) = &p.label {
            s = s.label(label.clone());
        }
        s.build(kit)
    })
}

pub fn slider<S: 'static>() -> Registration<S> {
    Registration::leaf(SLIDER, |p: &SliderProps, emit, kit| {
        let (min, max) = (p.min.unwrap_or(0.0), p.max.unwrap_or(1.0));
        let mut s = Slider::new(emit.key().to_owned(), p.value)
            .range(min..=max.max(min))
            .step(p.step.unwrap_or(0.0))
            .control_size(p.size.unwrap_or_default().into())
            .disabled(p.disabled.unwrap_or(false))
            .on_change_tx(move |_: &mut S, v, _done, tx| emit.send_tx("change", v, tx));
        if let Some(label) = &p.label {
            s = s.label(label.clone());
        }
        if let Some(w) = p.width {
            s = s.width(w);
        }
        s.build(kit)
    })
}

pub fn text_field<S: 'static>() -> Registration<S> {
    Registration::text_input(TEXT_FIELD, |p: &TextFieldProps, field, emit, kit| {
        let access = field.access();
        let changed = field.on_change();
        let mut input = TextInput::new(field.edit())
            .width(p.width)
            .invalid(p.error.is_some())
            .disabled(p.disabled.unwrap_or(false))
            .on_edit(access)
            .on_change(changed);
        if emit.listens("submit") {
            input = input.on_submit(move |_: &mut S, tx| emit.send_tx("submit", (), tx));
        }
        if let Some(ph) = &p.placeholder {
            input = input.placeholder(ph.clone());
        }
        if p.secure == Some(true) {
            input = input.secure();
        }
        if p.large == Some(true) {
            input = input.large();
        }
        if p.clear_button == Some(true) {
            // Clearing edits the text through `on_edit`; report it like typing.
            input = input.clear_button().on_action(move |s: &mut S, tx| {
                access(s).replace_text("");
                changed(s, tx);
            });
        }
        if let Some(e) = &p.error {
            input = input.description(e.clone());
        }
        let Some(label) = &p.label else {
            return input.build(kit);
        };
        let input = input.label(label.clone()).build(kit);
        let field = Field::new().label(label.clone()).control(input).build(kit);
        match &p.error {
            None => field,
            Some(e) => col().gap(4.0).child(field).child(
                text(e.clone())
                    .font(kit.ty.small)
                    .color(kit.c.danger.fg)
                    .wrap(),
            ),
        }
    })
}

fn paths(files: &[std::path::PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|f| f.to_string_lossy().into_owned())
        .collect()
}

/// What a paste of `content` sends, when it holds more than text.
pub fn paste_event(content: &rune::ClipboardContent) -> Option<PasteEvent> {
    let image = content.image().map(|i| {
        let (width, height) = i.size();
        PastedImage {
            png: base64::engine::general_purpose::STANDARD.encode(i.png()),
            width,
            height,
        }
    });
    let files = paths(content.files());
    (image.is_some() || !files.is_empty()).then_some(PasteEvent { image, files })
}

/// A multi-line editor (Rune Kit's `TextArea`). Enter types a newline; ⌘↩ (Ctrl+Enter off
/// macOS) or `submitKeys` sends `submit`. Its text is controlled like a text field's; it also
/// reports its caret and selection (`selection`, UTF-16), focus, and image and file pastes
/// and drops. A `popover` can hang from its caret (section 4.5).
pub fn text_area<S: 'static>() -> Registration<S> {
    Registration::text_input(
        TEXT_AREA,
        |p: &TextAreaProps, field, emit: crate::Emit, kit| {
            let rows = p.rows.unwrap_or(3).max(1) as usize;
            let mut area = TextArea::new(field.edit())
                .width(p.width)
                .invalid(p.error.is_some())
                .disabled(p.disabled.unwrap_or(false))
                .read_only(p.read_only.unwrap_or(false))
                .rows(rows)
                .on_edit(field.access())
                .on_change(field.on_change());
            if emit.listens("selection") {
                area = area.on_input_selection(field.on_selection());
            }
            if let Some(max) = p.max_rows {
                area = area.auto_grow(rows, (max as usize).max(rows));
            }
            if let Some(h) = p.max_height {
                area = area.max_height(h);
            }
            if p.plain == Some(true) {
                area = area.plain();
            }
            if let Some(ph) = &p.placeholder {
                area = area.placeholder(ph.clone());
            }
            if let Some(e) = &p.error {
                area = area.description(e.clone());
            }
            // Rune submits on plain Return and breaks lines on ⇧/⌥Return; an editor breaks lines on
            // Return too, and its submit chords (⌘↩ by default) come first, in `on_input_key`.
            area = area.on_submit(field.on_newline());
            let default = Keys::One("mod+enter".into());
            match keybind(p.submit_keys.as_ref().unwrap_or(&default), None) {
                Ok(keys) => {
                    let submit = emit.clone();
                    area = area.on_key(move |_: &mut S, ev, tx| {
                        let hit = keys.matches_tx(ev, tx);
                        if hit {
                            submit.send_tx("submit", (), tx);
                        }
                        hit
                    });
                }
                Err(e) => eprintln!("effect-rune: kit.textArea submitKeys: {e}"),
            }
            if emit.listens("focus") || emit.listens("blur") {
                let focus = emit.clone();
                area = area.on_focus_change(move |_: &mut S, on, tx| {
                    focus.send_tx(if on { "focus" } else { "blur" }, (), tx)
                });
            }
            if emit.listens("paste") {
                let paste = emit.cast::<PasteEvent>();
                area =
                    area.on_input_paste(move |_: &mut S, content, tx| match paste_event(content) {
                        Some(ev) => {
                            paste.send_tx("paste", ev, tx);
                            true
                        }
                        None => false,
                    });
            }
            let el = labelled(area, p.label.as_deref(), p.error.as_deref(), kit);
            if emit.listens("drop") {
                let drop = emit.cast::<DropEvent>();
                return el.on_drop_files(move |_: &mut S, files, tx| {
                    drop.send_tx(
                        "drop",
                        DropEvent {
                            files: paths(files),
                        },
                        tx,
                    )
                });
            }
            el
        },
    )
}

/// `area` under its label, with its error below, as a labelled text field shows them.
fn labelled(area: TextArea, label: Option<&str>, error: Option<&str>, kit: &Kit) -> El {
    let Some(label) = label else {
        return area.build(kit);
    };
    let area = area.label(label).build(kit);
    let field = Field::new().label(label).control(area).build(kit);
    match error {
        None => field,
        Some(e) => col().gap(4.0).child(field).child(
            text(e.to_owned())
                .font(kit.ty.small)
                .color(kit.c.danger.fg)
                .wrap(),
        ),
    }
}

pub fn error_card<S: 'static>() -> Registration<S> {
    Registration::leaf(ERROR_CARD, |p: &ErrorCardProps, _: crate::Emit, kit| {
        crate::view::error_card(&p.title, &p.message, kit)
    })
}

/// A list of rows (Rune Kit's `List`): pressing a row sends `select` with its index. With
/// `searchPlaceholder` a search field sits above the rows; its text is controlled like a text
/// field's and each edit sends `change`. The field is a Kit `TextInput` rather than `List`'s own
/// search row, which takes no change handler. For thousands of rows, use `virtualList`.
pub fn list<S: 'static>() -> Registration<S> {
    Registration::text_input(LIST, |p: &ListProps, field, emit, kit| {
        let mut list = List::new()
            .active(p.active.map(|i| i as usize))
            .empty_message(
                p.empty_message
                    .clone()
                    .unwrap_or_else(|| "No results".into()),
            );
        if p.divider == Some(true) {
            list = list.divider();
        }
        let select = emit.listens("select");
        for (i, item) in p.items.iter().enumerate() {
            let mut row = ListItem::new(item.label.clone()).selected(item.selected == Some(true));
            if let Some(g) = &item.group {
                row = row.group(g.clone());
            }
            if select {
                let emit = emit.clone();
                row = row.on_select(move |_: &mut S, tx| {
                    emit.send_tx("select", serde_json::json!(i), tx)
                });
            }
            list = list.item(row);
        }
        let list = list.build(kit);
        let Some(ph) = &p.search_placeholder else {
            return list;
        };
        let search = TextInput::new(field.edit())
            .placeholder(ph.clone())
            .label(ph.clone())
            .leading_icon(kit.glyph.search)
            // The list's width, not Kit's 280-point default.
            .width(None)
            .on_edit(field.access())
            .on_change(field.on_change())
            .build(kit);
        col().w_full().gap(8.0).child(search).child(list)
    })
}

/// Every built-in control.
pub fn registrations<S: 'static>() -> Vec<Registration<S>> {
    vec![
        button(),
        toggle(),
        slider(),
        text_field(),
        text_area(),
        error_card(),
        list(),
        crate::rich::markdown(),
        crate::rich::mermaid(),
        crate::rich::image(),
    ]
}
