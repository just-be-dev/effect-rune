//! Decoding [`Style`] onto `El` builders (docs/DESIGN.md section 4.4).

use rune::{Color, El, ScrollSpec, TextStyle};
use rune_kit::Kit;

use crate::protocol::{
    Align, ColorToken, Cursor, Elevation, Font, Justify, Radius, RadiusToken, Scroll, Size, Style,
    TextAlign, TextWrap, Weight, Wrap,
};

/// Resolves a color prop: `"#rgb"`, `"#rrggbb"`, `"#rrggbbaa"`, or a [`ColorToken`] by name
/// (`"text"`, `"muted"`, `"layer02"`, `"borderStrong"`, ...). Untyped JS may also spell a token in
/// snake_case (`"layer_02"`) or use `"background"` / `"surface"`.
pub fn resolve_color(name: &str, kit: &Kit) -> Option<Color> {
    if name.starts_with('#') {
        return rune::color::hex(name);
    }
    Some(token(name)?.paint(kit))
}

/// The token a name spells, exactly or in a lenient spelling.
fn token(name: &str) -> Option<ColorToken> {
    let parse =
        |n: &str| serde_json::from_value::<ColorToken>(serde_json::Value::String(n.into())).ok();
    parse(name).or_else(|| match name {
        "background" => Some(ColorToken::Bg),
        "surface" => Some(ColorToken::Card),
        _ => parse(&to_camel(name)),
    })
}

impl ColorToken {
    /// The Kit color. Exhaustive: a new token cannot be added without a color.
    pub fn paint(self, kit: &Kit) -> Color {
        let c = &kit.c;
        match self {
            ColorToken::Bg => c.bg_base,
            ColorToken::Card => c.layer_01,
            ColorToken::Text => c.text_base,
            ColorToken::Muted => c.text_muted,
            ColorToken::Faint => c.text_faint,
            ColorToken::Accent => c.bg_accent,
            ColorToken::Border => c.border_base,
            ColorToken::Danger => c.danger.fg,
            ColorToken::Warning => c.warning.fg,
            ColorToken::Success => c.success.fg,
            ColorToken::Page => c.page,
            ColorToken::BgBase => c.bg_base,
            ColorToken::BgDeep => c.bg_deep,
            ColorToken::Layer01 => c.layer_01,
            ColorToken::Layer02 => c.layer_02,
            ColorToken::Layer03 => c.layer_03,
            ColorToken::Layer04 => c.layer_04,
            ColorToken::BgInverse => c.bg_inverse,
            ColorToken::BgContrast => c.bg_contrast,
            ColorToken::BgAccent => c.bg_accent,
            ColorToken::TextBase => c.text_base,
            ColorToken::TextMuted => c.text_muted,
            ColorToken::TextFaint => c.text_faint,
            ColorToken::TextInverse => c.text_inverse,
            ColorToken::TextContrast => c.text_contrast,
            ColorToken::TextAccent => c.text_accent,
            ColorToken::TextStrong => c.text_strong,
            ColorToken::IconBase => c.icon_base,
            ColorToken::IconMuted => c.icon_muted,
            ColorToken::IconAccent => c.icon_accent,
            ColorToken::BorderMuted => c.border_muted,
            ColorToken::BorderBase => c.border_base,
            ColorToken::BorderStrong => c.border_strong,
            ColorToken::BorderWeak => c.border_weak,
            ColorToken::SurfaceBase => c.surface_base,
            ColorToken::SurfaceWeak => c.surface_weak,
            ColorToken::SurfaceRaised => c.surface_raised,
            ColorToken::SurfaceFloat => c.surface_float,
            ColorToken::Hover => c.hover,
            ColorToken::Pressed => c.pressed,
            ColorToken::Scrim => c.scrim,
            ColorToken::White => c.white,
            ColorToken::Black => c.black,
        }
    }
}

