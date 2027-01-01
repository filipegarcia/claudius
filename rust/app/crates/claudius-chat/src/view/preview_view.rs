//! A reply's image cards on screen (U21p11f2b): `Markdown.tsx`'s `img`
//! renderer, `MarkdownFilePreview` (:150-275), mounted in the transcript's
//! markdown by two gpui-base plugins over [`crate::markdown_preview`]'s
//! resolver and state (U21p11f1, U21p11f2a). No vendored code changes.
//!
//! - **Where the card goes.** A paragraph of nothing but images (one per
//!   line, the shape a reply's `![shot](/tmp/x.png)` takes) is claimed
//!   whole by the block plugin, which draws one full-width card per image,
//!   as the TS's `<span class="my-2 block">` takes the paragraph's width.
//!   An image inside a line of text is claimed by the inline plugin and
//!   drawn as one card in that line, as wide as its content: gpui-base
//!   measures an inline object without the line's width, so it can't
//!   break the line around a full-width box as the browser does. An image
//!   reference (`![a][ref]`) stays gpui-base's plain inline image.
//! - **The card.** The header (`text-[0.79em]` of the reply's text on the
//!   column's line height): the chevron button titled "Collapse preview" /
//!   "Expand preview", the Image or Globe icon in the accent, the file name
//!   in mono (`0.91em`, truncated), "Open file" with its ExternalLink icon
//!   when the file is in the workspace, and the Preview / Collapse button;
//!   both buttons share the disclosure. Images start open, HTML closed. The
//!   body (`border-t p-2`): the image in a "Click to zoom" button
//!   (`max-h-[45vh] max-w-full rounded object-contain`), or for HTML the
//!   frame's stand-in ("Preview of …"; the web view is U21p11f3's) or "HTML
//!   preview only available for local workspace files.".
//! - **The image.** Loaded through the preview URL the resolver picked
//!   (`/api/workspaces/{id}/files?path=…&serve=1`, `/api/local-image?path=…`
//!   or the source as written) by the host's [`ImageLoader`], once per URL,
//!   only while a card shows it open (`LazyPreview`), and decoded here. A
//!   source that can't be had shows its alt text muted, where the browser
//!   draws its broken image.
//! - **Actions.** The disclosure is the view's state per block and image
//!   (`useState(isImage)`), so it survives the reply growing. "Open file"
//!   opens the Files page in the same window (`CardAction::OpenFiles`, as
//!   the inline-code links). The zoom button opens the transcript's
//!   `ImageLightbox` with the same URL, labelled `alt || fileName`, and
//!   moves the focus there.
//! - **Accessibility.** The buttons and the link are pressable (Tab stops,
//!   a ring, their names: the chevron's title, "Open file", the button's
//!   text, the zoom button's alt or else its title); the image itself is
//!   the block plan's image node, named by its alt (`markdown_a11y`).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use claudius_a11y::{A11yExt as _, Pressable as _, Ring, Role as AxRole};
use claudius_gpui_theme::picture::Picture;
use claudius_gpui_theme::{fonts, icons};
use futures::channel::oneshot;
use gpui_kit::component::Icon;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast as mdast,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, Image, ImageFormat, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, PictureFit, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, WeakEntity, Window, div, px,
};

use super::card_view::CardAction;
use super::{Colors, TranscriptView, a, h, tip};
use crate::inline_code::InlineLinkBase;
use crate::markdown_preview::{MarkdownPreview, PreviewSource, resolve_preview};

/// The block plugin's node name.
pub const BLOCK: &str = "md-preview";
/// The inline plugin's node name.
pub const INLINE: &str = "md-preview-inline";

/// The header's size, of the reply's text (`text-[0.79em]`).
const HEAD_EM: f32 = 0.79;
/// The name's, the link's and the button's size, of the header's
/// (`text-[0.91em]`).
const SMALL_EM: f32 = 0.91;
/// The header icons' size, of the header's (`h-[1.1em] w-[1.1em]`).
const ICON_EM: f32 = 1.1;
/// The image's largest height, of the window's (`max-h-[45vh]`).
const IMAGE_MAX_VH: f32 = 0.45;

