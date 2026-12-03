//! Rich text: `kit.markdown`, `kit.mermaid` and `kit.image` (docs/DESIGN.md section 4.5), on
//! Rune Kit's `Markdown`, its Mermaid renderer and Rune's image cache.
//!
//! | name | Rune | props | events |
//! | --- | --- | --- | --- |
//! | `kit.markdown` | `rune_kit::Markdown` | `source`, `size`, `color`, `mutedColor`, `linkColor`, `headingColor`, `selectable`, `copySource`, `wrapCode`, `copyButton`, `highlight`, `streaming`, `hardBreaks`, `autolink`, `proseWidth`, `imageBase` | `link: LinkEvent`, `copy: CopyEvent`, `imageError: ImageErrorEvent` |
//! | `kit.mermaid` | `rune_kit::mermaid::try_render` | `source`, `maxWidth`, `showSource` | `error: MermaidErrorEvent` |
//! | `kit.image` | `El::pixels` from [`crate::media`] | `src`, `alt`, `width`, `height`, `fit` | `load: ImageLoadEvent`, `error: ImageErrorEvent` |
//!
//! Failures never take the view down: a bad diagram shows its message and source, a missing
//! image its alt text (or the reason), each reported once per node and value as an event.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::rc::Rc;

use rune::{El, SurfaceFit, TextStyle, Tx, col, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, Markdown, MarkdownStyle};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::media::{self, Resolved};
use crate::ranges::{
    FindResult, HighlightPress, MarkdownFind, TextHighlight, highlight_at, markdown_find,
    markdown_highlight, markdown_selection, selection_changed,
};
use crate::style::resolve_color;
use crate::{Emit, Registration};

pub const MARKDOWN: &str = "kit.markdown";
pub const MERMAID: &str = "kit.mermaid";
pub const IMAGE: &str = "kit.image";

/// The type scale `kit.markdown` sets its text in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TextSize {
    /// Body 13pt: sidebars, chat bubbles, dense rows.
    Small,
    /// Body at Kit's `body` size (15pt): documents.
    #[default]
    Regular,
    /// Body 17pt: reading views.
    Large,
}

