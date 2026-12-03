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
//! | `kit.listRow` | `rune_kit::SidebarRow` | `label`, `subtitle`, `detail`, `icon`, `badge`, `badgeTone`, `status`, `selected`, `depth`, `height` | `select`, `close` |
//! | `kit.checkbox` | `rune_kit::Checkbox` | `checked`, `label`, `description`, `indeterminate`, `icon`, `disabled` | `change: boolean` |
//! | `kit.segmented` | `rune_kit::SegmentedControl` | `options`, controlled `value`, `label`, `width`, `fit` | `change: string` |
//! | `kit.tabs` | `SegmentedControl::as_tabs` | as `kit.segmented` | `change: string` |
//! | `kit.select` | `rune_kit::Select` (listbox in the window's overlay layer) | `options`, controlled `value`, `placeholder`, `label`, `width`, `fill`, `appearance`, `invalid`, `disabled` | `change: string` |
//! | `kit.sheet` | `rune_kit::Dialog` (modal over the window) | controlled `open`, `title`, `description`, `width`, `fit`, `dismissOnOutsidePress`; children are the body | `close` |
//! | `kit.splitView` | `rune_kit::SplitView` | `sidebar`, `inspector` (`width`, `open`, `min`, `max`, `bare`), `title`, `flat`; children are `[sidebar?, main, inspector?]` | `resize: PaneChange` |

use base64::Engine;
use rune::{El, Icon, col, el, text};
use rune_kit::shell::{self, RowStatus, Sidebar, SidebarRow, SplitView, Toolbar};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Checkbox, ControlSize, Dialog, Field, Kit, List,
    ListItem, SegmentedControl, Select, SelectAppearance, Slider, Switch, TextArea, TextInput,
    glyphs,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::commands::{Keys, keybind};
use crate::local::{PaneChange, PaneProps, PaneSide};
use crate::{Ctx, Registration};

pub const BUTTON: &str = "kit.button";
pub const TOGGLE: &str = "kit.toggle";
pub const SLIDER: &str = "kit.slider";
pub const TEXT_FIELD: &str = "kit.textField";
pub const TEXT_AREA: &str = "kit.textArea";
pub const ERROR_CARD: &str = "kit.errorCard";
pub const LIST: &str = "kit.list";
pub const LIST_ROW: &str = "kit.listRow";
pub const CHECKBOX: &str = "kit.checkbox";
pub const SEGMENTED: &str = "kit.segmented";
pub const TABS: &str = "kit.tabs";
pub const SELECT: &str = "kit.select";
pub const SHEET: &str = "kit.sheet";
pub const SPLIT_VIEW: &str = "kit.splitView";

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

/// An icon from Rune Kit's glyph set, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "IconName")]
pub enum IconName {
    Check,
    CheckSmall,
    ChevronDown,
    ChevronUp,
    CaretRight,
    TriangleDown,
    TriangleRight,
    Close,
    Copy,
    Search,
    CircleX,
    Lock,
    Eye,
    EyeOff,
    Dash,
    Eyedropper,
    Mic,
    Keyboard,
    CursorText,
    ArrowRight,
    Sparkle,
    Star,
    StarFilled,
    Minus,
    Plus,
    Fit,
    Folder,
    FolderOpen,
    File,
    FileCode,
    FileText,
    FileImage,
    Sidebar,
    Inspector,
}