/// The frame stand-in's message when the HTML isn't a workspace file
/// (Markdown.tsx:257).
pub const HTML_REMOTE: &str = "HTML preview only available for local workspace files.";

/// An image as written in the reply: its source, its alt and where it
/// starts in the block's text (the card's key in the block).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewSrc {
    pub src: String,
    pub alt: String,
    pub at: usize,
}

/// What the host fetched for a preview URL.
pub struct Fetched {
    /// The response's `Content-Type`, if any.
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// The host's fetch of a preview URL (origin-relative for the files and
/// local-image routes, else as written): its bytes, or `None` when it
/// can't be had (an error status, no route, no network).
pub type ImageLoader = Arc<dyn Fn(&str) -> oneshot::Receiver<Option<Fetched>> + Send + Sync>;

/// A preview URL's image.
#[derive(Clone)]
pub(super) enum Loaded {
    Loading,
    /// Decoded, with its intrinsic size.
    Ready(Picture, (f32, f32)),
    /// As fetched, while the view isn't shown.
    Resting(Arc<Image>, (f32, f32)),
    Failed,
}

/// The cards' state, shared by the view and the plugins: the disclosures
/// flipped from their default (by block key and image offset) and the
/// images by URL, the replies' and the tool cards' alike.
#[derive(Default)]
pub(super) struct PreviewStore {
    toggled: HashSet<(String, usize)>,
    images: HashMap<String, Entry>,
    /// The HTML previews' remote content, by frame key (GF459).
    pub(super) remote: HashMap<String, super::html_frame::Remote>,
    /// The fetches sent so far.
    fetches: u64,
    /// The frames drawn so far.
    frame: u64,
}

/// A preview URL's image and who asked for it. A file of the server's can
/// change under its URL (an image edited twice, GF285), so each card asks for
/// it once: the answers of a later card show on every one of them.
struct Entry {
    loaded: Loaded,
    /// The cards that asked.
    cards: HashSet<String>,
    /// The latest fetch (of [`PreviewStore::fetches`]) that answered.
    landed: u64,
    /// The frame that drew it last.
    used: u64,
}

impl Entry {
    fn rest(&mut self) {
        if let Loaded::Ready(picture, size) = &self.loaded {
            self.loaded = Loaded::Resting(picture.image().clone(), *size);
        }
    }
}

/// How much a chat's decoded pictures may take before those scrolled away
/// rest (GF1122): about nine screens of a 5K display.
pub(super) const DECODED_BYTES: usize = 512 << 20;

pub(super) type Store = Arc<Mutex<PreviewStore>>;

pub(super) fn lock(store: &Store) -> MutexGuard<'_, PreviewStore> {
    store.lock().unwrap_or_else(|e| e.into_inner())
}

impl PreviewStore {
    /// The decoded image of `url`, if it is ready.
    pub(super) fn image(&mut self, url: &str, cx: &mut App) -> Option<Picture> {
        match self.show(url, cx) {
            Some(Loaded::Ready(image, _)) => Some(image),
            _ => None,
        }
    }

    /// Whether `url` was fetched (ready or failed), for the tests.
    pub(super) fn settled(&self, url: &str) -> Option<bool> {
        match self.images.get(url)?.loaded {
            Loaded::Loading => None,
            Loaded::Ready(..) | Loaded::Resting(..) => Some(true),
            Loaded::Failed => Some(false),
        }
    }

    pub(super) fn pictures(&self) -> impl Iterator<Item = &Picture> {
        self.images.values().filter_map(|e| match &e.loaded {
            Loaded::Ready(picture, _) => Some(picture),
            _ => None,
        })
    }

    /// Keeps the files and lets go of the decoded pictures.
    pub(super) fn rest(&mut self) {
        for entry in self.images.values_mut() {
            entry.rest();
        }
    }

