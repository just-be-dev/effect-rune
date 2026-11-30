//! Decoding [`Style`] onto `El` builders (docs/DESIGN.md section 4.4).

use rune::{Color, El, TextStyle};
use rune_kit::Kit;

use crate::protocol::{Align, Justify, Size, Style, Weight};

/// Resolves a color prop: `"#rgb"`, `"#rrggbb"`, `"#rrggbbaa"`, a short token (`"text"`,
/// `"muted"`, `"accent"`, `"card"`, …) or any `Palette` field name (`"layer_02"`,
/// `"border_strong"`; camelCase works too).
pub fn resolve_color(name: &str, kit: &Kit) -> Option<Color> {
    if name.starts_with('#') {
        return rune::color::hex(name);
    }
    let c = &kit.c;
    let snake = to_snake(name);
    Some(match snake.as_str() {
        // Short tokens first.
        "bg" | "background" => c.bg_base,
        "card" | "surface" => c.layer_01,
        "text" => c.text_base,
        "muted" => c.text_muted,
        "faint" => c.text_faint,
        "accent" => c.bg_accent,
        "border" => c.border_base,
        "danger" => c.danger.fg,
        "warning" => c.warning.fg,
        "success" => c.success.fg,
        // Palette fields by name.
        "page" => c.page,
        "bg_base" => c.bg_base,
        "bg_deep" => c.bg_deep,
        "layer_01" => c.layer_01,
        "layer_02" => c.layer_02,
        "layer_03" => c.layer_03,
        "layer_04" => c.layer_04,
        "bg_inverse" => c.bg_inverse,
        "bg_contrast" => c.bg_contrast,
        "bg_accent" => c.bg_accent,
        "text_base" => c.text_base,
        "text_muted" => c.text_muted,
        "text_faint" => c.text_faint,
        "text_inverse" => c.text_inverse,
        "text_contrast" => c.text_contrast,
        "text_accent" => c.text_accent,
        "text_strong" => c.text_strong,
        "icon_base" => c.icon_base,
        "icon_muted" => c.icon_muted,
        "icon_accent" => c.icon_accent,
        "border_muted" => c.border_muted,
        "border_base" => c.border_base,
        "border_strong" => c.border_strong,
        "border_weak" => c.border_weak,
        "surface_base" => c.surface_base,
        "surface_weak" => c.surface_weak,
        "surface_raised" => c.surface_raised,
        "surface_float" => c.surface_float,
        "hover" => c.hover,
        "pressed" => c.pressed,
        "scrim" => c.scrim,
        "white" => c.white,
        "black" => c.black,
        _ => return None,
    })
}

fn to_snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut prev_alpha = false;
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            out.push('_');
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_digit() && prev_alpha {
            out.push('_');
            out.push(ch);
        } else {
            out.push(ch);
        }
        prev_alpha = ch.is_ascii_alphabetic();
    }
    // `layer01` → `layer_01`, but `layer_01` stays.
    out.replace("__", "_")
}

fn color(name: &str, kit: &Kit) -> Option<Color> {
    let c = resolve_color(name, kit);
    if c.is_none() {
        eprintln!("effect-rune: unknown color {name:?}");
    }
    c
}

/// Applies the layout and paint props of `s` to `el`. Text props are separate
/// ([`text_font`], [`text_color`]): only text elements take them.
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
        pad => padding, px => px, py => py, pt => pt, pr => pr, pb => pb, pl => pl,
        gap => gap, radius => radius, opacity => opacity, press_scale => press_scale,
    );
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
    if s.wrap == Some(true) {
        el = el.flex_wrap();
    }
    if let Some(c) = s.fill.as_deref().and_then(|n| color(n, kit)) {
        el = el.fill(c);
    }
    if let Some(l) = &s.label {
        el = el.label(l.clone());
    }
    el
}

/// `"full"` → 1, `"40%"` → 0.4.
fn frac(r: &str) -> Option<f32> {
    if r == "full" {
        return Some(1.0);
    }
    let pct: f32 = r.strip_suffix('%')?.trim().parse().ok()?;
    Some(pct / 100.0)
}

/// The text style for a text element: Kit's UI style with `size` and `weight` laid over.
pub(crate) fn text_font(s: &Style, kit: &Kit) -> TextStyle {
    let mut f = kit.ty.ui;
    if let Some(size) = s.size {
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
    }

    #[test]
    fn relative_sizes() {
        assert_eq!(frac("full"), Some(1.0));
        assert_eq!(frac("40%"), Some(0.4));
        assert_eq!(frac("wide"), None);
    }
}
