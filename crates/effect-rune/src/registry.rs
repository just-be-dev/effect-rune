//! [`Registration`]s: native views JS can name (`Kind::Registered`), Kit controls included.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::Arc;

use rune::{El, TextEdit, Tx};
use rune_kit::Kit;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::EffectView;
use crate::events::{Emit, EventSender};
use crate::protocol::NodeId;

/// What a registration's builder gets besides its props.
pub(crate) struct NodeCx<'a, S> {
    pub node: NodeId,
    pub key: Arc<str>,
    pub on: Arc<[String]>,
    pub sender: Option<EventSender>,
    pub kit: &'a Kit,
    /// The node's text, for input registrations.
    pub edit: Option<&'a TextEdit>,
    pub lens: fn(&mut S) -> &mut EffectView<S>,
}

type Build<S> = dyn Fn(&serde_json::Value, &NodeCx<'_, S>, Vec<El>) -> Result<El, String>;

/// A text input registration's handle on its node's text (docs/DESIGN.md section 4.3).
///
/// The `TextEdit` lives in the [`EffectView`], so typing never waits for JS. Bind the field with
/// [`access`](Self::access) (`TextInput::on_edit`) and report edits with
/// [`on_change`](Self::on_change) (`TextInput::on_change`): each edit bumps the node's input
/// revision and sends `change` with the text. A commit only overwrites the text when it answers
/// the latest revision, so a late reply never undoes newer typing.
pub struct TextState<'a, S> {
    edit: &'a TextEdit,
    node: NodeId,
    lens: fn(&mut S) -> &mut EffectView<S>,
}

impl<'a, S: 'static> TextState<'a, S> {
    /// The text and selection to build the field from.
    pub fn edit(&self) -> &'a TextEdit {
        self.edit
    }

    /// Where Rune reads and writes the field's `TextEdit` (`on_edit`).
    pub fn access(&self) -> impl for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static {
        let (lens, node) = (self.lens, self.node);
        rune::edit_access(move |s: &mut S| lens(s).edit_mut(node))
    }

    /// The handler for "the text changed" (`on_change`): bumps the revision and sends
    /// `change` with the text, when JS listens.
    pub fn on_change(&self) -> impl Fn(&mut S, &mut Tx) + Copy + 'static {
        let (lens, node) = (self.lens, self.node);
        move |s: &mut S, tx: &mut Tx| lens(s).text_changed(node, tx)
    }

    /// Types a line break at the caret, as an edit JS hears (`change`, `selection`): a
    /// multi-line editor's `on_submit`, which Rune calls for plain Return in a paragraph.
    pub fn on_newline(&self) -> impl Fn(&mut S, &mut Tx) + Copy + 'static {
        let (lens, node) = (self.lens, self.node);
        move |s: &mut S, tx: &mut Tx| {
            let view = lens(s);
            view.edit_mut(node).insert("\n");
            view.text_changed(node, tx);
            view.selection_changed(node, tx);
        }
    }

    /// The handler for "the caret or selection moved" (`on_input_selection`): sends
    /// `selection` with UTF-16 offsets, when JS listens and it changed since the last one.
    pub fn on_selection(&self) -> impl Fn(&mut S, &mut Tx) + Copy + 'static {
        let (lens, node) = (self.lens, self.node);
        move |s: &mut S, tx: &mut Tx| lens(s).selection_changed(node, tx)
    }
}

/// A native view JS can render by name. Built-in Kit controls and an app's own views use the
/// same API (docs/DESIGN.md section 5).
pub struct Registration<S> {
    name: String,
    container: bool,
    input: bool,
    media: bool,
    build: Box<Build<S>>,
    _state: PhantomData<fn(&mut S)>,
}