    /// `url`'s image to draw in this frame, opened again if it rested.
    fn show(&mut self, url: &str, cx: &mut App) -> Option<Loaded> {
        let entry = self.images.get_mut(url)?;
        entry.used = self.frame;
        if let Loaded::Resting(image, size) = &entry.loaded {
            let picture = Picture::open(image.clone(), PictureFit::FULL, cx);
            entry.loaded = Loaded::Ready(picture, *size);
        }
        Some(entry.loaded.clone())
    }

    /// Starts a frame: past `limit` bytes of decoded pictures, those drawn
    /// longest ago rest. The last frame's stay, whatever they take.
    pub(super) fn start_frame(&mut self, limit: usize) {
        let last = self.frame;
        self.frame += 1;
        let mut held = Vec::new();
        for (url, entry) in &self.images {
            if let Loaded::Ready(picture, _) = &entry.loaded
                && let Some(drawn) = picture.drawn()
            {
                let frames = 0..drawn.frame_count();
                let bytes: usize = frames
                    .filter_map(|f| drawn.as_bytes(f))
                    .map(<[u8]>::len)
                    .sum();
                held.push((entry.used, bytes, url.clone()));
            }
        }
        let mut total: usize = held.iter().map(|(_, bytes, _)| bytes).sum();
        if total <= limit {
            return;
        }
        held.sort_unstable();
        for (used, bytes, url) in held {
            if total <= limit || used == last {
                break;
            }
            if let Some(entry) = self.images.get_mut(&url) {
                entry.rest();
            }
            total -= bytes;
        }
    }

    /// Forgets the failed fetches (a new loader may have them).
    pub(super) fn retry_failed(&mut self) {
        self.images
            .retain(|_, p| !matches!(p.loaded, Loaded::Failed));
    }
}

/// One markdown block's cards: what the plugins need to resolve and draw
/// them, made each time the block draws.
pub(super) struct Previews {
    pub(super) base: Option<InlineLinkBase>,
    /// The block's key in the markdown cache.
    pub(super) block: String,
    /// The row it belongs to (the lightbox goes when it does).
    pub(super) row: String,
    pub(super) view: WeakEntity<TranscriptView>,
    pub(super) store: Store,
    pub(super) loader: Option<ImageLoader>,
    /// The view's preview-route server, for an HTML card's web view pane
    /// (U21p11f3).
    pub(super) server: Option<claudius_webview::PreviewServer>,
    pub(super) colors: Colors,
    /// The reply's text size (`--chat-text`) and line height.
    pub(super) text_px: f32,
    pub(super) leading: f32,
}

/// The block plugin: a paragraph of only images.
pub(super) struct PreviewBlocks(pub(super) Arc<Previews>);

/// The inline plugin: an image in a line of text.
pub(super) struct PreviewInline(pub(super) Arc<Previews>);

/// `node` as written, if it is an image.
fn image_src(node: &mdast::Node, offset: usize) -> Option<PreviewSrc> {
    let mdast::Node::Image(image) = node else {
        return None;
    };
    Some(PreviewSrc {
        src: image.url.clone(),
        alt: image.alt.clone(),
        at: offset + image.position.as_ref()?.start.offset,
    })
}

/// The images of a paragraph holding nothing else (the line breaks between
/// them aside); `None` for any other node.
pub fn sole_images(node: &mdast::Node, offset: usize) -> Option<Vec<PreviewSrc>> {
    let mdast::Node::Paragraph(p) = node else {
        return None;
    };
    let mut images = Vec::new();
    for child in &p.children {
        match child {
            mdast::Node::Image(_) => images.push(image_src(child, offset)?),
            mdast::Node::Text(t) if t.value.trim().is_empty() => {}
            mdast::Node::Break(_) => {}
            _ => return None,
        }
    }
    (!images.is_empty()).then_some(images)
}