impl TextSize {
    fn scale(self, kit: &Kit) -> f32 {
        let body = kit.ty.body.size.max(1.0);
        match self {
            TextSize::Small => 13.0 / body,
            TextSize::Regular => 1.0,
            TextSize::Large => 17.0 / body,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct MarkdownProps {
    /// The Markdown (CommonMark with GFM tables, task lists, strikethrough, ```` ```mermaid ````
    /// and ```` ```diff ```` fences).
    pub source: String,
    /// The type scale (`regular` by default).
    pub size: Option<TextSize>,
    /// Body text color: a color token (`"text"`, `"muted"`, a Palette field) or `#hex`.
    #[ts(as = "Option<crate::protocol::ColorProp>")]
    pub color: Option<String>,
    /// Secondary text (level 4+ headings, quote text) color.
    #[ts(as = "Option<crate::protocol::ColorProp>")]
    pub muted_color: Option<String>,
    /// Link color (its underline follows at 40%).
    #[ts(as = "Option<crate::protocol::ColorProp>")]
    pub link_color: Option<String>,
    /// Heading color, all levels.
    #[ts(as = "Option<crate::protocol::ColorProp>")]
    pub heading_color: Option<String>,
    /// People can select and copy the text, as one selection across blocks (default true).
    pub selectable: Option<bool>,
    /// Copying a selection of whole blocks copies their Markdown source (default false).
    pub copy_source: Option<bool>,
    /// Code blocks wrap long lines (default true); false scrolls them sideways.
    pub wrap_code: Option<bool>,
    /// A copy button on each code block (default true).
    pub copy_button: Option<bool>,
    /// Syntax-colour fenced code (default true): rust, js, ts, tsx, json, python, go, swift,
    /// sh, sql, html, css and yaml.
    pub highlight: Option<bool>,
    /// The source is still arriving (an LLM reply): an unclosed table row or diagram waits for
    /// its line instead of flashing.
    pub streaming: Option<bool>,
    /// Single newlines break lines (chat input) instead of joining them (default false).
    pub hard_breaks: Option<bool>,
    /// Bare URLs in the text become links (default true).
    pub autolink: Option<bool>,
    /// Caps the text column's width in points (images and tables keep the full width).
    pub prose_width: Option<f32>,
    /// Where relative image sources resolve: a directory or a URL prefix.
    pub image_base: Option<String>,
    /// Ranges of `source` to paint (comment anchors), in UTF-16 code units. A highlight inside
    /// Markdown syntax (`**`, a link's URL) paints only the text it draws.
    pub highlights: Option<Vec<TextHighlight>>,
    /// Find in page: paints the matches of `find.query` in the text as drawn, and sends `find`
    /// with their count.
    pub find: Option<MarkdownFind>,
}

/// A link was clicked (or pressed with Enter/Space while focused). Routing is the app's: open
/// it with the `Url` service, or navigate.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
#[ts(export, optional_fields)]
pub struct LinkEvent {
    /// The destination as written in the source.
    pub href: String,
    /// The link's words, when the source has them (`[words](href)`; a bare URL has none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A code block's copy button copied its code (the clipboard already has it).
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
#[ts(export, optional_fields)]
pub struct CopyEvent {
    pub text: String,
    /// The fence's language, if it names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// An image (`kit.image`, or `![alt](src)` in Markdown) will not show.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImageErrorEvent {
    pub src: String,
    pub message: String,
    /// The file or URL is not there (a missing path, HTTP 404), rather than unreadable.
    pub not_found: bool,
}

/// A `kit.image` decoded; its size in pixels (an SVG's in points).
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct ImageLoadEvent {
    pub src: String,
    pub width: f32,
    pub height: f32,
}

/// What kind of failure a `kit.mermaid` hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum MermaidErrorKind {
    /// Nothing to draw: whitespace, comments, front matter.
    Empty,
    /// The header names a diagram type Rune does not draw (`kanban`, a typo).
    Unsupported,
    /// No line of the diagram read; `line` points at the first that did not.
    Syntax,
    /// Too many items, too deep, or too tangled to lay out.
    TooLarge,
    /// The renderer failed.
    Internal,
}

/// A `kit.mermaid` source does not draw; the view shows `message` and the source instead.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
#[ts(export, optional_fields)]
pub struct MermaidErrorEvent {
    pub kind: MermaidErrorKind,
    pub message: String,
    /// 1-based line of the first statement that did not read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct MermaidProps {
    /// The diagram (`flowchart LR …`, `sequenceDiagram …`; no fence).
    pub source: String,
    /// The widest the card lays out to, in points (680 by default).
    pub max_width: Option<f32>,
    /// On an error, show the source under the message (default true).
    pub show_source: Option<bool>,
}

/// How `kit.image` fills a box given both `width` and `height`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ImageFit {
    /// The whole image, letterboxed (CSS `object-fit: contain`).
    #[default]
    Contain,
    /// Fills the box, cropping what overflows (CSS `cover`).
    Cover,
    /// Stretches to the box (CSS `fill`).
    Fill,
}

#[derive(Clone, Debug, Default, Deserialize, TS)]
#[serde(default, rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ImageProps {
    /// A path, `file:` URL, `http(s):` URL or `data:` URL. TS's `kit.image` builder turns bytes
    /// into a `data:` URL.
    pub src: String,
    /// What the image shows, for screen readers and in place of a picture that fails.
    pub alt: Option<String>,
    /// Width in points. Alone, the height follows the image's aspect ratio.
    pub width: Option<f32>,
    /// Height in points. Alone, the width follows the image's aspect ratio.
    pub height: Option<f32>,
    /// With both `width` and `height` (default `contain`).
    pub fit: Option<ImageFit>,
}

type Ev = serde_json::Value;

fn json<T: Serialize>(v: T) -> Ev {
    serde_json::to_value(v).unwrap_or(Ev::Null)
}

fn hash<T: std::hash::Hash>(v: T) -> u64 {
    BuildHasherDefault::<DefaultHasher>::default().hash_one(v)
}

fn color(name: &Option<String>, kit: &Kit) -> Option<rune::Color> {
    let name = name.as_deref()?;
    let c = resolve_color(name, kit);
    if c.is_none() {
        eprintln!("effect-rune: unknown color {name:?}");
    }
    c
}

/// `src` against `base`: relative sources (no scheme, not absolute) join it.
fn based(src: &str, base: Option<&str>) -> String {
    let Some(base) = base.filter(|b| !b.is_empty()) else {
        return src.to_owned();
    };
    let has_scheme = src.split_once(':').is_some_and(|(s, _)| {
        s.len() > 1
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    if has_scheme || src.starts_with('/') || src.starts_with('\\') {
        return src.to_owned();
    }
    let sep = if base.ends_with('/') || base.ends_with('\\') {
        ""
    } else {
        "/"
    };
    format!("{base}{sep}{}", src.trim_start_matches("./"))
}

/// The words of the first link to `href` in `src`, as drawn (formatting dropped).
pub fn link_text(src: &str, href: &str) -> Option<String> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    let mut words: Option<String> = None;
    for ev in Parser::new_ext(src, opts) {
        match (&mut words, ev) {
            (None, Event::Start(Tag::Link { dest_url, .. })) if &*dest_url == href => {
                words = Some(String::new());
            }
            (Some(w), Event::Text(t) | Event::Code(t)) => w.push_str(&t),
            (Some(w), Event::SoftBreak | Event::HardBreak) => w.push(' '),
            (Some(w), Event::End(TagEnd::Link)) => {
                let w = w.trim();
                return (!w.is_empty()).then(|| w.to_owned());
            }
            _ => {}
        }
    }
    None
}

/// `MarkdownStyle::from_kit`'s sizes times `scale`.
fn scaled(style: MarkdownStyle, kit: &Kit, scale: f32) -> MarkdownStyle {
    if (scale - 1.0).abs() < f32::EPSILON {
        return style;
    }
    let body = TextStyle {
        size: kit.ty.body.size * scale,
        line_height: 22.4 * scale,
        ..kit.ty.body
    };
    let heading = |size: f32, lh: f32| TextStyle {
        size: size * scale,
        weight: 600.0,
        line_height: lh * scale,
        ..body
    };
    style
        .body_font(body)
        .heading_font(1, heading(17.0, 24.0))
        .heading_font(2, heading(15.0, 24.0))
        .heading_font(3, heading(13.0, 20.0))
        .code_block_font(TextStyle {
            size: 13.0 * scale,
            line_height: 20.0 * scale,
            ..kit.ty.mono
        })
}

fn markdown_style(p: &MarkdownProps, kit: &Kit) -> MarkdownStyle {
    let mut s = scaled(
        MarkdownStyle::from_kit(kit),
        kit,
        p.size.unwrap_or_default().scale(kit),
    );
    if let Some(c) = color(&p.color, kit) {
        s = s.text(c);
    }
    if let Some(c) = color(&p.muted_color, kit) {
        s = s.muted(c);
    }
    if let Some(c) = color(&p.link_color, kit) {
        s = s.link(c).link_underline(kit.alpha(c, 0.4));
    }
    if let Some(c) = color(&p.heading_color, kit) {
        s = s.heading_color(c);
    }
    if p.highlight == Some(false) {
        s = s.syntax_highlight(false);
    }
    if let Some(w) = p.prose_width.filter(|w| *w > 0.0) {
        s = s.prose_width(w);
    }
    s
}

/// Reports an image failure on `emit` once per node and failure.
fn report_image_error(emit: &Emit<Ev>, src: &str, f: &media::Failure, name: &str) {
    if emit.listens(name)
        && media::first_report(
            &format!("{}#{name}#{src}", emit.key()),
            hash((src, &f.message)),
        )
    {
        emit.send_as(
            name,
            json(ImageErrorEvent {
                src: src.to_owned(),
                message: f.message.clone(),
                not_found: f.not_found,
            }),
        );
    }
}

/// Markdown, with links, code-block copy buttons and images (see the module table).
pub fn markdown<S: 'static>() -> Registration<S> {
    Registration::leaf(MARKDOWN, |p: &MarkdownProps, emit: Emit<Ev>, kit| {
        let src: Rc<str> = p.source.as_str().into();
        let mut md = Markdown::new(p.source.clone())
            .style(markdown_style(p, kit))
            .selectable(p.selectable.unwrap_or(true))
            .copy_source(p.copy_source.unwrap_or(false))
            .wrap_code(p.wrap_code.unwrap_or(true))
            .streaming(p.streaming.unwrap_or(false))
            .hard_breaks(p.hard_breaks.unwrap_or(false))
            .autolink(p.autolink.unwrap_or(true));
        if emit.listens("link") {
            let (emit, src) = (emit.clone(), src.clone());
            md = md.on_link_tx(move |_: &mut S, href: &str, tx: &mut Tx| {
                let ev = LinkEvent {
                    href: href.to_owned(),
                    text: link_text(&src, href),
                };
                emit.send_tx("link", json(ev), tx);
            });
        }
        md = markdown_ranges(md, p, &emit, kit);
        if p.copy_button.unwrap_or(true) {
            let (emit, kit2, key) = (emit.clone(), kit.clone(), emit.key().to_owned());
            md = md.code_frame(move |card, cf| {
                let code = cf.source.to_owned();
                let language = cf.language.map(str::to_owned);
                let emit = emit.clone();
                let button = IconButton::new(kit2.glyph.copy)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .label("Copy code")
                    .help("Copy")
                    .on_press_tx(move |_: &mut S, tx: &mut Tx| {
                        tx.copy(code.clone());
                        emit.send_tx(
                            "copy",
                            json(CopyEvent {
                                text: code.clone(),
                                language: language.clone(),
                            }),
                            tx,
                        );
                    })
                    .build(&kit2)
                    .key(format!("{key}/copy{}", cf.index))
                    .pin(None, Some(4.0), Some(4.0), None);
                col()
                    .key(format!("{key}/code{}", cf.index))
                    .w_full()
                    .child(card)
                    .child(button)
            });
        }
        if p.source.contains("![") || p.source.contains("<img") {
            let base = p.image_base.clone();
            let emit = emit.clone();
            md = md.images(move |raw| {
                let src = based(raw, base.as_deref());
                match media::resolve(&src, 0.0) {
                    Resolved::Ready(img) => Some(img),
                    Resolved::Pending => None,
                    Resolved::Failed(f) => {
                        report_image_error(&emit, raw, &f, "imageError");
                        None
                    }
                }
            });
        }
        let el = md.build(kit).key(emit.key().to_owned());
        let el = markdown_events::<S>(el, p, &emit);
        on_highlight_press::<S, _>(el, &emit)
    })
    .media()
}

/// `kit.markdown`'s highlights and find matches, and its `find` event.
fn markdown_ranges(mut md: Markdown, p: &MarkdownProps, emit: &Emit<Ev>, kit: &Kit) -> Markdown {
    let key = emit.key();
    let mut hs: Vec<_> = p
        .highlights
        .iter()
        .flatten()
        .filter_map(|h| markdown_highlight(h, key, &p.source, kit))
        .collect();
    if let Some(f) = &p.find {
        let (found, count) = markdown_find(f, key, &p.source, kit);
        hs.extend(found);
        if emit.listens("find")
            && media::first_report(&format!("{key}#find"), hash((&f.query, count)))
        {
            emit.send_as(
                "find",
                json(FindResult {
                    query: f.query.clone(),
                    count: count as u32,
                }),
            );
        }
    }
    if !hs.is_empty() {
        md = md.highlights(hs);
    }
    md
}

/// `kit.markdown`'s `selection` and `highlightPress` handlers on its built element.
fn markdown_events<S: 'static>(mut el: El, p: &MarkdownProps, emit: &Emit<Ev>) -> El {
    let src: Rc<str> = p.source.as_str().into();
    if emit.listens("selection") && p.selectable != Some(false) {
        let emit = emit.clone();
        el = el.on_selection_change(move |_: &mut S, ch, tx: &mut Tx| {
            if ch.dragging() {
                return;
            }
            let (emit, src, sel) = (emit.clone(), src.clone(), ch.selection().cloned());
            tx.read_elements(move |_: &mut S, els, tx| {
                let key = emit.key();
                let ev = sel.and_then(|s| markdown_selection(&s, key, &src, els));
                if selection_changed(key, ev.as_ref()) {
                    emit.send_tx("selection", json(ev), tx);
                }
            });
        });
    }
    el
}