impl IconName {
    pub fn icon(self) -> &'static Icon {
        match self {
            IconName::Check => &glyphs::CHECK,
            IconName::CheckSmall => &glyphs::CHECK_SMALL,
            IconName::ChevronDown => &glyphs::CHEVRON_DOWN,
            IconName::ChevronUp => &glyphs::CHEVRON_UP,
            IconName::CaretRight => &glyphs::CARET_RIGHT,
            IconName::TriangleDown => &glyphs::TRIANGLE_DOWN,
            IconName::TriangleRight => &glyphs::TRIANGLE_RIGHT,
            IconName::Close => &glyphs::CLOSE,
            IconName::Copy => &glyphs::COPY,
            IconName::Search => &glyphs::SEARCH,
            IconName::CircleX => &glyphs::CIRCLE_X,
            IconName::Lock => &glyphs::LOCK,
            IconName::Eye => &glyphs::EYE,
            IconName::EyeOff => &glyphs::EYE_OFF,
            IconName::Dash => &glyphs::DASH,
            IconName::Eyedropper => &glyphs::EYEDROPPER,
            IconName::Mic => &glyphs::MIC,
            IconName::Keyboard => &glyphs::KEYBOARD,
            IconName::CursorText => &glyphs::CURSOR_TEXT,
            IconName::ArrowRight => &glyphs::ARROW_RIGHT,
            IconName::Sparkle => &glyphs::SPARKLE,
            IconName::Star => &glyphs::STAR,
            IconName::StarFilled => &glyphs::STAR_FILLED,
            IconName::Minus => &glyphs::MINUS,
            IconName::Plus => &glyphs::PLUS,
            IconName::Fit => &glyphs::FIT,
            IconName::Folder => &glyphs::FOLDER,
            IconName::FolderOpen => &glyphs::FOLDER_OPEN,
            IconName::File => &glyphs::FILE,
            IconName::FileCode => &glyphs::FILE_CODE,
            IconName::FileText => &glyphs::FILE_TEXT,
            IconName::FileImage => &glyphs::FILE_IMAGE,
            IconName::Sidebar => &shell::SIDEBAR,
            IconName::Inspector => &shell::INSPECTOR,
        }
    }
}

/// The color of a row's trailing badge (`BadgeVariant`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "BadgeTone")]
pub enum BadgeTone {
    #[default]
    Neutral,
    Accent,
    Subtle,
}

impl From<BadgeTone> for BadgeVariant {
    fn from(t: BadgeTone) -> Self {
        match t {
            BadgeTone::Neutral => BadgeVariant::Neutral,
            BadgeTone::Accent => BadgeVariant::Accent,
            BadgeTone::Subtle => BadgeVariant::Subtle,
        }
    }
}

/// What a row's status slot shows (`RowStatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "RowStatus")]
pub enum Status {
    /// A small spinner.
    Busy,
    /// A warning dot: waiting on the user.
    Attention,
    /// An accent dot: something new.
    Unread,
}

/// A row for a sidebar or any list (`SidebarRow`): leading icon, label with an optional second
/// line, then a detail, a badge and a status. A `virtualList` takes them as its rows.
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ListRowProps {
    pub label: String,
    /// A muted second line; the row grows to 45 points unless `height` says otherwise.
    pub subtitle: Option<String>,
    /// Trailing text (a time).
    pub detail: Option<String>,
    pub icon: Option<IconName>,
    /// A trailing pill (an unread count, a label).
    pub badge: Option<String>,
    pub badge_tone: Option<BadgeTone>,
    pub status: Option<Status>,
    pub selected: Option<bool>,
    /// Indents the row by this many levels.
    pub depth: Option<u8>,
    pub height: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct CheckboxProps {
    pub checked: bool,
    pub label: Option<String>,
    pub description: Option<String>,
    /// A dash instead of a check: some of what it covers is on.
    pub indeterminate: Option<bool>,
    pub icon: Option<IconName>,
    pub disabled: Option<bool>,
}

/// One choice of a `kit.segmented` or `kit.tabs`.
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SegmentOption {
    /// What `change` sends and `value` matches; unique within the control.
    pub value: String,
    pub label: String,
    pub icon: Option<IconName>,
    /// A tooltip.
    pub help: Option<String>,
    pub shortcut: Option<String>,
    /// A trailing pill (a count).
    pub badge: Option<String>,
    pub disabled: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SegmentedProps {
    pub options: Vec<SegmentOption>,
    /// The selected option's `value`, controlled; none selected when absent or unknown.
    pub value: Option<String>,
    /// The accessible name of the group.
    pub label: Option<String>,
    /// Width in points; without it the control sizes to its parent's width.
    pub width: Option<f32>,
    /// Sizes to its labels instead.
    pub fit: Option<bool>,
}

/// One choice of a `kit.select`.
#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SelectOption {
    /// What `change` sends and `value` matches.
    pub value: String,
    /// What the listbox shows (`value` when absent). Labels are unique within the control.
    pub label: Option<String>,
    /// Consecutive options with the same group share a header.
    pub group: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "SelectAppearance")]