impl MarkdownPlugin for PreviewBlocks {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        BLOCK
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let images = sole_images(node, cx.offset())?;
        let text = images
            .iter()
            .map(|i| i.alt.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let source = cx.node_source(node).unwrap_or_default().to_owned();
        Some(MarkdownNode::new(BLOCK, images).text(text).markdown(source))
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let images = node.data::<Vec<PreviewSrc>>().cloned().unwrap_or_default();
        div()
            .w_full()
            .flex()
            .flex_col()
            .children(images.iter().map(|i| card(&self.0, i, true, window, cx)))
    }
}

impl MarkdownPlugin for PreviewInline {
    fn name(&self) -> &str {
        INLINE
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let image = image_src(node, cx.offset())?;
        let source = cx
            .node_source(node)
            .map_or_else(|| format!("![{}]({})", image.alt, image.src), str::to_owned);
        let alt = image.alt.clone();
        Some(MarkdownNode::new(INLINE, image).text(alt).markdown(source))
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let image = node.data::<PreviewSrc>()?.clone();
        Some(InlineElement::new(card(&self.0, &image, false, window, cx)))
    }
}

/// The image format of fetched bytes: the `Content-Type`'s, else the
/// bytes' signature.
pub fn image_format(content_type: Option<&str>, bytes: &[u8]) -> Option<ImageFormat> {
    let mime = content_type
        .and_then(|t| t.split(';').next())
        .map(|t| t.trim().to_ascii_lowercase());
    let by_type = match mime.as_deref() {
        Some("image/png") => Some(ImageFormat::Png),
        Some("image/jpeg" | "image/jpg") => Some(ImageFormat::Jpeg),
        Some("image/webp") => Some(ImageFormat::Webp),
        Some("image/gif") => Some(ImageFormat::Gif),
        Some("image/svg+xml") => Some(ImageFormat::Svg),
        Some("image/bmp") => Some(ImageFormat::Bmp),
        Some("image/tiff") => Some(ImageFormat::Tiff),
        Some("image/x-icon" | "image/vnd.microsoft.icon" | "image/ico") => Some(ImageFormat::Ico),
        _ => None,
    };
    by_type.or_else(|| {
        let b = bytes;
        if b.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(ImageFormat::Png)
        } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(ImageFormat::Jpeg)
        } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
            Some(ImageFormat::Gif)
        } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
            Some(ImageFormat::Webp)
        } else if b.starts_with(b"BM") {
            Some(ImageFormat::Bmp)
        } else if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
            Some(ImageFormat::Tiff)
        } else if b.starts_with(&[0, 0, 1, 0]) {
            Some(ImageFormat::Ico)
        } else {
            let head = String::from_utf8_lossy(&b[..b.len().min(1024)]);
            head.contains("<svg").then_some(ImageFormat::Svg)
        }
    })
}

/// Fetched bytes as an image with its intrinsic size, when they are one.
fn decode(fetched: Fetched, cx: &mut App) -> Loaded {
    let Some(format) = image_format(fetched.content_type.as_deref(), &fetched.body) else {
        return Loaded::Failed;
    };
    let size = claudius_core::image_size::image_size(&fetched.body)
        .ok()
        .and_then(|s| Some((s.width?, s.height?)))
        .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0. && *h > 0.)
        // An SVG needn't say its size: the browser's default box.
        .or((format == ImageFormat::Svg).then_some((300., 150.)));
    match size {
        Some((w, h)) => Loaded::Ready(
            Picture::open(
                Arc::new(Image::from_bytes(format, fetched.body)),
                PictureFit::FULL,
                cx,
            ),
            (w as f32, h as f32),
        ),
        None => Loaded::Failed,
    }
}

