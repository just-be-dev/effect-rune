//! The built-in Kit controls, registered with the same [`Registration`] API an app uses.
//!
//! | name | Rune | props | events |
//! | --- | --- | --- | --- |
//! | `kit.button` | `rune_kit::Button` | `label`, `variant`, `size`, `disabled` | `press` |
//! | `kit.toggle` | `rune_kit::Switch` | `checked`, `label`, `size`, `disabled` | `change: boolean` |
//! | `kit.slider` | `rune_kit::Slider` | `value`, `min`, `max`, `step`, `label`, `width`, `disabled` | `change: number` |

use rune_kit::{Button, ButtonVariant, ControlSize, Slider, Switch};
use serde::Deserialize;
use ts_rs::TS;

use crate::Registration;

pub const BUTTON: &str = "kit.button";
pub const TOGGLE: &str = "kit.toggle";
pub const SLIDER: &str = "kit.slider";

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

/// Every built-in control.
pub fn registrations<S: 'static>() -> Vec<Registration<S>> {
    vec![button(), toggle(), slider()]
}