/// A press on a highlight of the node `emit` is for, at the press point, sends
/// `highlightPress`. The element must be a press target (a Markdown or a text listening).
pub(crate) fn on_highlight_press<S: 'static, E: Serialize + 'static>(el: El, emit: &Emit<E>) -> El {
    if !emit.listens("highlightPress") {
        return el;
    }
    let emit: Emit<HighlightPress> = emit.cast();
    el.on_press_tx(move |_: &mut S, tx: &mut Tx| {
        let Some(p) = tx.press_point() else {
            return;
        };
        let (x, y, emit) = (p.window_x, p.window_y, emit.clone());
        tx.read_elements(move |_: &mut S, els, tx| {
            if let Some(id) = highlight_at(els, emit.key(), x, y) {
                emit.send_tx("highlightPress", HighlightPress { id }, tx);
            }
        });
    })
}

fn mermaid_error(e: &rune_kit::mermaid::MermaidError) -> MermaidErrorEvent {
    use rune_kit::mermaid::MermaidError as M;
    let (kind, line) = match e {
        M::Empty => (MermaidErrorKind::Empty, None),
        M::UnsupportedDiagram { .. } => (MermaidErrorKind::Unsupported, None),
        M::NoItems { line, .. } => (MermaidErrorKind::Syntax, line.map(|l| l as u32)),
        M::ItemLimitExceeded { .. }
        | M::DepthLimitExceeded { .. }
        | M::LayoutLimitExceeded { .. } => (MermaidErrorKind::TooLarge, None),
        _ => (MermaidErrorKind::Internal, None),
    };
    MermaidErrorEvent {
        kind,
        message: e.to_string(),
        line,
    }
}