/// A `data:` URL's bytes (`data:[type][;base64],data`), as the browser
/// reads one in an `<img src>`; `None` for any other URL.
pub fn data_url(url: &str) -> Option<Fetched> {
    let rest = url.strip_prefix("data:")?;
    let (head, data) = rest.split_once(',')?;
    let (mime, base64) = match head.strip_suffix(";base64") {
        Some(mime) => (mime, true),
        None => (head, false),
    };
    let body = if base64 {
        claudius_core::asset_ingest::buffer_from_base64(data)
    } else {
        claudius_core::js_string::decode_uri_component(data)?.into_bytes()
    };
    let content_type = mime.split(';').next().filter(|m| !m.is_empty());
    Some(Fetched {
        content_type: content_type.map(str::to_owned),
        body,
    })
}

/// The image of `url` for the card `card`, starting its fetch the first time
/// that card wants it. A file of the server's is fetched again for each new
/// card, the last picture staying until the new one lands; anything else once.
pub(super) fn want(
    store: &Store,
    loader: Option<&ImageLoader>,
    view: &WeakEntity<TranscriptView>,
    url: &str,
    card: &str,
    cx: &mut App,
) -> Loaded {
    let mut s = lock(store);
    if let Some(p) = s.images.get(url)
        && (p.cards.contains(card) || !url.starts_with("/api/"))
    {
        return s.show(url, cx).unwrap_or(Loaded::Failed);
    }
    // The image a `data:` URL carries needs no fetch.
    if let Some(fetched) = data_url(url) {
        let loaded = decode(fetched, cx);
        let picture = Entry {
            loaded: loaded.clone(),
            cards: HashSet::new(),
            landed: 0,
            used: s.frame,
        };
        s.images.insert(url.to_owned(), picture);
        return loaded;
    }
    // No loader yet (the host gives one with the chat): try again later.
    let Some(loader) = loader else {
        return s.show(url, cx).unwrap_or(Loaded::Failed);
    };
    s.fetches += 1;
    let fetch = s.fetches;
    let used = s.frame;
    let picture = s.images.entry(url.to_owned()).or_insert_with(|| Entry {
        loaded: Loaded::Loading,
        cards: HashSet::new(),
        landed: 0,
        used,
    });
    picture.cards.insert(card.to_owned());
    let shown = s.show(url, cx).unwrap_or(Loaded::Failed);
    drop(s);
    let rx = loader(url);
    let (store, view, url) = (store.clone(), view.clone(), url.to_owned());
    cx.spawn(async move |cx| {
        let fetched = rx.await.ok().flatten();
        let loaded = cx.update(|cx| fetched.map_or(Loaded::Failed, |f| decode(f, cx)));
        {
            let mut s = lock(&store);
            // Forgotten meanwhile ([`PreviewStore::retry_failed`]), or a later
            // fetch answered first.
            let Some(p) = s.images.get_mut(&url).filter(|p| fetch > p.landed) else {
                return;
            };
            p.landed = fetch;
            p.loaded = loaded;
        }
        let _ = view.update(cx, |_, cx| cx.notify());
    })
    .detach();
    shown
}

/// An icon that takes its parent's text color (so a hover recolors it).
fn plain_icon(name: &str, size: f32) -> Option<Icon> {
    icons::icon(name).map(|i| Icon::new(i).size(px(size)))
}

/// An element id unique to one card part in the view.
fn part(what: &'static str, p: &Previews, at: usize) -> ElementId {
    ElementId::NamedInteger(SharedString::from(format!("{what}:{}", p.block)), at as u64)
}