pub enum Appearance {
    /// Borderless, 24 points tall.
    #[default]
    Inline,
    /// The 280 point field look.
    Field,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SelectProps {
    pub options: Vec<SelectOption>,
    /// The chosen option's `value`, controlled.
    pub value: Option<String>,
    /// Shown while nothing is chosen.
    pub placeholder: Option<String>,
    pub label: Option<String>,
    pub width: Option<f32>,
    /// Fills the parent's width.
    pub fill: Option<bool>,
    pub appearance: Option<Appearance>,
    pub invalid: Option<bool>,
    pub disabled: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SheetProps {
    /// Whether the sheet shows, controlled: Escape, the close button and (by default) a press
    /// outside send `close`, and the Model answers by setting `open` to false. Without a
    /// `close` handler the sheet has no close button and only its own controls dismiss it.
    pub open: bool,
    pub title: String,
    pub description: Option<String>,
    /// Maximum width in points (480 by default).
    pub width: Option<f32>,
    /// Sizes to its content (the default) instead of Kit's 368 point height.
    pub fit: Option<bool>,
    /// Whether a press outside closes it (the default).
    pub dismiss_on_outside_press: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SplitViewProps {
    /// Present: the first child is the sidebar.
    pub sidebar: Option<SplitPaneProps>,
    /// Present: the last child is the inspector.
    pub inspector: Option<SplitPaneProps>,
    /// Centered in the title band over the main pane.
    pub title: Option<String>,
    /// Leaves out the sidebar's toggle button.
    pub hide_sidebar_toggle: Option<bool>,
    /// Draws the main pane flat instead of as a rounded card.
    pub flat: Option<bool>,
    /// Points the traffic lights take at the window's leading edge (macOS).
    pub titlebar_inset: Option<f32>,
}

/// A side pane of a `kit.splitView`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SplitPaneProps {
    #[serde(flatten)]
    pub pane: PaneProps,
    /// Leaves the pane's content bare: no scrolling `Sidebar` around it (a sidebar only), for a
    /// child that scrolls itself, such as a `virtualList`.
    pub bare: Option<bool>,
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

/// A list row. Pressing it sends `select`; with a `close` handler a close button replaces the
/// status while the pointer is on the row.
pub fn list_row<S: 'static>() -> Registration<S> {
    Registration::leaf(LIST_ROW, |p: &ListRowProps, emit, kit| {
        let mut row = SidebarRow::new(p.label.clone())
            .selected(p.selected == Some(true))
            .depth(p.depth.unwrap_or(0));
        if let Some(sub) = &p.subtitle {
            row = row.subtitle(sub.clone()).height(p.height.unwrap_or(45.0));
        } else if let Some(h) = p.height {
            row = row.height(h);
        }
        if let Some(i) = p.icon {
            row = row.icon(i.icon());
        }
        if let Some(d) = &p.detail {
            row = row.detail(d.clone());
        }
        match (&p.badge, p.badge_tone) {
            (Some(b), None) => row = row.badge(b.clone()),
            (Some(b), Some(tone)) => {
                row = row.trailing(Badge::new(b.clone()).variant(tone.into()).build(kit));
            }
            _ => {}
        }
        if let Some(s) = p.status {
            row = row.status(match s {
                Status::Busy => RowStatus::Busy,
                Status::Attention => RowStatus::Attention,
                Status::Unread => RowStatus::Unread,
            });
        }
        if emit.listens("select") {
            let emit = emit.clone();
            row = row.on_select(move |_: &mut S, tx| emit.send_tx("select", (), tx));
        }
        if emit.listens("close") {
            row = row.on_close(move |_: &mut S, tx| emit.send_tx("close", (), tx));
        }
        row.build(kit)
    })
}

pub fn checkbox<S: 'static>() -> Registration<S> {
    Registration::leaf(CHECKBOX, |p: &CheckboxProps, emit, kit| {
        let next = !p.checked || p.indeterminate == Some(true);
        let mut c = Checkbox::new(p.checked)
            .indeterminate(p.indeterminate == Some(true))
            .disabled(p.disabled == Some(true))
            .on_toggle_tx(move |_: &mut S, tx| emit.send_tx("change", next, tx));
        if let Some(l) = &p.label {
            c = c.label(l.clone());
        }
        if let Some(d) = &p.description {
            c = c.description(d.clone());
        }
        if let Some(i) = p.icon {
            c = c.icon(i.icon());
        }
        c.build(kit)
    })
}

fn segments<S: 'static>(
    p: &SegmentedProps,
    emit: crate::Emit<String>,
    kit: &rune_kit::Kit,
    tabs: bool,
) -> rune::El {
    let labels: Vec<&str> = p.options.iter().map(|o| o.label.as_str()).collect();
    let selected = p
        .value
        .as_ref()
        .and_then(|v| p.options.iter().position(|o| &o.value == v));
    let mut c = SegmentedControl::new(&labels, selected);
    if tabs {
        c = c.as_tabs();
    }
    for (i, o) in p.options.iter().enumerate() {
        if let Some(icon) = o.icon {
            c = c.icon(i, icon.icon());
        }
        if let Some(h) = &o.help {
            c = c.help(i, h.clone());
        }
        if let Some(k) = &o.shortcut {
            c = c.shortcut(i, k.clone());
        }
        if let Some(b) = &o.badge {
            c = c.trailing(i, Badge::new(b.clone()).build(kit));
        }
        if o.disabled == Some(true) {
            c = c.segment_state(i, rune_kit::State::Disabled);
        }
    }
    if let Some(l) = &p.label {
        c = c.label(l.clone());
    }
    if p.fit == Some(true) {
        c = c.fit();
    } else if p.width.is_some() {
        c = c.width(p.width);
    }
    let values: Vec<String> = p.options.iter().map(|o| o.value.clone()).collect();
    c.on_pick(move |_: &mut S, i, tx| {
        if let Some(v) = values.get(i) {
            emit.send_tx("change", v.clone(), tx);
        }
    })
    .build(kit)
}

