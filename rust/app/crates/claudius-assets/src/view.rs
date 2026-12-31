//! [`AssetsScreen`]: the Assets page on screen over an [`AssetsData`]. The
//! host keeps one and tells it the workspace and its root whenever the
//! route shows the page ([`AssetsScreen::sync`]: `None` unmounts it, as
//! leaving the route does, so coming back reads everything again; another
//! workspace mounts a new page, even over the same root; the same
//! workspace over a new root keeps its page and reads again, U21p6i4);
//! the page's rules are [`AssetsPage`]'s, and this carries out its
//! [`Out`]s and draws its state.
//!
//! The thumbnails are the `<img src>` of each image row: the bytes come
//! over [`AssetsData::image`] (the transport, as the Files page's preview),
//! are decoded by GPUI from their `Content-Type`, and are kept per cwd and
//! hash (the route answers them `immutable`). One the route refuses (the
//! Account scope's folder-name cwd, a missing file) draws as a broken
//! `<img>` does: its alt text, the hash's first 8 characters.
//!
//! Where GPUI draws differently from the browser:
//! - the grid's columns follow the window's width at Tailwind's
//!   breakpoints (2, then 3 from `sm`, 4 `md`, 5 `lg`, 6 `xl`), as the
//!   media queries do;
//! - `confirm()` is `claudius-dialog`'s dialog over the page (the
//!   browser's keys: Escape cancels, Enter confirms, Tab cycles; focus
//!   moves to OK and back to the detail);
//! - every thumbnail of the listed page loads at once (`loading="lazy"`
//!   loads the ones near the viewport);
//! - the detail's "Open" for a file that isn't an image (a new browser tab
//!   on the route) asks the host to open it ([`AssetsEvent::Open`]);
//! - the header's ScopeToggle is on a 13 px line where the browser's is
//!   13.33 (U12d4, [`TOGGLE_LINE`]): GPUI snaps a line to the device
//!   pixel, and 13 draws Chromium's edges at 2x and 1x.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use chrono::Local;
use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Ring, Role, scroll};
use claudius_dialog::{Ids, PageDialog, Spec};
use claudius_gpui_theme::picture::{Picture, TILE};
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons, inner_radius};
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, EventEmitter, FocusHandle,
    FontWeight, Hsla, Image, ImageFormat, InteractiveElement, IntoElement, ObjectFit,
    ParentElement as _, Render, SharedString, Stateful, StatefulInteractiveElement as _, Styled,
    StyledImage as _, Subscription, Window, deferred, div, linear_color_stop, linear_gradient, px,
};

use crate::data::AssetsData;
use crate::page::{AssetsPage, DELETE_CONFIRM, Detail, Out};
use crate::types::{
    AssetRow, Dimensions, IaScope, TypeFilter, appears_in, fmt_size, locale_string,
};

/// Re-index's `title` (page.tsx:55).
pub const REINDEX_TITLE: &str = "Re-scan project JSONLs and refresh";

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum AssetsEvent {
    /// `<Link href>` (the header's "Chat", a use's link).
    Navigate(String),
    /// The detail's "Open" for a file that isn't an image: the asset at
    /// `/api/assets/<hash>?cwd=` in a new tab.
    Open {
        cwd: String,
        hash: String,
        media_type: String,
    },
}

/// A thumbnail's load.
#[derive(Clone)]
pub enum Thumb {
    Loading,
    Ready(Picture),
    /// The route refused it, or GPUI can't draw its type.
    Broken,
}

/// What the route shows: the workspace in its URL, and that workspace's
/// `rootPath` (`useActiveCwd`, the cwd the page reads). The workspace keys
/// the page; a new root under it runs the page's `[cwd]` code again
/// (U21p6i4).
#[derive(Clone, Debug, PartialEq)]
pub struct RouteInfo {
    pub workspace: String,
    pub cwd: String,
}

struct Mounted {
    /// The workspace the page was mounted for. Its root is the page's
    /// `cwd`, which follows the workspace's (U21p6i4).
    workspace: String,
    page: AssetsPage,
    /// Bumped on each mount: a reply of an earlier mount is dropped
    /// (React's unmount).
    generation: u64,
}