/// `MarkdownFilePreview` for `src`; `block`: a full-width card (the block
/// plugin's), else as wide as its content (in a line of text).
fn card(
    p: &Previews,
    src: &PreviewSrc,
    block: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(mut model) = resolve_preview(&src.src, Some(&src.alt), p.base.as_ref()) else {
        // `if (!stripped) return null`.
        return div().into_any_element();
    };
    let key = (p.block.clone(), src.at);
    if lock(&p.store).toggled.contains(&key) {
        model.toggle();
    }
    let c = p.colors;
    let head_px = p.text_px * HEAD_EM;
    let small_px = head_px * SMALL_EM;
    let icon_px = head_px * ICON_EM;
    let name = model.name.clone();
    let sel = |what: &str| format!("md-preview-{what}:{name}");

    let toggle: Rc<dyn Fn(&mut App)> = {
        let (store, view) = (p.store.clone(), p.view.clone());
        Rc::new(move |cx: &mut App| {
            {
                let mut s = lock(&store);
                if !s.toggled.remove(&key) {
                    s.toggled.insert(key.clone());
                }
            }
            let _ = view.update(cx, |_, cx| cx.notify());
        })
    };
    let header = model.header();
    let chevron = {
        let toggle = toggle.clone();
        let selector = sel("chevron");
        div()
            .id(part("md-preview-chevron", p, src.at))
            .debug_selector(move || selector.clone())
            // A `<button title>` with only an icon: named by its title.
            .pressable(AxRole::Button, header.title, c.accent)
            .tooltip(tip(header.title.to_owned()))
            .on_click(move |_: &ClickEvent, _, cx| {
                cx.stop_propagation();
                toggle(cx);
            })
            .flex()
            .flex_none()
            .items_center()
            .text_color(h(c.muted))
            .hover(|s| s.text_color(h(c.foreground)))
            .children(plain_icon(header.chevron, icon_px))
            .a11y()
    };
    let open_file = header.open_file.map(|(label, link)| {
        let (view, link) = (p.view.clone(), link.clone());
        let selector = sel("open");
        div()
            .id(part("md-preview-open", p, src.at))
            .debug_selector(move || selector.clone())
            .pressable(AxRole::Link, label, c.accent)
            .on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let link = link.clone();
                let _ = view.update(cx, |this, cx| {
                    this.act(CardAction::OpenFiles(link), window, cx);
                });
            })
            .ml_auto()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .rounded(px(4.))
            .px(px(6.))
            .py(px(2.))
            .text_size(px(small_px))
            .text_color(h(c.accent))
            .cursor_pointer()
            .hover(|s| s.bg(h(c.panel_2)).underline())
            .children(plain_icon("ExternalLink", small_px))
            .child(label)
            .a11y()
    });
    let button = {
        let toggle = toggle.clone();
        let selector = sel("toggle");
        div()
            .id(part("md-preview-toggle", p, src.at))
            .debug_selector(move || selector.clone())
            .pressable(AxRole::Button, header.button, c.accent)
            .on_click(move |_: &ClickEvent, _, cx| {
                cx.stop_propagation();
                toggle(cx);
            })
            .flex_none()
            .rounded(px(4.))
            .px(px(6.))
            .py(px(2.))
            .text_size(px(small_px))
            .text_color(h(c.muted))
            .hover(|s| s.bg(h(c.panel_2)).text_color(h(c.foreground)))
            .child(header.button)
            .a11y()
    };
    let head = div()
        .flex()
        .w_full()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(head_px))
        .line_height(px(p.leading))
        .child(chevron)
        .children(plain_icon(header.icon, icon_px).map(|i| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .text_color(h(c.accent))
                .child(i)
        }))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(fonts::MONO)
                .text_size(px(small_px))
                .text_color(h(c.muted))
                .child(name.clone()),
        )
        .children(open_file)
        .child(button);
    let body = body(p, &model, src, &name, window, cx);
    let root = sel("card");
    div()
        .debug_selector(move || root.clone())
        .when(block, |d| d.w_full())
        .my(px(8.))
        .overflow_hidden()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 60.))
        .flex()
        .flex_col()
        .child(head)
        .children(body)
        .into_any_element()
}