/// A segmented control: one option selected, by `value`.
pub fn segmented<S: 'static>() -> Registration<S> {
    Registration::leaf(SEGMENTED, |p: &SegmentedProps, emit, kit| {
        segments::<S>(p, emit, kit, false)
    })
}

/// The same control drawn as a tab strip (`role="tablist"`); the panel is the app's.
pub fn tabs<S: 'static>() -> Registration<S> {
    Registration::leaf(TABS, |p: &SegmentedProps, emit, kit| {
        segments::<S>(p, emit, kit, true)
    })
}

/// A select. Whether its listbox is open is the Rust side's (a press, Escape or an outside press
/// change it, and none of them need JS); the chosen `value` is JS's, controlled like a text
/// field's. Options are identified by their label, so labels are unique.
pub fn select<S: 'static>() -> Registration<S> {
    Registration::stateful(
        SELECT,
        false,
        true,
        |p: &SelectProps, cx: Ctx<'_, S, String>| {
            let label = |o: &SelectOption| o.label.clone().unwrap_or_else(|| o.value.clone());
            let mut select = if p.options.iter().any(|o| o.group.is_some()) {
                let pairs: Vec<(&str, String)> = p
                    .options
                    .iter()
                    .map(|o| (o.group.as_deref().unwrap_or(""), label(o)))
                    .collect();
                let pairs: Vec<(&str, &str)> =
                    pairs.iter().map(|(g, l)| (*g, l.as_str())).collect();
                Select::grouped(cx.emit.key().to_owned(), &pairs)
            } else {
                let labels: Vec<String> = p.options.iter().map(label).collect();
                Select::new(cx.emit.key().to_owned(), &labels)
            };
            let current = p
                .value
                .as_ref()
                .and_then(|v| p.options.iter().find(|o| &o.value == v))
                .map(label);
            let close = cx.state.set_open(false);
            let by_label: Vec<(String, String)> = p
                .options
                .iter()
                .map(|o| (label(o), o.value.clone()))
                .collect();
            let emit = cx.emit.clone();
            let close_on_choose = close.clone();
            select = select
                .current(current.as_deref())
                .open(cx.state.is_open())
                .appearance(match p.appearance.unwrap_or_default() {
                    Appearance::Inline => SelectAppearance::Inline,
                    Appearance::Field => SelectAppearance::Field,
                })
                .invalid(p.invalid == Some(true))
                .disabled(p.disabled == Some(true))
                .on_toggle(cx.state.toggle())
                .on_close(close)
                .on_choose(move |s: &mut S, chosen, tx| {
                    close_on_choose(s);
                    if let Some((_, v)) = by_label.iter().find(|(l, _)| l == chosen) {
                        emit.send_tx("change", v.clone(), tx);
                    }
                });
            if let Some(ph) = &p.placeholder {
                select = select.placeholder(ph.clone());
            }
            if let Some(l) = &p.label {
                select = select.label(l.clone());
            }
            if p.fill == Some(true) {
                select = select.fill();
            } else if let Some(w) = p.width {
                select = select.width(w);
            }
            select.build(cx.kit, cx.layer)
        },
    )
}

