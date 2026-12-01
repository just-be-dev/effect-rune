//! The M2 presets demo: `app.ts` renders with two app registrations defined here, a leaf
//! (`PresetPicker`, Kit's segmented control, with a typed event) and a container (`Panel`, a Kit
//! card around Effect children), next to the Kit registrations.

use effect_rune::{EffectView, Emit, Registration, Registry};
use effect_rune_js::{EffectRuntime, Script};
use rune::{App, AppSpec, Cx, El};
use rune_kit::{Card, Kit, SegmentedControl};
use serde::{Deserialize, Serialize};

/// The bundled `main.ts`.
pub const BUNDLE: &[u8] = include_bytes!(env!("PRESETS_BUNDLE"));

pub fn script() -> Script {
    Script::bytes("presets.js", BUNDLE)
}

/// `PresetPicker`'s props, as `app.ts` passes them.
#[derive(Deserialize)]
pub struct PickerProps {
    pub options: Vec<String>,
    pub selected: Option<usize>,
}

/// What `PresetPicker` sends; `app.ts` decodes it with a matching Schema.
#[derive(Serialize)]
#[serde(tag = "_tag")]
pub enum PickerEvent {
    Selected { index: usize },
}

pub fn preset_picker<S: 'static>() -> Registration<S> {
    Registration::leaf(
        "PresetPicker",
        |p: &PickerProps, emit: Emit<PickerEvent>, kit: &Kit| {
            SegmentedControl::new(&p.options, p.selected)
                .label("Preset")
                .fit()
                .on_pick(move |_: &mut S, index, tx| {
                    emit.send_tx("event", PickerEvent::Selected { index }, tx)
                })
                .build(kit)
        },
    )
}

#[derive(Deserialize)]
pub struct PanelProps {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
}

pub fn panel<S: 'static>() -> Registration<S> {
    Registration::container("Panel", |p: &PanelProps, _: Emit, kit: &Kit, children| {
        let mut card = Card::new().title(p.title.clone(), None);
        if let Some(d) = &p.description {
            card = card.description(d.clone());
        }
        children
            .into_iter()
            .fold(card, |card, c| card.child(c))
            .build(kit)
    })
}

/// Kit's registrations and this app's.
pub fn registry<S: 'static>() -> Registry<S> {
    Registry::kit().with(preset_picker()).with(panel())
}

pub struct State {
    pub fx: EffectView<State>,
    pub js: Option<EffectRuntime>,
}

impl State {
    pub fn new() -> Self {
        State {
            fx: EffectView::new(registry(), |s: &mut State| &mut s.fx),
            js: None,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

pub fn app() -> App<State> {
    let spec = AppSpec::new("Effect Rune presets", (640.0, 560.0), State::new, view);
    let app = App::new(spec);
    let handle = app.handle();
    app.init(move || {
        let mut s = State::new();
        s.js = Some(EffectRuntime::spawn(script(), handle, |s| &mut s.fx));
        s
    })
    .on_quit(|s, _| {
        if let Some(js) = s.js.take() {
            js.shutdown();
        }
    })
}