/// The open card's body (`LazyPreview … border-t p-2`), or none closed.
fn body(
    p: &Previews,
    model: &MarkdownPreview,
    src: &PreviewSrc,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let c = p.colors;
    let sel = |what: &str| format!("md-preview-{what}:{name}");
    let note = |text: String, what: &str| {
        let selector = sel(what);
        div()
            .debug_selector(move || selector.clone())
            .px(px(4.))
            .py(px(4.))
            .text_size(px(p.text_px * HEAD_EM))
            .line_height(px(p.leading))
            .text_color(h(c.muted))
            .child(text)
            .into_any_element()
    };
    let inner = match &model.source {
        // U21p11f3: the workspace page in U06c's sandboxed pane (the
        // `<iframe>`), over its stand-in, the frame's title.
        PreviewSource::Html(Some(_)) => {
            if !model.header().expanded {
                return None;
            }
            let label = note(format!("Preview of {name}"), "frame");
            match super::html_frame::reply_pane_spec(model, p.server.clone()) {
                Some(spec) => {
                    let key = format!("{}:{}", p.block, src.at);
                    let gate = super::html_frame::remote_gate(&p.store, &p.view, &key);
                    super::html_frame::html_frame(&key, spec, gate, label, &c).into_any_element()
                }
                None => label,
            }
        }
        PreviewSource::Html(None) => {
            if !model.header().expanded {
                return None;
            }
            note(HTML_REMOTE.to_owned(), "html")
        }
        PreviewSource::Image(_) => {
            let image = model.image()?;
            let url = image.src.to_owned();
            let card = format!("{}:{}", p.block, src.at);
            let loaded = want(&p.store, p.loader.as_ref(), &p.view, &url, &card, cx);
            let (name_label, description) = if image.alt.is_empty() {
                // No content name: the title names the button.
                (image.zoom_title.to_owned(), None)
            } else {
                (image.alt.to_owned(), Some(image.zoom_title))
            };
            let zoom = {
                let (view, row) = (p.view.clone(), p.row.clone());
                let (url, label) = (url.clone(), image.zoom_label.to_owned());
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    cx.stop_propagation();
                    let _ = view.update(cx, |this, cx| {
                        this.open_markdown_lightbox(row.clone(), url.clone(), label.clone(), cx);
                        window.focus(this.lightbox_focus(), cx);
                    });
                }
            };
            let max_h = window.viewport_size().height * IMAGE_MAX_VH;
            // The browser's broken image: its alt text.
            let broken = {
                let (selector, alt) = (sel("broken"), image.alt.to_owned());
                let (size, leading, muted) = (p.text_px * HEAD_EM, p.leading, h(c.muted));
                move || {
                    let selector = selector.clone();
                    div()
                        .debug_selector(move || selector.clone())
                        .text_size(px(size))
                        .line_height(px(leading))
                        .text_color(muted)
                        .child(alt.clone())
                        .into_any_element()
                }
            };
            let picture = match loaded {
                Loaded::Ready(image, intrinsic) => {
                    let (w, hgt) = picture_height(intrinsic, max_h);
                    let selector = sel("image");
                    div()
                        .debug_selector(move || selector.clone())
                        .relative()
                        .max_w_full()
                        .child(
                            image
                                .img()
                                .w(px(w))
                                .h(px(hgt))
                                .max_w_full()
                                .max_h(max_h)
                                .rounded(px(4.))
                                .object_fit(ObjectFit::Contain)
                                .with_fallback(broken),
                        )
                        // `hover:brightness-110`, as a light veil.
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(4.))
                                .hover(|d| d.bg(gpui_kit::white().opacity(0.1))),
                        )
                        .into_any_element()
                }
                Loaded::Loading | Loaded::Resting(..) => div().into_any_element(),
                Loaded::Failed => broken(),
            };
            let selector = sel("zoom");
            let mut button = div()
                .id(part("md-preview-zoom", p, src.at))
                .debug_selector(move || selector.clone())
                .pressable(AxRole::Button, name_label, Ring::from(c.accent).outer());
            if let Some(d) = description {
                button = button.aria_description(d);
            }
            button
                .tooltip(tip(image.zoom_title.to_owned()))
                .on_click(zoom)
                .flex()
                .max_w_full()
                .child(picture)
                .a11y()
                .into_any_element()
        }
    };
    Some(
        div()
            .border_t_1()
            .border_color(h(c.border))
            .p(px(8.))
            .child(inner)
            .into_any_element(),
    )
}