/// `layer_02` → `layer02`, `border_strong` → `borderStrong`.
fn to_camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut up = false;
    for ch in name.chars() {
        if ch == '_' {
            up = true;
        } else if up {
            out.push(ch.to_ascii_uppercase());
            up = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn color(name: &str, kit: &Kit) -> Option<Color> {
    let c = resolve_color(name, kit);
    if c.is_none() {
        eprintln!("effect-rune: unknown color {name:?}");
    }
    c
}

/// Applies the layout and paint props of `s` to `el`. Text props are separate
/// ([`text_font`], [`text_color`], [`apply_text`]): only text elements take them.
pub fn apply_style(mut el: El, s: &Style, kit: &Kit) -> El {
    if let Some(w) = &s.w {
        el = match w {
            Size::Points(p) => el.w(*p),
            Size::Relative(r) => match frac(r) {
                Some(1.0) => el.w_full(),
                Some(f) => el.w_frac(f),
                None => el,
            },
        };
    }
    if let Some(h) = &s.h {
        el = match h {
            Size::Points(p) => el.h(*p),
            Size::Relative(r) => match frac(r) {
                Some(1.0) => el.h_full(),
                Some(f) => el.h_frac(f),
                None => el,
            },
        };
    }
    macro_rules! num {
        ($($field:ident => $method:ident),* $(,)?) => {
            $( if let Some(v) = s.$field { el = el.$method(v); } )*
        };
    }
    num!(
        min_w => min_w, max_w => max_w, min_h => min_h, max_h => max_h, grow => grow,
        aspect => aspect_ratio,
        pad => padding, px => px, py => py, pt => pt, pr => pr, pb => pb, pl => pl,
        gap => gap, opacity => opacity, press_scale => press_scale,
    );
    if s.shrink == Some(true) {
        el = el.shrink();
    }
    if let Some(a) = s.align {
        el = match a {
            Align::Start => el.items_start(),
            Align::Center => el.items_center(),
            Align::End => el.items_end(),
            Align::Stretch => el.items_stretch(),
        };
    }
    if let Some(j) = s.justify {
        el = match j {
            Justify::Start => el.justify_start(),
            Justify::Center => el.justify_center(),
            Justify::End => el.justify_end(),
            Justify::Between => el.justify_between(),
            Justify::Around => el.justify_around(),
            Justify::Evenly => el.justify_evenly(),
        };
    }
    if s.wrap == Some(Wrap::Flag(true)) {
        el = el.flex_wrap();
    }
    if let Some(axes) = s.scroll {
        el = match axes {
            Scroll::Y => el.scroll(ScrollSpec {
                stick_bottom: s.stick_bottom == Some(true),
            }),
            Scroll::X => el.scroll_x(),
            Scroll::Xy => el.scroll_xy(),
        };
    }
    if let Some(c) = s.fill.as_deref().and_then(|n| color(n, kit)) {
        el = el.fill(c);
    }
    let radius = s.radius.as_ref().map(|r| radius_of(r, kit));
    if let Some(r) = radius {
        el = el.radius(r);
    }
    if let Some(w) = s.border {
        let c = s
            .border_color
            .as_deref()
            .and_then(|n| color(n, kit))
            .unwrap_or(kit.c.border_base);
        el = el.border(w, c);
    }
    if let Some(e) = s.shadow {
        let layers = match e {
            Elevation::Raised => &kit.elevation.raised,
            Elevation::Floating => &kit.elevation.floating,
            Elevation::Overlay => &kit.elevation.overlay,
            Elevation::Md => &kit.elevation.md,
        };
        for &layer in layers {
            el = el.box_shadow(layer);
        }
    }
    if s.clip == Some(true) {
        el = el.clip_rounded(radius.unwrap_or(0.0));
    }
    if let Some(c) = s.cursor {
        el = el.cursor(match c {
            Cursor::Default => rune::Cursor::Default,
            Cursor::Pointer => rune::Cursor::Pointer,
            Cursor::Text => rune::Cursor::Text,
            Cursor::Grab => rune::Cursor::Grab,
            Cursor::Grabbing => rune::Cursor::Grabbing,
            Cursor::NotAllowed => rune::Cursor::NotAllowed,
            Cursor::Move => rune::Cursor::Move,
        });
    }
    if let Some(l) = &s.label {
        el = el.label(l.clone());
    }
    if let Some(r) = s.role.as_deref() {
        match role(r) {
            Some(r) => el = el.role(r),
            None => eprintln!("effect-rune: unknown role {r:?}"),
        }
    }
    if let Some(h) = &s.help {
        el = el.help(h.clone());
    }
    el
}

/// A radius in points: Kit's token, or `full` (rounds the shorter side completely).
pub(crate) fn radius_of(r: &Radius, kit: &Kit) -> f32 {
    match r {
        Radius::Points(p) => *p,
        Radius::Token(t) => match t {
            RadiusToken::Xs => kit.radius.xs,
            RadiusToken::Sm => kit.radius.sm,
            RadiusToken::Md => kit.radius.md,
            RadiusToken::Lg => kit.radius.lg,
            RadiusToken::Xl => kit.radius.xl,
            RadiusToken::Full => 9999.0,
        },
    }
}

/// `El::role` takes a `&'static str`: the roles Rune's accessibility tree knows.
fn role(name: &str) -> Option<&'static str> {
    const ROLES: &[&str] = &[
        "none",
        "group",
        "region",
        "button",
        "link",
        "switch",
        "checkbox",
        "radio",
        "tab",
        "tablist",
        "tabpanel",
        "list",
        "listitem",
        "heading",
        "img",
        "status",
        "timer",
        "alert",
        "slider",
        "spinbutton",
        "textbox",
        "progressbar",
        "dialog",
        "combobox",
        "tooltip",
        "menu",
        "menuitem",
        "presentation",
        "article",
        "navigation",
        "main",
        "complementary",
        "contentinfo",
        "banner",
        "search",
        "form",
        "document",
        "log",
        "note",
        "separator",
        "toolbar",
        "table",
        "row",
        "cell",
        "columnheader",
        "rowheader",
        "grid",
        "tree",
        "treeitem",
        "option",
        "listbox",
    ];
    ROLES.iter().copied().find(|r| *r == name)
}

/// `"full"` → 1, `"40%"` → 0.4.
fn frac(r: &str) -> Option<f32> {
    if r == "full" {
        return Some(1.0);
    }
    let pct: f32 = r.strip_suffix('%')?.trim().parse().ok()?;
    Some(pct / 100.0)
}

/// The text style for a text element: the Kit type token in `font` (default `ui`), with `size`
/// and `weight` laid over.
pub(crate) fn text_font(s: &Style, kit: &Kit) -> TextStyle {
    let t = &kit.ty;
    let mut f = match s.font.unwrap_or(Font::Ui) {
        Font::Ui => t.ui,
        Font::UiMedium => t.ui_medium,
        Font::UiCompact => t.ui_compact,
        Font::Small => t.small,
        Font::SmallMedium => t.small_medium,
        Font::Body => t.body,
        Font::BodyMedium => t.body_medium,
        Font::Mono => t.mono,
    };
    if let Some(size) = s.size {
        // Keep the token's leading in proportion.
        if f.size > 0.0 && f.line_height > 0.0 {
            f.line_height *= size / f.size;
        }
        f.size = size;
    }
    if let Some(w) = s.weight {
        f.weight = match w {
            Weight::Regular => 400.0,
            Weight::Medium => 500.0,
            Weight::Semibold => 600.0,
            Weight::Bold => 700.0,
        };
    }
    f
}

pub(crate) fn text_color(s: &Style, kit: &Kit) -> Color {
    s.color
        .as_deref()
        .and_then(|n| color(n, kit))
        .unwrap_or(kit.c.text_base)
}

/// The text-only props: font, color, line limit, alignment, truncation, selection.
pub(crate) fn apply_text(mut t: El, s: &Style, kit: &Kit) -> El {
    t = t.font(text_font(s, kit)).color(text_color(s, kit));
    // Text wraps at its container's width unless told otherwise.
    t = match s.wrap {
        Some(Wrap::Flag(false) | Wrap::Text(TextWrap::None)) => t.nowrap(),
        Some(Wrap::Text(TextWrap::Anywhere)) => t.wrap_anywhere(),
        Some(Wrap::Flag(true) | Wrap::Text(TextWrap::Word)) | None => t.wrap(),
    };
    if let Some(l) = s.lines {
        t = t.max_lines(l as usize);
    }
    if let Some(a) = s.text_align {
        t = t.align(match a {
            TextAlign::Start => rune::Align::Start,
            TextAlign::Center => rune::Align::Center,
            TextAlign::End => rune::Align::End,
        });
    }
    if s.truncate == Some(true) {
        t = t.truncate();
    }
    if let Some(on) = s.selectable {
        t = t.selectable(on);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_resolve_by_token_palette_name_and_hex() {
        let k = Kit::neutral(true);
        assert_eq!(resolve_color("text", &k), Some(k.c.text_base));
        assert_eq!(resolve_color("layer02", &k), Some(k.c.layer_02));
        assert_eq!(resolve_color("layer_02", &k), Some(k.c.layer_02));
        assert_eq!(resolve_color("borderStrong", &k), Some(k.c.border_strong));
        assert!(resolve_color("#ff0000", &k).is_some());
        assert_eq!(resolve_color("nope", &k), None);
        assert_eq!(resolve_color("fg", &k), None);
        assert_eq!(resolve_color("background", &k), Some(k.c.bg_base));
    }

    #[test]
    fn every_token_resolves_by_its_wire_name() {
        let k = Kit::neutral(true);
        let all: Vec<ColorToken> = serde_json::from_str(
            &serde_json::to_string(&[
                "bg",
                "card",
                "text",
                "muted",
                "faint",
                "accent",
                "border",
                "danger",
                "warning",
                "success",
                "page",
                "bgBase",
                "layer01",
                "borderStrong",
                "textStrong",
                "scrim",
            ])
            .unwrap(),
        )
        .unwrap();
        for t in all {
            let name = serde_json::to_value(t).unwrap();
            assert_eq!(resolve_color(name.as_str().unwrap(), &k), Some(t.paint(&k)));
        }
    }

    #[test]
    fn relative_sizes() {
        assert_eq!(frac("full"), Some(1.0));
        assert_eq!(frac("40%"), Some(0.4));
        assert_eq!(frac("wide"), None);
    }
}