/// See the module docs.
pub struct AssetsScreen {
    data: Arc<dyn AssetsData>,
    theme: ThemeName,
    mounted: Option<Mounted>,
    generation: u64,
    search: Option<(Entity<InputState>, Subscription)>,
    /// The listed images near the visible rows, and the open detail's.
    thumbs: HashMap<(String, String), Thumb>,
    /// The open detail's picture at full size.
    detail_picture: Option<Picture>,
    /// The tile under the pointer (its key): the hash and size strip.
    hovered: Option<String>,
    focus: FocusHandle,
    /// The detail just opened: focus it on the next frame (Escape closes).
    focus_detail: bool,
    /// The delete `confirm()`, while open.
    dialog: Option<PageDialog>,
}

/// `gap-3`.
const TILE_GAP: f32 = 12.;

impl EventEmitter<AssetsEvent> for AssetsScreen {}

/// The `<img>`'s type from its `Content-Type`.
pub fn image_format(content_type: &str) -> Option<ImageFormat> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
        "image/webp" => Some(ImageFormat::Webp),
        "image/gif" => Some(ImageFormat::Gif),
        "image/bmp" => Some(ImageFormat::Bmp),
        "image/tiff" => Some(ImageFormat::Tiff),
        "image/svg+xml" => Some(ImageFormat::Svg),
        _ => None,
    }
}

/// The grid's columns at a window width (FileGrid.tsx:28:
/// `grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5
/// xl:grid-cols-6`).
pub fn columns(window_width: f32) -> u16 {
    match window_width {
        w if w >= 1280. => 6,
        w if w >= 1024. => 5,
        w if w >= 768. => 4,
        w if w >= 640. => 3,
        _ => 2,
    }
}

impl AssetsScreen {
    pub fn new(data: Arc<dyn AssetsData>, cx: &mut Context<Self>) -> Self {
        AssetsScreen {
            data,
            theme: ThemeName::DEFAULT,
            mounted: None,
            generation: 0,
            search: None,
            thumbs: HashMap::new(),
            detail_picture: None,
            hovered: None,
            focus: cx.focus_handle(),
            focus_detail: false,
            dialog: None,
        }
    }

    /// The route's workspace and its root (`None` off the page): mounts the
    /// page for a new workspace, unmounts it off the route; the same
    /// workspace again keeps the page.
    ///
    /// A mount is a new page, as the browser's: another workspace's page
    /// is a new document in the TS (`select`, useWorkspaces.ts:157-181),
    /// even when the two share a root, which `createWorkspace` allows
    /// (workspaces-store.ts:385-413); and coming back to the route is a new
    /// React page.
    ///
    /// The same workspace over a new root (another client's save, another
    /// window's move) keeps the page, as the TS's stays mounted once
    /// `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136;
    /// `WorkspaceIdGuard` keeps a known id's children,
    /// WorkspaceRedirects.tsx:150-152, :183): only its `[cwd]` code runs again
    /// ([`AssetsPage::set_cwd`], U21p6i4): the detail closes and the list reads
    /// the new root. The search field, the filters and the items stay.
    pub fn sync(&mut self, route: Option<RouteInfo>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match route {
            None => {
                if self.mounted.take().is_some() {
                    self.search = None;
                    self.hovered = None;
                    self.thumbs.clear();
                    self.detail_picture = None;
                    cx.notify();
                }
            }
            Some(route) => {
                if let Some(m) = self
                    .mounted
                    .as_mut()
                    .filter(|m| m.workspace == route.workspace)
                {
                    let outs = m.page.set_cwd(&route.cwd);
                    if !outs.is_empty() {
                        self.run(outs, cx);
                        cx.notify();
                    }
                    return;
                }
                self.generation += 1;
                let (page, outs) = AssetsPage::mount(&route.cwd);
                self.mounted = Some(Mounted {
                    workspace: route.workspace,
                    page,
                    generation: self.generation,
                });
                self.search = None;
                self.hovered = None;
                self.thumbs.clear();
                self.detail_picture = None;
                self.run(outs, cx);
                cx.notify();
            }
        }
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&AssetsPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// A thumbnail's load, when it started.
    pub fn thumb(&self, cwd: &str, hash: &str) -> Option<&Thumb> {
        self.thumbs.get(&(cwd.to_owned(), hash.to_owned()))
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut AssetsPage) -> Vec<Out>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let was_open = m.page.detail.as_ref().map(|d| d.id);
        let outs = f(&mut m.page);
        let now_open = m.page.detail.as_ref().map(|d| d.id);
        if now_open.is_some() && now_open != was_open {
            self.focus_detail = true;
        }
        self.run(outs, cx);
        cx.notify();
    }