impl<S: 'static> Registration<S> {
    /// A view without Effect children. `build` gets the decoded props, an [`Emit`] for its
    /// events and the window's `Kit`.
    pub fn leaf<P, E>(
        name: impl Into<String>,
        build: impl Fn(&P, Emit<E>, &Kit) -> El + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        E: Serialize + 'static,
    {
        Registration {
            name: name.into(),
            container: false,
            input: false,
            media: false,
            build: Box::new(move |props, cx, _children| {
                let p: P = decode(props)?;
                Ok(build(&p, emit(cx), cx.kit))
            }),
            _state: PhantomData,
        }
    }

    /// A view that lays out Effect children, which it gets already built.
    pub fn container<P, E>(
        name: impl Into<String>,
        build: impl Fn(&P, Emit<E>, &Kit, Vec<El>) -> El + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        E: Serialize + 'static,
    {
        Registration {
            name: name.into(),
            container: true,
            input: false,
            media: false,
            build: Box::new(move |props, cx, children| {
                let p: P = decode(props)?;
                Ok(build(&p, emit(cx), cx.kit, children))
            }),
            _state: PhantomData,
        }
    }

    /// A text input: a leaf whose props carry a controlled `value: string`. The view keeps the
    /// node's `TextEdit` and reconciles it with `value` by input revision (section 4.3);
    /// `build` gets a [`TextState`] to bind the field to it.
    pub fn text_input<P, E>(
        name: impl Into<String>,
        build: impl Fn(&P, TextState<'_, S>, Emit<E>, &Kit) -> El + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        E: Serialize + 'static,
    {
        Registration {
            name: name.into(),
            container: false,
            input: true,
            media: false,
            build: Box::new(move |props, cx, _children| {
                let p: P = decode(props)?;
                let empty = TextEdit::default();
                let state = TextState {
                    edit: cx.edit.unwrap_or(&empty),
                    node: cx.node,
                    lens: cx.lens,
                };
                // `empty` only stands in before the first apply; the edit the field builds from
                // is cloned by the builder, so the borrow ends here.
                let el = build(&p, state, emit(cx), cx.kit);
                Ok(el)
            }),
            _state: PhantomData,
        }
    }

    /// Builds again when an image from [`crate::media`] lands (decoded, failed or fetched): for
    /// a view that shows images from `media::resolve` (`kit.image`, `kit.markdown`). Without
    /// it, a memoized ancestor keeps the view as it was when the image was still pending.
    pub fn media(mut self) -> Self {
        self.media = true;
        self
    }

    /// Whether the view shows images from [`crate::media`].
    pub fn is_media(&self) -> bool {
        self.media
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the view takes Effect children.
    pub fn is_container(&self) -> bool {
        self.container
    }

    /// Whether the view is a text input with a controlled `value`.
    pub fn is_input(&self) -> bool {
        self.input
    }

    pub(crate) fn build(
        &self,
        props: &serde_json::Value,
        cx: &NodeCx<'_, S>,
        children: Vec<El>,
    ) -> Result<El, String> {
        (self.build)(props, cx, children)
    }
}

fn emit<E: Serialize, S>(cx: &NodeCx<'_, S>) -> Emit<E> {
    Emit::new(cx.node, cx.key.clone(), cx.on.clone(), cx.sender.clone())
}

/// Decodes props, reading a missing (`null`) props value as `{}` and an empty object as `()`.
fn decode<P: DeserializeOwned>(props: &serde_json::Value) -> Result<P, String> {
    match serde_json::from_value::<P>(props.clone()) {
        Ok(p) => Ok(p),
        Err(first) => {
            let fallback = match props {
                serde_json::Value::Null => serde_json::Value::Object(Default::default()),
                serde_json::Value::Object(m) if m.is_empty() => serde_json::Value::Null,
                _ => return Err(first.to_string()),
            };
            serde_json::from_value(fallback).map_err(|_| first.to_string())
        }
    }
}

/// The views an [`EffectView`](crate::EffectView) can build by name.
pub struct Registry<S> {
    views: HashMap<String, Registration<S>>,
}

impl<S: 'static> Default for Registry<S> {
    fn default() -> Self {
        Registry {
            views: HashMap::new(),
        }
    }
}

impl<S: 'static> Registry<S> {
    /// An empty registry: layout tags and text only.
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in Kit controls (`kit.button`, `kit.toggle`, `kit.slider`, `kit.textField`,
    /// `kit.errorCard`, `kit.list`) and rich text (`kit.markdown`, `kit.mermaid`, `kit.image`).
    pub fn kit() -> Self {
        crate::kit::registrations()
            .into_iter()
            .fold(Self::new(), Self::with)
    }

    /// Adds `r`, replacing a registration of the same name.
    pub fn with(mut self, r: Registration<S>) -> Self {
        self.views.insert(r.name.clone(), r);
        self
    }

    pub fn get(&self, name: &str) -> Option<&Registration<S>> {
        self.views.get(name)
    }
}
