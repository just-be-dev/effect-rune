//! [`Registration`]s: native views JS can name (`Kind::Registered`), Kit controls included.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::Arc;

use rune::El;
use rune_kit::Kit;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::events::{Emit, EventSender};
use crate::protocol::NodeId;

/// What a registration's builder gets besides its props.
pub(crate) struct NodeCx<'a> {
    pub node: NodeId,
    pub key: Arc<str>,
    pub on: Arc<[String]>,
    pub sender: Option<EventSender>,
    pub kit: &'a Kit,
}

type Build = dyn Fn(&serde_json::Value, &NodeCx<'_>, Vec<El>) -> Result<El, String>;

/// A native view JS can render by name. Built-in Kit controls and an app's own views use the
/// same API (docs/DESIGN.md section 5).
pub struct Registration<S> {
    name: String,
    container: bool,
    build: Box<Build>,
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
            build: Box::new(move |props, cx, children| {
                let p: P = decode(props)?;
                Ok(build(&p, emit(cx), cx.kit, children))
            }),
            _state: PhantomData,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the view takes Effect children.
    pub fn is_container(&self) -> bool {
        self.container
    }

    pub(crate) fn build(
        &self,
        props: &serde_json::Value,
        cx: &NodeCx<'_>,
        children: Vec<El>,
    ) -> Result<El, String> {
        (self.build)(props, cx, children)
    }
}

fn emit<E: Serialize>(cx: &NodeCx<'_>) -> Emit<E> {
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

    /// The built-in Kit controls (`kit.button`, `kit.toggle`, `kit.slider`).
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