    /// A tile's click.
    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.hovered = None;
        self.act(|p| p.select(index), cx);
    }

    /// Marks a tile hovered or not (the pointer; the screenshots).
    pub fn set_hovered(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        if self.hovered != key {
            self.hovered = key;
            cx.notify();
        }
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        fn back(
            this: &mut AssetsScreen,
            generation: u64,
            cx: &mut Context<AssetsScreen>,
            f: impl FnOnce(&mut AssetsPage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        for out in outs {
            let data = self.data.clone();
            match out {
                Out::List { read, query } => {
                    let fut = data.list(&query);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.list_settled(read, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::More { query } => {
                    let fut = data.more(&query);
                    let cwd = query.cwd;
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.more_settled(&cwd, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Uses { detail, cwd, hash } => {
                    let fut = data.uses(&cwd, &hash);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.uses_settled(detail, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Delete { detail, cwd, hash } => {
                    let fut = data.delete(&cwd, &hash);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.delete_settled(detail, ok))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Navigate(url) => cx.emit(AssetsEvent::Navigate(url)),
            }
        }
    }

    /// Types into the search field (as the user would).
    pub fn search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_search(window, cx);
        if let Some((s, _)) = &self.search {
            let text = text.to_owned();
            s.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        let text = text.to_owned();
        self.act(|p| p.set_query(&text), cx);
    }

    fn ensure_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted.is_none() {
            self.search = None;
            return;
        }
        if self.search.is_some() {
            return;
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("hash prefix or session id"));
        let sub = cx.subscribe(&input, |this: &mut Self, input, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                let text = input.read(cx).value().to_string();
                this.act(|p| p.set_query(&text), cx);
            }
        });
        self.search = Some((input, sub));
    }

    /// Starts the load of the images near the visible rows (and the open
    /// detail's), as `loading="lazy"` does, and forgets those far from them:
    /// a hash names its content, so asking again gives the same picture.
    fn ensure_thumbs(&mut self, cols: usize, window: &mut Window, cx: &mut Context<Self>) {
        let scrolled = -f32::from(
            scroll::area_handle("assets-body-scroll", window, cx)
                .offset()
                .y,
        );
        // A view of the window's height, which is a little more than the list's.
        let vp = window.viewport_size();
        let (width, height) = (f32::from(vp.width), f32::from(vp.height));
        let row = (width.min(1152.) - 32. + TILE_GAP) / cols as f32;
        let near = |i: usize, views: f32| {
            let top = 16. + (i / cols) as f32 * row;
            top + row >= scrolled - views * height && top <= scrolled + (1. + views) * height
        };
        let Some(m) = &self.mounted else {
            return;
        };
        let (p, generation) = (&m.page, m.generation);
        let cwd = p.cwd().to_owned();
        let images = |views: f32| {
            let (near, cwd) = (&near, &cwd);
            let of = move |(i, a): (usize, &AssetRow)| {
                (a.is_image() && near(i, views)).then(|| (a.effective_cwd(cwd), a.hash.clone()))
            };
            p.items.iter().enumerate().filter_map(of)
        };
        let detail = p.detail.as_ref().filter(|d| d.asset.is_image());
        let detail = detail.map(|d| (d.cwd.clone(), d.asset.hash.clone()));
        let want: Vec<_> = images(1.).chain(detail.clone()).collect();
        let keep: HashSet<_> = images(2.).chain(detail.clone()).collect();
        self.thumbs.retain(|key, _| keep.contains(key));
        self.detail_picture = match detail.and_then(|key| self.thumbs.get(&key)) {
            Some(Thumb::Ready(picture)) => Some(picture.full(cx)),
            _ => None,
        };
        for key in want {
            if self.thumbs.contains_key(&key) {
                continue;
            }
            self.thumbs.insert(key.clone(), Thumb::Loading);
            let fut = self.data.image(&key.0, &key.1);
            cx.spawn(async move |this, cx| {
                let got = fut.await;
                this.update(cx, |this, cx| {
                    // Left meanwhile, or scrolled far away.
                    if this.mounted.as_ref().map(|m| m.generation) != Some(generation)
                        || !this.thumbs.contains_key(&key)
                    {
                        return;
                    }
                    let thumb = got
                        .and_then(|(bytes, ty)| {
                            let image = Arc::new(Image::from_bytes(image_format(&ty)?, bytes));
                            Some(Picture::open(image, TILE, cx))
                        })
                        .map_or(Thumb::Broken, Thumb::Ready);
                    this.thumbs.insert(key, thumb);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }
}

// ---- colors and small pieces ------------------------------------------------

#[derive(Clone, Copy)]
struct Colors {
    background: Rgba,
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            background: p.background,
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }
}

/// The header's `text-xs` line (page.tsx:39, U12d4): Chat, the `·`, the
/// title, the count, "loading…" and the error on 16 px, 9.5 px down the 36
/// px header; Re-index (`border px-2 py-0.5`) 22 px, 6.5 down.
const HEADER_LINE: f32 = 16.;
/// The header's ScopeToggle line (ScopeToggle.tsx:36, U12d4). Its
/// `text-[10px]` sets no line, so it keeps the header's `text-xs` one, a
/// unitless `calc(1 / 0.75)`: 13.33 px at 10 px, not the 16 px of the
/// header's other text (Chromium: the radios 17.33 px, the toggle 23.33,
/// 5.83 down). GPUI snaps a text's line to the device pixel before layout,
/// so 13.33 would be a 13.5 px line at 2x, and the toggle would draw 0.5 px
/// taller and higher than Chromium paints it. A 13 px line draws Chromium's
/// edges at 2x and 1x: the radios at 9..26 in the header, the toggle at
/// 6..29 (as Memory's, U13f7).
const TOGGLE_LINE: f32 = 13.;

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

fn tooltip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text).build(window, cx)
}

/// A clickable element with a test selector.
fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// A test selector on a plain element.
fn tag(d: Div, selector: impl Into<String>) -> Div {
    let selector = selector.into();
    d.debug_selector(move || selector.clone())
}

fn upper(s: &str) -> SharedString {
    s.to_uppercase().into()
}

/// A tile's accessible name: its `<button>`'s content (FileGrid.tsx:33-63),
/// the `<img alt>` (the hash's first 8 characters) or the media type, then
/// the strip's hash and size (in the DOM while it is transparent).
pub fn tile_name(asset: &AssetRow) -> String {
    let lead = if asset.is_image() {
        asset.short_hash(8)
    } else {
        asset.media_type.clone()
    };
    format!(
        "{lead} {} {}",
        asset.short_hash(8),
        fmt_size(asset.size_bytes)
    )
}

// ---- the page -----------------------------------------------------------------

impl Render for AssetsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_search(window, cx);
        let cols = columns(f32::from(window.viewport_size().width));
        self.ensure_thumbs(cols.into(), window, cx);
        if self.focus_detail {
            self.focus_detail = false;
            self.focus.focus(window, cx);
        }
        // The delete `confirm()`, with the ids the page's own dialog had.
        let confirm = self
            .page()
            .and_then(|p| p.detail.as_ref())
            .filter(|d| d.confirm)
            .map(|_| Spec::confirm(DELETE_CONFIRM, Ids::page("assets", "confirm")));
        claudius_dialog::sync(&mut self.dialog, confirm, window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("assets-screen")
            .debug_selector(|| "assets-screen".into())
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS);
        let Some(m) = &self.mounted else {
            return root;
        };
        let p = &m.page;
        let header = self.header(p, &c, cx);
        let filters = self.filters(p, &c, cx);
        let note = (p.ia_scope() == IaScope::Account).then(|| account_note(&c));
        let mut inner = div()
            .mx_auto()
            .w_full()
            .max_w(px(1152.))
            .px(px(16.))
            .py(px(16.))
            .flex()
            .flex_col()
            .child(self.grid(p, cols, &c, cx));
        if p.has_more() {
            let panel = h(c.panel);
            inner = inner.child(
                div().mt(px(16.)).flex().justify_center().child(
                    hit("assets-load-more")
                        // page.tsx:100: `<button>Load more`.
                        .pressable(Role::Button, "Load more", c.accent)
                        .on_click(cx.listener(|this, _, _, cx| this.act(AssetsPage::load_more, cx)))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(panel))
                        .child("Load more")
                        .a11y(),
                ),
            );
        }
        // A tile or "Load more" that Tab focuses is scrolled into view
        // (U22k2a), as a browser does in the TS's `overflow-auto` body.
        let body_scroll = scroll::area_handle("assets-body-scroll", window, cx);
        let body = div()
            .id("assets-body")
            .debug_selector(|| "assets-body".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scroll_focus_into_view(&body_scroll)
            .child(inner);
        let detail = p.detail.as_ref().map(|d| self.detail(d, window, cx));
        let confirm = self.confirm(cx);
        root.child(header)
            .child(filters)
            .children(note)
            .child(body)
            .children(detail)
            .children(confirm)
    }
}

/// The Account scope's line (page.tsx:86).
fn account_note(c: &Colors) -> Div {
    div()
        .debug_selector(|| "assets-account-note".into())
        .flex()
        .flex_none()
        .flex_wrap()
        .items_baseline()
        .border_b_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 30.))
        .px(px(16.))
        .py(px(6.))
        .text_size(px(11.))
        .text_color(h(c.muted))
        .child(
            "Local to this machine. Nothing is uploaded \u{2014} these are the files Claudius has \
             indexed from\u{a0}",
        )
        .child(
            tag(div(), "assets-account-note-path")
                .font_family(fonts::MONO)
                .child("~/.claude/projects/"),
        )
        .child(".")
}

impl AssetsScreen {
    fn header(&self, p: &AssetsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let side = p.ia_scope();
        let toggle_side = |s: IaScope, cx: &mut Context<Self>| {
            let on = side == s;
            hit(format!("assets-scope-{}", s.label().to_lowercase()))
                // ScopeToggle.tsx:43-70: `role="radio" aria-checked`.
                .pressable(Role::RadioButton, s.label(), c.accent)
                .toggle(on)
                .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_ia_scope(s), cx)))
                .rounded(px(4.))
                .px(px(8.))
                .py(px(2.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(on, |d| d.bg(panel).text_color(fg).shadow_sm())
                .when(!on, |d| {
                    d.text_color(muted).hover(move |d| d.text_color(fg))
                })
                .child(s.label())
                .a11y()
        };
        let toggle = hit("assets-scope-toggle")
            // ScopeToggle.tsx:32-42: `role="radiogroup"` labelled by its
            // `sr-only` "Scope".
            .role(Role::RadioGroup)
            .aria_label("Scope")
            .ml(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(panel_2)
            .p(px(2.))
            // ScopeToggle.tsx:36: `text-[10px]`, on the header's line
            // (U12d4).
            .text_size(px(10.))
            .line_height(px(TOGGLE_LINE))
            .child(toggle_side(IaScope::Workspace, cx))
            .child(toggle_side(IaScope::Account, cx))
            .a11y();
        // page.tsx:39: `flex h-9 items-center gap-3 border-b px-4
        // text-xs`, its text on `text-xs`'s 16 px line (U12d4).
        div()
            .debug_selector(|| "assets-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(panel)
            .px(px(16.))
            .text_size(px(12.))
            .line_height(px(HEADER_LINE))
            .child(
                hit("assets-chat-link")
                    // page.tsx:40: `<Link href="/">… Chat`.
                    .pressable(Role::Link, "Chat", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.chat_link(), cx)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .a11y(),
            )
            .child(tag(div(), "assets-dot").opacity(0.5).child("\u{b7}"))
            .child(icon("Image", 14., muted))
            .child(
                tag(div(), "assets-title")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Assets"),
            )
            .child(toggle)
            .child(
                tag(div(), "assets-count")
                    .flex_none()
                    .text_color(muted)
                    .child(format!("({})", p.items.len())),
            )
            .when(p.loading, |d| {
                d.child(
                    tag(div(), "assets-loading")
                        .flex_none()
                        .text_color(muted)
                        .child("loading\u{2026}"),
                )
            })
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    tag(div(), "assets-error")
                        .min_w_0()
                        .truncate()
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .child(
                hit("assets-reindex")
                    // page.tsx:53-59: `<button title=…>… Re-index`.
                    .pressable(Role::Button, "Re-index", c.accent)
                    .aria_description(REINDEX_TITLE)
                    .on_click(cx.listener(|this, _, _, cx| this.act(AssetsPage::reindex, cx)))
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(panel_2)
                    .px(px(8.))
                    .py(px(2.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel))
                    .tooltip(tooltip(REINDEX_TITLE))
                    .child(icon("RefreshCw", 12., fg))
                    .child("Re-index")
                    .a11y(),
            )
    }

    /// The type buttons and the search (page.tsx:60).
    fn filters(&self, p: &AssetsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let mut bar = div()
            .debug_selector(|| "assets-filters".into())
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(16.))
            .py(px(8.))
            .text_size(px(12.));
        for t in TypeFilter::ORDER {
            let on = p.type_filter == t;
            bar = bar.child(
                hit(format!("assets-type-{}", t.as_str()))
                    // page.tsx:64-75: `<button>{t}`, with no pressed state.
                    .pressable(Role::Button, t.as_str(), c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_type(t), cx)))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .px(px(8.))
                    .py(px(4.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(h(c.panel_2)))
                    .when(!on, |d| {
                        d.bg(h(c.panel))
                            .text_color(muted)
                            .hover(move |d| d.text_color(fg))
                    })
                    .child(t.as_str())
                    .a11y(),
            );
        }
        let search = self.search.as_ref().map(|(s, _)| s.clone());
        bar.child(
            div()
                .debug_selector(|| "assets-search".into())
                .ml_auto()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(22.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel_2))
                .px(px(8.))
                .child(icon("Search", 12., muted))
                .when_some(search, |d, s| {
                    // `w-56` on the bar's `text-xs` line (U21p13n).
                    d.child(div().w(px(224.)).child(TextBox::XS.bare(Input::new(&s))))
                }),
        )
    }

    /// `FileGrid` (FileGrid.tsx:19).
    fn grid(&self, p: &AssetsPage, cols: u16, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        if p.items.is_empty() {
            return tag(div(), "assets-empty")
                .rounded(px(8.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel, 40.))
                .px(px(16.))
                .py(px(48.))
                .text_center()
                .text_size(px(14.))
                .text_color(h(c.muted))
                .child("No files yet \u{2014} paste or drop images into a chat to see them here.")
                .into_any_element();
        }
        let mut grid = tag(div(), "assets-grid")
            .grid()
            .grid_cols(cols)
            .gap(px(TILE_GAP));
        for (i, asset) in p.items.iter().enumerate() {
            grid = grid.child(self.tile(p, i, asset, c, cx));
        }
        grid.into_any_element()
    }

    fn tile(
        &self,
        p: &AssetsPage,
        index: usize,
        asset: &AssetRow,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = asset.key();
        let muted = h(c.muted);
        let accent = a(c.accent, 40.);
        let tile_inner = inner_radius(px(6.), px(1.));
        let content = if asset.is_image() {
            let cwd = asset.effective_cwd(p.cwd());
            match self.thumb(&cwd, &asset.hash) {
                Some(Thumb::Ready(image)) => image
                    .img()
                    .size_full()
                    .rounded(tile_inner)
                    .object_fit(ObjectFit::Cover)
                    .with_fallback({
                        let asset = asset.clone();
                        move || broken(&asset, muted)
                    })
                    .into_any_element(),
                Some(Thumb::Broken) => broken(asset, muted),
                _ => div().size_full().into_any_element(),
            }
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .text_color(muted)
                .child(icon(
                    if asset.is_pdf() { "FileText" } else { "File" },
                    32.,
                    muted,
                ))
                .child(
                    tag(div(), format!("assets-tile-type-{index}"))
                        .font_family(fonts::MONO)
                        .text_size(px(10.))
                        .child(asset.media_type.clone()),
                )
                .into_any_element()
        };
        let hovered = self.hovered.as_deref() == Some(key.as_str());
        let strip = hovered.then(|| {
            tag(div(), format!("assets-strip-{index}"))
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .rounded_b(tile_inner)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.))
                .px(px(8.))
                .py(px(4.))
                .text_size(px(10.))
                .text_color(h(step("white")))
                .bg(linear_gradient(
                    0.,
                    linear_color_stop(a(step("black"), 70.), 0.),
                    linear_color_stop(a(step("black"), 0.), 1.),
                ))
                .child(
                    tag(div(), format!("assets-strip-hash-{index}"))
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .child(asset.short_hash(8)),
                )
                .child(
                    tag(div(), format!("assets-strip-size-{index}"))
                        .flex_none()
                        .child(fmt_size(asset.size_bytes)),
                )
        });
        let hover_key = key.clone();
        // The ring goes around a tile its thumbnail covers, and inside the
        // edge of one that shows its own surface (a file, a broken or
        // loading image).
        let covered = asset.is_image()
            && matches!(
                self.thumb(&asset.effective_cwd(p.cwd()), &asset.hash),
                Some(Thumb::Ready(_))
            );
        let ring = if covered {
            Ring::from(c.accent).outer()
        } else {
            Ring::from(c.accent)
        };
        hit(format!("assets-tile-{index}"))
            // FileGrid.tsx:33-63: a `<button>` named by its content.
            .pressable(Role::Button, tile_name(asset), ring)
            .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)))
            .relative()
            .flex()
            .flex_col()
            .aspect_square()
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .cursor_pointer()
            .hover(move |d| d.border_color(accent))
            .child(content)
            .children(strip)
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if *on {
                    this.set_hovered(Some(hover_key.clone()), cx);
                } else if this.hovered.as_deref() == Some(hover_key.as_str()) {
                    this.set_hovered(None, cx);
                }
            }))
            .a11y()
            .into_any_element()
    }

    /// `FileDetail` (FileDetail.tsx:59) in the `Overlay` frame.
    fn detail(&self, d: &Detail, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = Colors::of(self.theme);
        let muted = h(c.muted);
        let weak = cx.entity().downgrade();
        let on_close: claudius_overlays::view::frame::Handler = Rc::new(move |_, cx| {
            weak.update(cx, |this, cx| this.act(AssetsPage::close, cx))
                .ok();
        });
        let props = FrameProps::with_width(760.);
        let vp = window.viewport_size();
        let panel_w = props.panel_width(f32::from(vp.width));
        let vh = f32::from(vp.height);
        let asset = &d.asset;
        // The left cell: `grid-cols-[1fr_220px] gap-4 px-4` in the panel.
        let left_w = (panel_w - 2. - 32. - 16. - 220. - 2.).max(80.);
        let hash = asset.hash.clone();
        let broken = move || {
            div()
                .debug_selector(|| "asset-detail-broken".into())
                .p(px(8.))
                .text_size(px(12.))
                .text_color(muted)
                .child(hash.clone())
                .into_any_element()
        };
        let preview = if asset.is_image() {
            match self.thumb(&d.cwd, &asset.hash) {
                Some(Thumb::Ready(image)) => self
                    .detail_picture
                    .as_ref()
                    .unwrap_or(image)
                    .img()
                    .w(px(left_w))
                    .max_h(px(vh * 0.6))
                    .rounded(inner_radius(px(6.), px(1.)))
                    .object_fit(ObjectFit::Contain)
                    .with_fallback(broken)
                    .into_any_element(),
                Some(Thumb::Broken) => broken(),
                _ => div().h(px(120.)).into_any_element(),
            }
        } else {
            let open = AssetsEvent::Open {
                cwd: d.cwd.clone(),
                hash: asset.hash.clone(),
                media_type: asset.media_type.clone(),
            };
            let panel_2 = h(c.panel_2);
            div()
                .p(px(24.))
                .flex()
                .justify_center()
                .child(
                    hit("asset-open")
                        // FileDetail.tsx:72-79: `<a href target="_blank">Open`.
                        .pressable(Role::Link, "Open", c.accent)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(open.clone())))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel))
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(panel_2))
                        .child("Open")
                        .child(icon("ExternalLink", 12., h(c.foreground)))
                        .a11y(),
                )
                .into_any_element()
        };
        let row = |label: &str, value: AnyElement| {
            tag(
                div(),
                format!("asset-row-{}", label.to_lowercase().replace(' ', "-")),
            )
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .w(px(80.))
                    .flex_none()
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(upper(label)),
            )
            .child(div().flex_1().min_w_0().child(value))
        };
        let text = |s: String| div().child(s).into_any_element();
        let tz = Local;
        let mut dl = div()
            .debug_selector(|| "asset-meta".into())
            .w(px(220.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(11.))
            .child(row(
                "Hash",
                tag(div(), "asset-hash")
                    .font_family(fonts::MONO)
                    .child(asset.hash.clone())
                    .into_any_element(),
            ))
            .child(row("Type", text(asset.media_type.clone())))
            .child(row("Size", text(fmt_size(asset.size_bytes))));
        match asset.dimensions() {
            Dimensions::Row(v) => dl = dl.child(row("Dimensions", text(v))),
            Dimensions::Zero => dl = dl.child(tag(div(), "asset-dimensions-zero").child("0")),
            Dimensions::None => {}
        }
        dl = dl
            .child(row(
                "First seen",
                text(locale_string(&tz, asset.first_seen_ms)),
            ))
            .child(row(
                "Last seen",
                text(locale_string(&tz, asset.last_seen_ms)),
            ))
            .child(row(
                "Uses",
                text(claudius_agent::js::number_to_string(asset.uses)),
            ));
        let top = div()
            .flex()
            .gap(px(16.))
            .px(px(16.))
            .py(px(16.))
            .child(
                tag(div(), "asset-preview")
                    .w(px(left_w + 2.))
                    .flex_none()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 40.))
                    .child(preview),
            )
            .child(dl);
        let uses_scroll = scroll::area_handle("asset-uses-scroll", window, cx);
        let uses = self.uses(d, &uses_scroll, &c, cx);
        let red = step("red-500");
        let delete_label = if d.deleting {
            "Deleting\u{2026}"
        } else {
            "Delete from gallery"
        };
        let footer = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .rounded_b(inner_radius(px(12.), px(1.)))
            .bg(a(c.panel_2, 50.))
            .px(px(16.))
            .py(px(12.))
            .child(
                hit("asset-delete")
                    // FileDetail.tsx:129-135: `<button disabled={deleting}>`.
                    .pressable(Role::Button, delete_label, c.accent)
                    .when(!d.deleting, |b| {
                        b.on_click(
                            cx.listener(|this, _, _, cx| this.act(AssetsPage::ask_delete, cx)),
                        )
                    })
                    .when(d.deleting, |b| b.tab_stop(false))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(red, 30.))
                    .bg(a(red, 10.))
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .text_color(h(step("red-300")))
                    .when(d.deleting, |d| d.opacity(0.4))
                    .when(!d.deleting, |d| {
                        d.cursor_pointer().hover(move |d| d.bg(a(red, 20.)))
                    })
                    .child(icon("Trash2", 12., h(step("red-300"))))
                    .child(delete_label)
                    .a11y_disabled(d.deleting),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(
                        "Conversations that included this file are unaffected \u{2014} only the \
                         gallery entry and the local dedup blob are removed.",
                    ),
            );
        let frame = Overlay::new(
            "asset-detail",
            props,
            claudius_overlays::view::style::Colors::of(self.theme),
            on_close,
        )
        .title(asset.title())
        .subtitle(asset.subtitle())
        .track_focus(&self.focus)
        .child(top)
        .child(uses)
        .child(footer)
        .render(window, cx);
        deferred(frame).with_priority(1).into_any_element()
    }

    /// The uses list (FileDetail.tsx:102).
    fn uses(
        &self,
        d: &Detail,
        scroll: &gpui_kit::ScrollHandle,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let panel_2 = h(c.panel_2);
        let list: AnyElement = match &d.uses {
            None => tag(div(), "asset-uses-loading")
                .text_size(px(11.))
                .text_color(muted)
                .child("Loading\u{2026}")
                .into_any_element(),
            Some(u) if u.is_empty() => tag(div(), "asset-uses-empty")
                .text_size(px(11.))
                .italic()
                .text_color(muted)
                .child("No usage records (may have been ingested without a session reference).")
                .into_any_element(),
            Some(u) => {
                let tz = Local;
                let mut ul = div()
                    .id("asset-uses")
                    .debug_selector(|| "asset-uses".into())
                    .flex()
                    .flex_col()
                    .max_h(px(192.))
                    .overflow_y_scroll()
                    // The same for a use's link (FileDetail.tsx:106,
                    // `max-h-48 overflow-auto`).
                    .scroll_focus_into_view(scroll);
                for (i, row) in u.iter().enumerate() {
                    ul = ul.child(
                        hit(format!("asset-use-{i}"))
                            // FileDetail.tsx:113-122: a `<Link>` named by
                            // its two spans.
                            .pressable(
                                Role::Link,
                                format!("{} {}", row.short_session(), row.detail(&tz)),
                                c.accent,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.act(|p| p.open_use(i), cx)),
                            )
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .gap(px(8.))
                            .px(px(4.))
                            .py(px(2.))
                            .text_size(px(11.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(panel_2))
                            .child(
                                tag(div(), format!("asset-use-session-{i}"))
                                    .font_family(fonts::MONO)
                                    .child(row.short_session()),
                            )
                            .child(div().text_color(muted).child(row.detail(&tz)))
                            .a11y(),
                    );
                }
                ul.into_any_element()
            }
        };
        div()
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 30.))
            .px(px(16.))
            .py(px(12.))
            .child(
                tag(div(), "asset-uses-heading")
                    .mb(px(8.))
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(upper(&appears_in(d.uses.as_deref()))),
            )
            .child(list)
    }

    /// The delete `confirm()` (`claudius-dialog`).
    fn confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            this.act(|p| p.answer_delete(answer.ok()), cx)
        }))
    }
}

/// A broken `<img>`: its alt text (the hash's first 8 characters).
fn broken(asset: &AssetRow, muted: Hsla) -> AnyElement {
    div()
        .size_full()
        .p(px(4.))
        .flex()
        .items_start()
        .gap(px(4.))
        .text_size(px(11.))
        .text_color(muted)
        .child(icon("Image", 12., muted))
        .child(asset.short_hash(8))
        .into_any_element()
}