/// A notice in place of what failed: an icon and a message, then (optionally) the source.
fn failure(kit: &Kit, message: &str, source: Option<&str>) -> El {
    let c = &kit.c;
    let head = row()
        .gap(6.0)
        .w_full()
        .child(icon(kit.glyph.circle_x, 14.0).color(c.danger.icon))
        .child(
            text(message.to_owned())
                .font(kit.ty.small)
                .color(c.danger.fg)
                .selectable(true)
                .wrap()
                .shrink(),
        );
    let mut card = col()
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(kit.radius.md)
        .fill(c.layer_01)
        .border(1.0, c.border_muted)
        .child(head);
    if let Some(src) = source {
        card = card.child(
            text(src.trim_end().to_owned())
                .font(kit.ty.mono)
                .color(c.text_muted)
                .selectable(true)
                .wrap(),
        );
    }
    card
}

/// A Mermaid diagram card; a source that does not draw shows its error and source.
pub fn mermaid<S: 'static>() -> Registration<S> {
    Registration::leaf(MERMAID, |p: &MermaidProps, emit: Emit<Ev>, kit| {
        let mut style = MarkdownStyle::from_kit(kit);
        if let Some(w) = p.max_width.filter(|w| *w > 0.0) {
            style = style.diagram_max_width(w);
        }
        match rune_kit::mermaid::try_render(&p.source, &style) {
            Ok(card) => card,
            Err(e) => {
                let ev = mermaid_error(&e);
                if emit.listens("error")
                    && media::first_report(
                        &format!("{}#error", emit.key()),
                        hash((&p.source, &ev.message)),
                    )
                {
                    emit.send_as("error", json(&ev));
                }
                let source = p.show_source.unwrap_or(true).then_some(p.source.as_str());
                failure(kit, &format!("Diagram error: {}", ev.message), source)
            }
        }
    })
}