/// The image's drawn size for its `intrinsic` one under `max_h`
/// (`max-h-[45vh]` on a replaced element: scaled down with its aspect,
/// never up).
pub fn picture_height(intrinsic: (f32, f32), max_h: Pixels) -> (f32, f32) {
    let scale = (f32::from(max_h) / intrinsic.1).min(1.);
    (intrinsic.0 * scale, intrinsic.1 * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown_a11y::parse;

    fn paragraphs(text: &str) -> Vec<mdast::Node> {
        let root = parse(text).unwrap();
        root.children().unwrap().clone()
    }

    #[test]
    fn a_paragraph_of_only_images_is_claimed_whole_with_their_offsets() {
        let text = "Here is the capture:\n\n![shot](/tmp/a/shot.png)\n\n![a](x.png)\n![](y.svg)";
        let blocks = paragraphs(text);
        assert_eq!(sole_images(&blocks[0], 0), None, "text");
        let one = sole_images(&blocks[1], 0).unwrap();
        assert_eq!(
            one,
            vec![PreviewSrc {
                src: "/tmp/a/shot.png".into(),
                alt: "shot".into(),
                at: 22,
            }]
        );
        assert_eq!(&text[22..24], "![");
        let two = sole_images(&blocks[2], 100).unwrap();
        assert_eq!(two.len(), 2);
        assert_eq!((two[1].alt.as_str(), two[1].src.as_str()), ("", "y.svg"));
        assert_eq!(two[1].at, 100 + text.rfind("![").unwrap());
    }

    #[test]
    fn an_image_in_a_line_of_text_is_left_to_the_inline_plugin() {
        let blocks = paragraphs("See ![shot](a.png) here.");
        assert_eq!(sole_images(&blocks[0], 0), None);
        let mdast::Node::Paragraph(p) = &blocks[0] else {
            panic!()
        };
        assert_eq!(image_src(&p.children[1], 7).unwrap().at, 11);
        assert!(sole_images(&paragraphs("![a][ref]\n\n[ref]: a.png")[0], 0).is_none());
    }

    #[test]
    fn fetched_bytes_are_read_by_their_type_else_their_signature() {
        let png = b"\x89PNG\r\n\x1a\n....";
        assert_eq!(image_format(None, png), Some(ImageFormat::Png));
        assert_eq!(
            image_format(Some("image/jpeg; charset=binary"), b""),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            image_format(Some("application/octet-stream"), png),
            Some(ImageFormat::Png)
        );
        assert_eq!(image_format(None, b"GIF89a.."), Some(ImageFormat::Gif));
        assert_eq!(
            image_format(None, b"RIFF\0\0\0\0WEBPVP8 "),
            Some(ImageFormat::Webp)
        );
        assert_eq!(
            image_format(Some("text/xml"), b"<?xml version=\"1.0\"?><svg></svg>"),
            Some(ImageFormat::Svg)
        );
        assert_eq!(image_format(Some("text/html"), b"<html>404</html>"), None);
    }

    #[test]
    fn a_data_url_carries_its_bytes() {
        let png = data_url("data:image/png;base64,iVBORw0KGgo=").unwrap();
        assert_eq!(png.content_type.as_deref(), Some("image/png"));
        assert_eq!(png.body, b"\x89PNG\r\n\x1a\n");
        let svg = data_url("data:image/svg+xml;utf8,%3Csvg%3E%3C/svg%3E").unwrap();
        assert_eq!(svg.content_type.as_deref(), Some("image/svg+xml"));
        assert_eq!(svg.body, b"<svg></svg>");
        assert!(data_url("/tmp/a.png").is_none());
        assert!(data_url("data:image/png;base64").is_none());
    }

    #[test]
    fn a_tall_picture_is_scaled_to_the_window_cap_and_a_small_one_kept() {
        assert_eq!(picture_height((200., 100.), px(360.)), (200., 100.));
        assert_eq!(picture_height((400., 720.), px(360.)), (200., 360.));
    }
}