/// A modal sheet over the window (Rune Kit's `Dialog`): its children are the body. Its focus
/// trap, Escape and background inertness are Rune's.
pub fn sheet<S: 'static>() -> Registration<S> {
    Registration::stateful(SHEET, true, true, |p: &SheetProps, cx: Ctx<'_, S, ()>| {
        let mut dialog = Dialog::new(cx.emit.key().to_owned(), p.title.clone())
            .open(p.open)
            .width(p.width.unwrap_or(480.0))
            .click_outside(p.dismiss_on_outside_press != Some(false))
            .child(col().w_full().padding(16.0).gap(12.0).children(cx.children));
        if p.fit != Some(false) {
            dialog = dialog.fit();
        }
        if let Some(d) = &p.description {
            dialog = dialog.description(d.clone());
        }
        if cx.emit.listens("close") {
            let emit = cx.emit.clone();
            dialog = dialog.on_close(move |_: &mut S| {
                emit.send_as("close", ());
            });
        }
        dialog.build(cx.kit, cx.layer);
        el()
    })
}

/// Sidebar, main pane and inspector (Rune Kit's `SplitView`): panes resize from their inner edge,
/// collapse below half their minimum and toggle with the title band's button. Rune owns their
/// widths between commits; `resize` reports each settled change so the Model can keep it (set
/// it back as the pane's `width` and `open`). A `width` or `open` the Model changes applies.
pub fn split_view<S: 'static>() -> Registration<S> {
    Registration::stateful(
        SPLIT_VIEW,
        true,
        false,
        |p: &SplitViewProps, cx: Ctx<'_, S, PaneChange>| {
            let mut kids = std::collections::VecDeque::from(cx.children);
            let sidebar = p.sidebar.and_then(|_| kids.pop_front());
            let inspector = p.inspector.and_then(|_| kids.pop_back());
            let main = kids.pop_front().unwrap_or_else(el);
            let mut view = SplitView::new(main);
            let panes = [
                (PaneSide::Sidebar, p.sidebar, sidebar),
                (PaneSide::Inspector, p.inspector, inspector),
            ];
            for (side, props, content) in panes {
                let (Some(props), Some(content), Some(state)) =
                    (props, content, cx.state.pane(side))
                else {
                    continue;
                };
                let content = if side == PaneSide::Sidebar && props.bare != Some(true) {
                    Sidebar::new().child(content).build(cx.kit)
                } else {
                    content
                };
                let access = cx.state.pane_access(side);
                view = match side {
                    PaneSide::Sidebar => view.sidebar(&state, access, content),
                    PaneSide::Inspector => view.inspector(&state, access, content),
                };
                cx.state.report_pane(side, &cx.emit);
            }
            if p.sidebar.is_none() || p.hide_sidebar_toggle == Some(true) {
                view = view.hide_sidebar_toggle();
            }
            if p.flat == Some(true) {
                view = view.flat_main(true);
            }
            if let Some(i) = p.titlebar_inset {
                view = view.titlebar_inset(i);
            }
            if let Some(t) = &p.title {
                view = view.toolbar(Toolbar::new().title(t.clone()));
            }
            view.build(cx.kit)
        },
    )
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
        list_row(),
        checkbox(),
        segmented(),
        tabs(),
        select(),
        sheet(),
        split_view(),
    ]
}