/// An image from a path, URL or `data:` URL, sized by `width`/`height`/`fit`.
pub fn image<S: 'static>() -> Registration<S> {
    Registration::leaf(IMAGE, |p: &ImageProps, emit: Emit<Ev>, kit| {
        let (w, h) = (p.width.filter(|v| *v > 0.0), p.height.filter(|v| *v > 0.0));
        let alt = p.alt.as_deref().unwrap_or("");
        let sized = |e: El| match (w, h) {
            (Some(w), Some(h)) => e.size(w, h),
            (Some(w), None) => e.w(w),
            (None, Some(h)) => e.h(h),
            (None, None) => e.w_full(),
        };
        match media::resolve(&p.src, w.unwrap_or(0.0)) {
            Resolved::Ready(img) => {
                let [iw, ih] = img
                    .intrinsic_size()
                    .or_else(|| img.size().map(|[w, h]| [w as f32, h as f32]))
                    .unwrap_or([0.0, 0.0]);
                if emit.listens("load")
                    && media::first_report(
                        &format!("{}#load", emit.key()),
                        hash((&p.src, iw.to_bits(), ih.to_bits())),
                    )
                {
                    emit.send_as(
                        "load",
                        json(ImageLoadEvent {
                            src: p.src.clone(),
                            width: iw,
                            height: ih,
                        }),
                    );
                }
                let e = rune::el()
                    .role("image")
                    .label(if alt.is_empty() { "Image" } else { alt });
                let e = match (w, h) {
                    // Its own size, at most the width it is given.
                    (None, None) => e.w_full().max_w(iw.max(1.0)),
                    _ => sized(e),
                };
                match (w.zip(h), p.fit.unwrap_or_default()) {
                    (Some(_), ImageFit::Contain) => e.pixels_fit(img.pixels(), SurfaceFit::Fit),
                    (Some(_), ImageFit::Cover) => e.pixels_fit(img.pixels(), SurfaceFit::Fill),
                    _ => e.pixels(img.pixels()),
                }
            }
            Resolved::Pending => {
                // Holds the box it will fill, so the picture landing doesn't move the layout
                // when its size is given.
                let e = sized(rune::el()).role("image").label(if alt.is_empty() {
                    "Loading image"
                } else {
                    alt
                });
                if w.is_some() && h.is_some() {
                    e.radius(kit.radius.md).fill(kit.c.layer_01)
                } else {
                    e
                }
            }
            Resolved::Failed(f) => {
                if emit.listens("error")
                    && media::first_report(
                        &format!("{}#error", emit.key()),
                        hash((&p.src, &f.message)),
                    )
                {
                    emit.send_as(
                        "error",
                        json(ImageErrorEvent {
                            src: p.src.clone(),
                            message: f.message.clone(),
                            not_found: f.not_found,
                        }),
                    );
                }
                let shown = if alt.is_empty() {
                    f.message.as_str()
                } else {
                    alt
                };
                let c = &kit.c;
                let mut e = sized(row())
                    .role("image")
                    .label(shown)
                    .help(f.message.clone())
                    .gap(6.0)
                    .child(icon(kit.glyph.circle_x, 14.0).color(c.icon_muted))
                    .child(
                        text(shown.to_owned())
                            .font(kit.ty.small)
                            .color(c.text_muted)
                            .wrap()
                            .shrink(),
                    );
                if h.is_some() {
                    e = e
                        .center_y()
                        .justify_center()
                        .radius(kit.radius.md)
                        .fill(c.layer_01)
                        .padding(8.0);
                }
                e
            }
        }
    })
    .media()
}

/// `kit.markdown`, `kit.mermaid` and `kit.image`.
pub fn registrations<S: 'static>() -> Vec<Registration<S>> {
    vec![markdown(), mermaid(), image()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_text_reads_the_words() {
        let src = "See [the **docs**](https://x.dev/docs) and <https://y.dev>.\n\n[a\nb](/p)";
        assert_eq!(
            link_text(src, "https://x.dev/docs").as_deref(),
            Some("the docs")
        );
        assert_eq!(
            link_text(src, "https://y.dev").as_deref(),
            Some("https://y.dev")
        );
        assert_eq!(link_text(src, "/p").as_deref(), Some("a b"));
        assert_eq!(link_text(src, "https://nope"), None);
    }

    #[test]
    fn relative_sources_join_the_base() {
        assert_eq!(based("img.png", Some("/docs")), "/docs/img.png");
        assert_eq!(
            based("./img.png", Some("https://x.dev/a/")),
            "https://x.dev/a/img.png"
        );
        assert_eq!(based("/abs.png", Some("/docs")), "/abs.png");
        assert_eq!(
            based("https://y.dev/i.png", Some("/docs")),
            "https://y.dev/i.png"
        );
        assert_eq!(
            based("data:image/png;base64,AA", Some("/docs")),
            "data:image/png;base64,AA"
        );
        assert_eq!(based("img.png", None), "img.png");
    }

    #[test]
    fn mermaid_errors_map_to_kinds() {
        let style = MarkdownStyle::from_kit(&Kit::neutral(false));
        let err = |src: &str| match rune_kit::mermaid::try_render(src, &style) {
            Ok(_) => None,
            Err(e) => Some(mermaid_error(&e)),
        };
        assert_eq!(err("").map(|e| e.kind), Some(MermaidErrorKind::Empty));
        assert_eq!(
            err("kanban\n  a").map(|e| e.kind),
            Some(MermaidErrorKind::Unsupported)
        );
        assert!(err("flowchart LR\n  A --> B").is_none());
    }

    #[test]
    fn events_serialize_as_typed() {
        let v = json(LinkEvent {
            href: "/a".into(),
            text: None,
        });
        assert_eq!(v, serde_json::json!({ "href": "/a" }));
        let v = json(ImageErrorEvent {
            src: "x".into(),
            message: "m".into(),
            not_found: true,
        });
        assert_eq!(
            v,
            serde_json::json!({ "src": "x", "message": "m", "notFound": true })
        );
        let v = json(MermaidErrorEvent {
            kind: MermaidErrorKind::TooLarge,
            message: "m".into(),
            line: Some(2),
        });
        assert_eq!(
            v,
            serde_json::json!({ "kind": "tooLarge", "message": "m", "line": 2 })
        );
    }
}
