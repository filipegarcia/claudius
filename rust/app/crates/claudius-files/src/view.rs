//! [`FilesScreen`]: the Files page on screen over a [`FilesData`]. The
//! shell keeps one, tells it the route ([`FilesScreen::sync_route`], each
//! frame) and draws it as the content area on `/<ws>/files`; it asks the
//! shell for URL replaces, links and `localStorage` writes with
//! [`FilesEvent`]s.
//!
//! The layout is page.tsx's: the header (← Chat, the workspace's root, the
//! extra roots' badge, the filename search, new file / folder), the error
//! line, the tree column (one tree, or a group per root, page.tsx:397-473)
//! and the pane (page.tsx:475-588: the file's bar with rename / delete /
//! Save, the read-only notice, the highlighted editor or the binary
//! placeholder). `prompt()` and `confirm()` are `claudius-dialog`'s
//! in-window dialog, with the browser's keys (Escape, Enter, Tab, the
//! prompt's default selected).
//!
//! The React page has FindInFile and FindInFolder but renders neither; the
//! native page mounts them where their docs say: ⌘F (or the bar's search
//! button) opens find in file over the editor, and ⌘⇧F, the header's
//! folder-search button or a folder's context menu opens find in folder in
//! place of the pane. A binary image shows its picture (the route's
//! `serve=1`, as the chat's previews) where the TS shows the placeholder.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, Live, LongList, Message, Messages as _, Pressable as _, Role,
    Rows, area_handle,
};
use claudius_context_menu::MenuKeys as _;
use claudius_gpui_theme::motion::spinning;
use claudius_gpui_theme::picture::{Picture, picture_format};
use claudius_gpui_theme::tab_text::tab_text;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{
    Editor, EditorState, Escape as InputEscape, Input, InputEvent, InputState, Position,
    RopeExt as _,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ContentMask, Context, Div, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, Image, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, ParentElement as _, PictureFit, Pixels, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Window, anchored,
    canvas, deferred, div, fill, point, px, size,
};

use claudius_dialog::{Ids, Look, PageDialog, Spec};

use crate::data::{FilesData, NewKind};
use crate::model::{
    Answer, Busy, Call, Dialog, Effect, FilesPage, FindInFolder, Pane, Request, TreeBody, TreeRow,
    Unsaved,
};
use crate::rules::{self, ContentMatch, KeyEvent};

gpui_kit::actions!(files, [OpenFind, OpenFolderFind, Dismiss]);

/// The screen's key context.
pub const CONTEXT: &str = "FilesScreen";
/// The context menu's, inside it: the focus is on one of its items.
const MENU_CONTEXT: &str = "FilesMenu";
/// The context menu's `w-56`, and an item's height: `text-xs` (a 16 px
/// line) in `py-1.5` (FilePathContextMenu.tsx:119, :127).
const MENU_WIDTH: f64 = 224.;
const MENU_ITEM_HEIGHT: f64 = 28.;

/// ⌘F / Ctrl+F find in file, ⌘⇧F / Ctrl+Shift+F find in folder, Escape
/// closes the menu, the dialog or a find panel.
pub fn bind(cx: &mut App) {
    let (find, folder) = if cfg!(target_os = "macos") {
        ("cmd-f", "cmd-shift-f")
    } else {
        ("ctrl-f", "ctrl-shift-f")
    };
    cx.bind_keys([
        KeyBinding::new(find, OpenFind, Some(CONTEXT)),
        KeyBinding::new(folder, OpenFolderFind, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
    ]);
}

/// What the page asks of the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesEvent {
    /// `router.replace(url)`.
    ReplaceUrl(String),
    /// A link (`<Link href>`): open the URL.
    OpenUrl(String),
    /// `localStorage.setItem` (`None`: `removeItem`).
    Store { key: String, value: Option<String> },
}

impl EventEmitter<FilesEvent> for FilesScreen {}

impl Focusable for FilesScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What the shell tells the screen each frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteInfo {
    /// Whether the route is the Files page.
    pub on_files: bool,
    /// The route's workspace while the list holds it (`routeWorkspace`,
    /// U21p6b11): its id and root path; `None` once the list drops it.
    pub workspace: Option<(String, String)>,
    /// The workspace list's stamp (U21p6b12): a new one, under the same
    /// workspace, is a new `active` object (any change to any entry swaps
    /// `useWorkspaces`' `items`), which reads the roots again
    /// ([`FilesPage::list_changed`]).
    pub list: u64,
    pub root: Option<String>,
    pub path: Option<String>,
    /// CC 2.1.335: optional 1-based `?line=` from a chat `path:line` link.
    pub line: Option<u32>,
    /// `localStorage`'s last-open entry for the workspace.
    pub last_open: Option<String>,
    pub theme: ThemeName,
}

/// Painted geometry and colors of the linked-line band
/// (`files-highlighted-line-band`, CC 2.1.335), exposed for tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightBandLayout {
    pub bounds: Bounds<Pixels>,
    pub border_width: Pixels,
    pub fill: Hsla,
    pub border: Hsla,
}

/// The palette's colors.
#[derive(Clone, Copy)]
struct Colors {
    background: Hsla,
    foreground: Hsla,
    panel: Hsla,
    panel_2: Hsla,
    border: Hsla,
    muted: Hsla,
    accent: Hsla,
    accent_raw: Rgba,
    panel_2_raw: Rgba,
}

impl Colors {
    fn of(name: ThemeName) -> Colors {
        let p = Tokens::of(name).palette;
        Colors {
            background: hsla(p.background),
            foreground: hsla(p.foreground),
            panel: hsla(p.panel),
            panel_2: hsla(p.panel_2),
            border: hsla(p.border),
            muted: hsla(p.muted),
            accent: hsla(p.accent),
            accent_raw: p.accent,
            panel_2_raw: p.panel_2,
        }
    }
}

/// A Tailwind step at an opacity (`bg-red-500/10`).
fn tw(name: &str, pct: f64) -> Hsla {
    let c = tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"));
    if pct >= 100. {
        hsla(c)
    } else {
        hsla(color::with_opacity(c, pct))
    }
}

fn alpha(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn icon(react: &str, size: f32, color: Hsla) -> Icon {
    let name = icons::icon(react).unwrap_or_else(|| panic!("{react} is a mapped icon"));
    Icon::new(name).size(px(size)).text_color(color)
}

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn sel(s: impl Into<String>) -> impl Fn() -> String {
    let s = s.into();
    move || s.clone()
}

/// A search box, `py-1 pl-8 pr-7 [font-mono] text-xs` on `bg` (page.tsx:380,
/// FindInFolder.tsx:174), in its `relative` wrapper (U21p13n, U21p13n3):
/// `input` drawn as the TS's `<input>`, the text `pl-8` (33 px in) and
/// clear of the `pr-7`; its `Search` icon a sibling, `pointer-events-none
/// absolute left-2.5 top-1/2 -translate-y-1/2` (10 px from the box's edge,
/// 6 down, no hitbox, so a press reaches the box). `disabled` is the page's
/// `disabled={!wsId}` with `disabled:opacity-40`: the box dims as a whole,
/// the icon outside it doesn't. The clear button, while the box holds text,
/// is the page's ([`clear_button`]).
fn search_box(
    selector: &'static str,
    input: Input,
    look: TextBox,
    bg: Hsla,
    disabled: bool,
    c: &Colors,
) -> Div {
    let look = look.pad(0., 4.);
    div()
        .debug_selector(sel(selector))
        .relative()
        .w_full()
        .child(
            look.framed_or_disabled(input, c.border, bg, c.foreground, disabled, 0.4)
                .pl(px(32.))
                .pr(px(28.)),
        )
        .child(
            div()
                .debug_selector(sel(format!("{selector}-icon")))
                .absolute()
                .left(px(10.))
                .top(px((look.height() - SEARCH_ICON) / 2.))
                .size(px(SEARCH_ICON))
                .child(icon("Search", SEARCH_ICON, c.muted)),
        )
}

/// The search icon: `h-3.5 w-3.5`.
const SEARCH_ICON: f32 = 14.;

/// A search box's clear button (page.tsx:381-390, FindInFolder.tsx:177-186):
/// `absolute right-1.5 top-1/2 flex h-5 w-5 -translate-y-1/2 rounded`, 6 px
/// from the box's right edge and 3 down, named by its `aria-label` ("Clear
/// search"), its `title` the tooltip (and the description where it says
/// otherwise); its `X` (`h-3 w-3`) takes the button's colour, muted, the
/// foreground on hover. Not gpui-component's `cleanable` button, which
/// sits on the box's own 10 px end padding.
fn clear_button(id: &'static str, title: &'static str, c: &Colors) -> gpui_kit::Stateful<Div> {
    let fg = c.foreground;
    div()
        .id(id)
        .debug_selector(sel(id))
        .pressable(Role::Button, "Clear search", c.accent)
        .when(title != "Clear search", |d| d.aria_description(title))
        .absolute()
        .right(px(6.))
        .top(px((TextBox::XS.pad(0., 4.).height() - 20.) / 2.))
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .text_color(c.muted)
        .hover(move |d| d.text_color(fg))
        .cursor_pointer()
        .tooltip(tooltip(title.into()))
        .child(Icon::new(icons::icon("X").expect("X is a mapped icon")).size(px(12.)))
}

/// An icon button (`h-6 w-6 rounded`).
fn icon_button(id: impl Into<String>, c: &Colors) -> gpui_kit::Stateful<Div> {
    icon_button_over(id, c.panel_2)
}

/// An icon button with its own hover background.
fn icon_button_over(id: impl Into<String>, hover: Hsla) -> gpui_kit::Stateful<Div> {
    let id = id.into();
    div()
        .id(ElementId::Name(id.clone().into()))
        .debug_selector(sel(id))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(4.))
        .hover(move |d| d.bg(hover))
}

/// A row of find in folder's results; `line`: with the line that ends a file.
enum ResultRow {
    File {
        rel: String,
        hits: usize,
        open: bool,
        line: bool,
    },
    Hit {
        hit: usize,
        line: bool,
    },
}

#[derive(Default)]
struct FolderResults {
    /// [`FindInFolder::revision`].
    revision: u64,
    files: usize,
    rows: Vec<ResultRow>,
    table: Rc<Rows>,
}

impl FolderResults {
    fn new(f: &FindInFolder) -> Self {
        let grouped = f.grouped();
        let files = grouped.len();
        let mut rows = Vec::new();
        for (n, (rel, hits)) in grouped.into_iter().enumerate() {
            let (open, under) = (!f.collapsed.contains(&rel), n + 1 < files);
            let count = hits.len();
            rows.push(ResultRow::File {
                rel,
                hits: count,
                open,
                line: under && !open,
            });
            if open {
                rows.extend(hits.into_iter().enumerate().map(|(k, hit)| ResultRow::Hit {
                    hit,
                    line: under && k + 1 == count,
                }));
            }
        }
        let table = Rows::new(rows.iter().map(|r| {
            // `py-1` or `py-0.5` around a 16 px line.
            let (key, height, line) = match r {
                ResultRow::File { rel, line, .. } => (format!("file-{rel}"), 24., *line),
                ResultRow::Hit { hit, line } => (format!("hit-{hit}"), 20., *line),
            };
            (key.into(), px(height + if line { 1. } else { 0. }))
        }));
        FolderResults {
            revision: f.revision(),
            files,
            rows,
            table: Rc::new(table),
        }
    }
}

/// The Files page.
pub struct FilesScreen {
    result_rows: RefCell<Rc<FolderResults>>,
    /// Where find in folder's results are drawn.
    results: LongList,
    data: Arc<dyn FilesData>,
    page: FilesPage,
    mounted: bool,
    /// The unsaved text of the workspaces whose page isn't shown (GF294).
    kept: HashMap<String, Unsaved>,
    /// The route's workspace the page was mounted under (its key).
    route: Option<String>,
    /// The workspace list's stamp the page last saw ([`RouteInfo::list`]).
    list: u64,
    theme: ThemeName,
    focus: FocusHandle,
    search: Entity<InputState>,
    find_input: Entity<InputState>,
    folder_input: Entity<InputState>,
    /// The open `prompt()` / `confirm()`.
    dialog: Option<PageDialog>,
    editor: Option<Entity<EditorState>>,
    editor_seq: u64,
    reveal_seq: u64,
    image: Option<(u64, Picture)>,
    find_shown: bool,
    folder_shown: bool,
    editor_sub: Option<Subscription>,
    /// The tree column's scroll: a row or button Tab focuses is scrolled
    /// into view (U22k2), as a browser does in the TS's `overflow-y-auto`
    /// aside.
    aside_scroll: ScrollHandle,
    /// CC 2.1.335 (`HighlightedEditor.tsx:53`): `root:path:line` we last
    /// centered in view — scroll once per link, not on every resize/redraw.
    highlight_scrolled: Rc<RefCell<Option<String>>>,
    /// The linked-line band's last painted geometry, for tests.
    highlight_band: Rc<Cell<Option<HighlightBandLayout>>>,
    _subscriptions: Vec<Subscription>,
}

impl FilesScreen {
    pub fn new(data: Arc<dyn FilesData>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search files (incl. nested folders)")
        });
        let find_input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in file"));
        let folder_input = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![
            cx.subscribe(&search, |this: &mut Self, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let q = input.read(cx).value().to_string();
                    if q != this.page.query {
                        let fx = this.page.set_query(&q);
                        this.run(fx, cx);
                    }
                }
            }),
            cx.subscribe(
                &find_input,
                |this: &mut Self, input, ev: &InputEvent, cx| {
                    match ev {
                        // A Change that leaves the text as it was (the input
                        // emits one after Enter) isn't React's onChange.
                        InputEvent::Change => {
                            let q = input.read(cx).value().to_string();
                            if this.page.find.as_ref().is_some_and(|f| f.query == q) {
                                return;
                            }
                            this.page.set_find_query(&q);
                        }
                        InputEvent::PressEnter { shift, .. } => this.page.find_step(!shift),
                        _ => return,
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(
                &folder_input,
                |this: &mut Self, input, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        let q = input.read(cx).value().to_string();
                        let fx = this.page.set_folder_query(&q);
                        this.run(fx, cx);
                    }
                },
            ),
        ];
        FilesScreen {
            result_rows: RefCell::default(),
            results: LongList::default(),
            data,
            page: FilesPage::new(),
            mounted: false,
            kept: HashMap::new(),
            route: None,
            list: 0,
            theme: ThemeName::Dark,
            focus: cx.focus_handle(),
            search,
            find_input,
            folder_input,
            dialog: None,
            editor: None,
            editor_seq: 0,
            reveal_seq: 0,
            image: None,
            find_shown: false,
            folder_shown: false,
            editor_sub: None,
            aside_scroll: ScrollHandle::new(),
            highlight_scrolled: Rc::new(RefCell::new(None)),
            highlight_band: Rc::new(Cell::new(None)),
            _subscriptions: subs,
        }
    }

    /// The aside's (the tree's) scroll handle.
    pub fn aside_scroll(&self) -> &ScrollHandle {
        &self.aside_scroll
    }

    /// The linked-line band's last painted geometry, if drawn (CC 2.1.335).
    pub fn highlight_band(&self) -> Option<HighlightBandLayout> {
        self.highlight_band.get()
    }

    /// The page's state.
    pub fn page(&self) -> &FilesPage {
        &self.page
    }

    /// The editor, while a text file shows.
    pub fn editor(&self) -> Option<&Entity<EditorState>> {
        self.editor.as_ref()
    }

    /// The files with unsaved text, on the page shown and on those left.
    pub fn unsaved_files(&self) -> Vec<String> {
        let shown = self.page.unsaved();
        let all = shown.iter().chain(self.kept.values());
        all.map(|u| u.file.rel_path.clone()).collect()
    }

    /// Runs a handler of the page and its effects (tests, screenshots).
    pub fn act(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut FilesPage) -> Vec<Effect>) {
        let fx = f(&mut self.page);
        self.run(fx, cx);
    }

    /// The route, each frame: mounts the page on arriving (the workspace,
    /// the URL, the last-open entry), passes later URL changes, unmounts on
    /// leaving.
    pub fn sync_route(&mut self, info: RouteInfo, window: &mut Window, cx: &mut Context<Self>) {
        let route = info.workspace.as_ref().map(|(id, _)| id.clone());
        self.sync_route_under(route, info, window, cx);
    }

    /// [`Self::sync_route`] for a route (`route`, the `[workspaceId]`
    /// segment) whose workspace the page may not have, `info.workspace`:
    /// `None` once the list drops the route's (another client deleted it;
    /// the guard keeps the page, U21p6i6), as the page reads the route's
    /// entry, never `activeId` (U21p6b11). The route keys the page and
    /// makes its pathname: another id mounts a new page, while the
    /// workspace coming or going under the same route changes the mounted
    /// one in place ([`FilesPage::set_workspace`]: the open file and its
    /// draft go), as React keeps the page and only its `wsId` changes. So
    /// does a new root of the same workspace (U21p6b10: another client
    /// moved its `rootPath`), which only changes `active`
    /// (files/page.tsx:72, :137-154): the editor, the search
    /// box and the tree column's scroll stay. A new list stamp under the
    /// same workspace (U21p6b12) is a new `active` too: the roots are read
    /// again ([`FilesPage::list_changed`]), and only once when the root
    /// moved with it.
    pub fn sync_route_under(
        &mut self,
        route: Option<String>,
        info: RouteInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if info.theme != self.theme {
            self.theme = info.theme;
            cx.notify();
        }
        if self.mounted
            && (!info.on_files || self.route != route)
            && let (Some(ws), Some(unsaved)) = (self.page.ws(), self.page.unsaved())
        {
            self.kept.insert(ws.to_owned(), unsaved);
        }
        if !info.on_files {
            if self.mounted {
                self.mounted = false;
                self.route = None;
                self.page.unmount();
                self.editor = None;
                self.editor_sub = None;
                self.image = None;
                *self.highlight_scrolled.borrow_mut() = None;
                self.highlight_band.set(None);
                cx.notify();
            }
            return;
        }
        if !self.mounted || self.route != route {
            self.mounted = true;
            // A new page's aside opens at the top: the browser mounts
            // `files/page.tsx` afresh on arriving, and on another
            // workspace (a new `[workspaceId]` segment); a URL change on
            // the page keeps it (`router.replace(…, { scroll: false })`,
            // U21p6e).
            self.aside_scroll = ScrollHandle::new();
            self.editor = None;
            self.editor_sub = None;
            self.image = None;
            *self.highlight_scrolled.borrow_mut() = None;
            self.highlight_band.set(None);
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
            let kept = info
                .workspace
                .as_ref()
                .and_then(|(id, _)| self.kept.remove(id));
            let fx = self.page.mount_with_line(
                info.workspace,
                info.root,
                info.path,
                info.line,
                info.last_open.as_deref(),
                kept,
            );
            // `usePathname()`: the route's, whichever workspace is active
            // (no effect of the mount carries it yet).
            if let Some(r) = &route {
                self.page.pathname = format!("/{r}/files");
            }
            self.route = route;
            self.list = info.list;
            self.run(fx, cx);
            return;
        }
        let list_moved = std::mem::replace(&mut self.list, info.list) != info.list;
        if self.page.workspace != info.workspace {
            let fx = self.page.set_workspace(info.workspace);
            self.run(fx, cx);
        } else if list_moved {
            let fx = self.page.list_changed();
            self.run(fx, cx);
        }
        if self.page.url_root != info.root
            || self.page.url_path != info.path
            || self.page.url_line != info.line
        {
            let fx = self.page.set_url_with_line(info.root, info.path, info.line);
            self.run(fx, cx);
        }
    }

    /// Runs effects: requests and timers spawn, the rest go to the shell.
    pub fn run(&mut self, effects: Vec<Effect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                Effect::Send(call, req) => self.send(call, req, cx),
                Effect::Timer(timer, ms) => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(ms))
                            .await;
                        this.update(cx, |this, cx| {
                            let fx = this.page.timer_fired(timer);
                            this.run(fx, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Effect::ReplaceUrl(url) => cx.emit(FilesEvent::ReplaceUrl(url)),
                Effect::OpenUrl(url) => cx.emit(FilesEvent::OpenUrl(url)),
                Effect::Store { key, value } => cx.emit(FilesEvent::Store { key, value }),
            }
        }
        cx.notify();
    }

    fn send(&mut self, call: Call, req: Request, cx: &mut Context<Self>) {
        let Some(ws) = self.page.ws().map(str::to_owned) else {
            return;
        };
        let d = &self.data;
        let fut: futures::future::BoxFuture<'static, Answer> = match req {
            Request::Roots => {
                let f = d.roots(&ws);
                Box::pin(async move { Answer::Roots(f.await) })
            }
            Request::List { root, path } => {
                let f = d.list(&ws, root.as_deref(), &path);
                Box::pin(async move { Answer::Listing(f.await) })
            }
            Request::Search { root, q } => {
                let f = d.search(&ws, root.as_deref(), &q);
                Box::pin(async move { Answer::Search(f.await) })
            }
            Request::Read { root, rel } => {
                let f = d.read(&ws, &root, &rel);
                Box::pin(async move { Answer::File(f.await) })
            }
            Request::Save { root, rel, text } => {
                let f = d.save(&ws, &root, &rel, &text);
                Box::pin(async move { Answer::Done(f.await) })
            }
            Request::Delete { root, rel } => {
                let f = d.delete(&ws, &root, &rel);
                Box::pin(async move { Answer::Done(f.await) })
            }
            Request::Rename { root, rel, next } => {
                let f = d.rename(&ws, &root, &rel, &next);
                Box::pin(async move { Answer::Done(f.await) })
            }
            Request::Create { root, path, kind } => {
                let f = d.create(&ws, &root, &path, kind);
                Box::pin(async move { Answer::Done(f.await) })
            }
            Request::ContentSearch {
                root,
                folder,
                q,
                case_sensitive,
            } => {
                let f = d.content_search(&ws, &root, &folder, &q, case_sensitive);
                Box::pin(async move { Answer::ContentSearch(f.await) })
            }
            Request::Reveal { root, rel } => {
                let f = d.reveal(&ws, root.as_deref(), &rel);
                Box::pin(async move { Answer::Done(f.await) })
            }
            Request::Image { root, rel } => {
                let f = d.image(&ws, &root, &rel);
                Box::pin(async move { Answer::Image(f.await) })
            }
        };
        cx.spawn(async move |this, cx| {
            let answer = fut.await;
            this.update(cx, |this, cx| {
                let fx = this.page.answered(call, answer);
                this.run(fx, cx);
            })
            .ok();
        })
        .detach();
    }

    // ---- keeping the inputs and the editor in step ------------------------

    fn sync_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The editor: a new one for each opened file.
        if self.page.pane() == Pane::Text {
            if self.editor.is_none() || self.editor_seq != self.page.open_seq {
                self.make_editor(window, cx);
            }
        } else if self.page.open.is_none() {
            self.editor = None;
            self.editor_sub = None;
        }
        if self.page.highlight_line().is_none() || self.editor.is_none() {
            *self.highlight_scrolled.borrow_mut() = None;
            self.highlight_band.set(None);
        }
        if let (Some(editor), Some(line)) = (self.editor.clone(), self.page.pending_line.take()) {
            editor.update(cx, |s, cx| {
                s.set_cursor_position(
                    Position {
                        line: line.saturating_sub(1),
                        character: 0,
                    },
                    window,
                    cx,
                );
            });
        }
        // The image preview's decoded bytes.
        match (&self.page.image, &self.image) {
            (None, Some(_)) => self.image = None,
            (Some((bytes, ty)), cached)
                if cached
                    .as_ref()
                    .is_none_or(|(s, _)| *s != self.page.open_seq) =>
            {
                let path = self
                    .page
                    .open
                    .as_ref()
                    .map(|o| o.rel_path.clone())
                    .unwrap_or_default();
                let ext = path.rsplit('.').next().unwrap_or_default();
                self.image = picture_format(bytes, &[ty, ext]).map(|f| {
                    (
                        self.page.open_seq,
                        Picture::open(
                            Arc::new(Image::from_bytes(f, bytes.clone())),
                            PictureFit::FULL,
                            cx,
                        ),
                    )
                });
            }
            _ => {}
        }
        // Find in file: focus its input on open (FindInFile.tsx:118), and
        // put the active match in the editor's selection.
        let find_open = self.page.find.is_some();
        if find_open && !self.find_shown {
            let q = self
                .page
                .find
                .as_ref()
                .map(|f| f.query.clone())
                .unwrap_or_default();
            self.find_input.update(cx, |s, cx| {
                s.set_value(q, window, cx);
                s.focus(window, cx);
            });
        }
        if !find_open && self.find_shown {
            if let Some(e) = &self.editor {
                e.update(cx, |s, cx| s.set_selection_focus(None, cx));
            }
            self.focus_editor(window, cx);
        }
        self.find_shown = find_open;
        if let (Some(f), Some(editor)) = (&self.page.find, &self.editor)
            && f.reveal_seq != self.reveal_seq
        {
            self.reveal_seq = f.reveal_seq;
            if let Some(m) = f.mark {
                let draft = &self.page.draft;
                let range = rules::byte_offset(draft, m.start)..rules::byte_offset(draft, m.end);
                editor.update(cx, |s, cx| s.set_selected_range(range, cx));
            }
        }
        self.link_selection(window, cx);
        // Find in folder: a fresh query box on each open.
        let folder_open = self.page.folder_find.is_some();
        if folder_open && !self.folder_shown {
            let label = self
                .page
                .folder_find
                .as_ref()
                .map(|f| f.label.clone())
                .unwrap_or_default();
            self.folder_input.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.set_placeholder(format!("Search in {label}\u{2026}"), window, cx);
                s.focus(window, cx);
            });
        }
        if !folder_open && self.folder_shown {
            self.focus.focus(window, cx);
        }
        self.folder_shown = folder_open;
        // The dialog (`claudius-dialog`): focus moves in (the prompt's
        // default selected) and back to where it was; with nothing to go
        // back to, to the page.
        let was_open = self.dialog.is_some();
        let spec = self.page.dialog.as_ref().map(dialog_spec);
        claudius_dialog::sync(&mut self.dialog, spec, window, cx);
        if was_open && self.dialog.is_none() && window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
    }

    fn make_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.page.open else { return };
        let lang = rules::editor_language(&open.rel_path);
        let draft = self.page.draft.clone();
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(lang)
                .searchable(false)
                .default_value(draft)
        });
        let sub = cx.subscribe(&editor, |this: &mut Self, ed, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = ed.read(cx).value().to_string();
                let fx = this.page.edit(&v);
                this.run(fx, cx);
            }
        });
        self.editor = Some(editor);
        self.editor_sub = Some(sub);
        self.editor_seq = self.page.open_seq;
        self.reveal_seq = 0;
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.editor {
            Some(e) => e.update(cx, |s, cx| s.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
    }

    /// U12e: while find in file is open, the editor's selection (the
    /// active match after a reveal) stays painted with the focus elsewhere:
    /// in the find box, or on the page after a click on the bar's arrows.
    /// The TS leaves the textarea unfocused and counts on Chromium painting
    /// its selection (FindInFile.tsx:81-88). gpui-kit paints a selection
    /// only while its editor, or the handle given to `set_selection_focus`,
    /// has the focus, so the editor is linked to whatever has it, in the
    /// theme's selection color (`::selection`'s: the CSS has no
    /// `:window-inactive` one).
    ///
    /// A link that no longer holds (the focus moved, or the editor's
    /// context menu reset it) is set again on the next frame; closing the
    /// toolbar drops it ([`Self::sync_widgets`]) and gives the editor the
    /// focus back, so its selection shows as the real one.
    fn link_selection(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(_)) = (&self.editor, &self.page.find) else {
            return;
        };
        if editor.read(cx).has_selection_focus(window, cx) {
            return;
        }
        if let Some(focused) = window.focused(cx) {
            editor.update(cx, |s, cx| s.set_selection_focus(Some(focused), cx));
        }
    }

    // ---- handlers ---------------------------------------------------------

    fn on_dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.menu.is_some() {
            // An item the keyboard or a press focused goes away with the
            // menu: the focus goes back to the screen, so its keys go on
            // working (in the TS it falls to the body, and the page listens
            // on the document).
            if window
                .context_stack()
                .iter()
                .any(|c| c.contains(MENU_CONTEXT))
            {
                window.focus(&self.focus, cx);
            }
            self.page.close_menu();
        } else if self.page.dialog.is_some() {
            let fx = self.page.cancel_dialog();
            self.run(fx, cx);
        } else if self.page.find.is_some() {
            self.page.close_find();
        } else if self.page.folder_find.is_some() {
            self.page.close_folder_find();
        } else {
            return;
        }
        cx.notify();
    }

    /// A pressed menu item has the focus, from the keyboard or from the
    /// mouse (as Chromium focuses a pressed `<button>`, U22j2), and goes
    /// away with the menu: the focus goes back to the screen, the page's
    /// body, whose keys (⌘F, ⌘⇧F, Escape) the TS hears on the window (see
    /// [`on_dismiss`](Self::on_dismiss)).
    fn leave_menu(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    /// Types into the header's search box (tests, screenshots).
    pub fn type_search(&mut self, q: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |s, cx| s.set_value(q.to_owned(), window, cx));
        let fx = self.page.set_query(q);
        self.run(fx, cx);
    }

    /// Opens find in file and types the query (tests, screenshots).
    pub fn type_find_in_file(&mut self, q: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.page.open_find();
        self.sync_widgets(window, cx);
        self.find_input
            .update(cx, |s, cx| s.set_value(q.to_owned(), window, cx));
        self.page.set_find_query(q);
        cx.notify();
    }

    /// Opens find in folder over the root and types the query (tests,
    /// screenshots).
    pub fn type_find_in_folder(&mut self, q: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.page.open_root_folder_find();
        self.sync_widgets(window, cx);
        self.folder_input
            .update(cx, |s, cx| s.set_value(q.to_owned(), window, cx));
        let fx = self.page.set_folder_query(q);
        self.run(fx, cx);
    }

    /// Replaces the editor's text, as typing would (tests).
    pub fn type_in_editor(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_widgets(window, cx);
        if let Some(e) = &self.editor {
            e.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        }
        let fx = self.page.edit(text);
        self.run(fx, cx);
    }

    /// The dialog's text field (tests).
    pub fn set_dialog_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_widgets(window, cx);
        if let Some(d) = &self.dialog {
            d.set_text(text, window, cx);
        }
    }

    fn editor_key(&mut self, ev: &gpui_kit::KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let key = ks
            .key_char
            .clone()
            .filter(|k| k.chars().count() == 1 && !ks.modifiers.platform)
            .unwrap_or_else(|| ks.key.clone());
        let code = if ks.key.len() == 1 && ks.key.as_bytes()[0].is_ascii_alphabetic() {
            format!("Key{}", ks.key.to_ascii_uppercase())
        } else {
            String::new()
        };
        let e = KeyEvent {
            key,
            code,
            meta: ks.modifiers.platform,
            ctrl: ks.modifiers.control,
            shift: ks.modifiers.shift,
            alt: ks.modifiers.alt,
        };
        if let Some(fx) = self.page.editor_key(&e) {
            cx.stop_propagation();
            self.run(fx, cx);
        }
    }

    // ---- drawing ----------------------------------------------------------

    fn header(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.page;
        let ws = p.workspace.clone();
        let extras = p.extra_roots();
        let busy_create = p.busy == Some(Busy::Create);
        let disabled = ws.is_none() || busy_create;
        let muted = c.muted;
        div()
            .id("files-header")
            .debug_selector(sel("files-header"))
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .border_b_1()
            .border_color(c.border)
            .bg(c.panel)
            .text_size(px(12.))
            .line_height(px(16.))
            .child(
                div()
                    .id("files-back")
                    .debug_selector(sel("files-back"))
                    // page.tsx:322 `<Link href="/">`.
                    .pressable(Role::Link, "Chat", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let fx = this.page.back_to_chat();
                        this.run(fx, cx);
                    }))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(c.muted)
                    .hover({
                        let f = c.foreground;
                        move |d| d.text_color(f)
                    })
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .a11y(),
            )
            .child(div().opacity(0.5).child("\u{b7}"))
            .child(icon("FolderTree", 14., muted))
            .child(div().font_weight(FontWeight::MEDIUM).child("Files"))
            .when_some(ws.clone(), |d, (_, root)| {
                d.child(
                    div()
                        .max_w(px(240.))
                        .truncate()
                        .font_family(fonts::MONO)
                        .text_color(c.muted)
                        .child(root),
                )
            })
            .when(!extras.is_empty(), |d| {
                let title = extras
                    .iter()
                    .map(|r| r.abs_path.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                d.child(
                    div()
                        .id("files-extra-roots")
                        .debug_selector(sel("files-extra-roots"))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.panel_2)
                        .px(px(6.))
                        .text_size(px(10.))
                        .text_color(c.muted)
                        .child(rules::extra_roots_badge(extras.len()))
                        .tooltip(tooltip(title)),
                )
            })
            .child(
                div().flex().flex_1().justify_center().px(px(12.)).child(
                    div().w_full().max_w(px(448.)).child(
                        search_box(
                            "files-search",
                            // page.tsx:378.
                            Input::new(&self.search).aria_label("Search files"),
                            TextBox::XS,
                            c.panel_2,
                            ws.is_none(),
                            c,
                        )
                        .when(!self.page.query.is_empty(), |d| {
                            d.child(
                                clear_button("files-search-clear", "Clear search", c)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.type_search("", window, cx);
                                    }))
                                    .a11y(),
                            )
                        }),
                    ),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        icon_button("files-find-folder", c)
                            .pressable(Role::Button, "Find in folder", c.accent)
                            .tab_stop(ws.is_some())
                            .child(icon("FolderSearch", 14., muted))
                            .tooltip(tooltip("Find in folder".into()))
                            .when(ws.is_none(), |d| d.opacity(0.4))
                            .when(ws.is_some(), |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.page.open_root_folder_find();
                                    cx.notify();
                                }))
                            })
                            .a11y_disabled(ws.is_none()),
                    )
                    .child(
                        icon_button("files-new-file", c)
                            .pressable(Role::Button, "New file", c.accent)
                            .tab_stop(!disabled)
                            .child(icon("FilePlus", 14., muted))
                            .tooltip(tooltip("New file".into()))
                            .when(disabled, |d| d.opacity(0.4))
                            .when(!disabled, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.page.ask_create(NewKind::File);
                                    cx.notify();
                                }))
                            })
                            .a11y_disabled(disabled),
                    )
                    .child(
                        icon_button("files-new-folder", c)
                            .pressable(Role::Button, "New folder", c.accent)
                            .tab_stop(!disabled)
                            .child(icon("FolderPlus", 14., muted))
                            .tooltip(tooltip("New folder".into()))
                            .when(disabled, |d| d.opacity(0.4))
                            .when(!disabled, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.page.ask_create(NewKind::Dir);
                                    cx.notify();
                                }))
                            })
                            .a11y_disabled(disabled),
                    ),
            )
            .into_any_element()
    }

    fn tree_column(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.page;
        let body = if p.workspace.is_none() {
            div()
                .px(px(16.))
                .py(px(48.))
                .text_center()
                .text_size(px(14.))
                .text_color(c.muted)
                .child("No active workspace.")
                .into_any_element()
        } else if p.extra_roots().is_empty() {
            match p.trees.first() {
                Some(t) => self.tree(t.id, c, cx),
                None => div().into_any_element(),
            }
        } else {
            let roots = p.roots.clone().unwrap_or_default();
            let n = roots.len();
            div()
                .py(px(4.))
                .children(roots.into_iter().enumerate().map(|(i, r)| {
                    let open = p.group_open(&r.id);
                    let label = rules::root_label(&r.source, &r.abs_path).to_owned();
                    let badge = rules::source_badge(&r.source);
                    let id = r.id.clone();
                    let tree = p.trees.iter().find(|t| t.root.as_deref() == Some(&r.id));
                    let hover = c.panel_2;
                    // page.tsx:439-456: the button's text, and its `title`.
                    let name = match badge {
                        Some(b) => format!("{label} {b}"),
                        None => label.clone(),
                    };
                    div()
                        .when(i + 1 < n, |d| d.border_b_1().border_color(c.border))
                        .child(
                            div()
                                .id(ElementId::Name(format!("files-group-{}", r.id).into()))
                                .debug_selector(sel(format!("files-group-{}", r.id)))
                                .pressable(Role::Button, name, c.accent)
                                .aria_description(r.abs_path.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let fx = this.page.toggle_group(&id);
                                    this.run(fx, cx);
                                }))
                                .flex()
                                .w_full()
                                .items_center()
                                .gap(px(4.))
                                .px(px(8.))
                                .py(px(4.))
                                .text_size(px(11.))
                                .hover(move |d| d.bg(hover))
                                .tooltip(tooltip(r.abs_path.clone()))
                                .child(icon(
                                    if open { "ChevronDown" } else { "ChevronRight" },
                                    12.,
                                    c.muted,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(label),
                                )
                                .when_some(badge, |d, b| {
                                    d.child(
                                        div()
                                            .debug_selector(sel(format!(
                                                "files-root-source-{}",
                                                r.id
                                            )))
                                            .flex_none()
                                            .rounded(px(4.))
                                            .bg(c.panel_2)
                                            .px(px(4.))
                                            .text_size(px(9.))
                                            .text_color(c.muted)
                                            .child(tracked(b.to_uppercase(), TRACKING_WIDE)),
                                    )
                                })
                                .a11y(),
                        )
                        .when_some(tree.map(|t| t.id), |d, tid| {
                            d.child(div().pb(px(4.)).child(self.tree(tid, c, cx)))
                        })
                }))
                .into_any_element()
        };
        div()
            .id("files-aside")
            .debug_selector(sel("files-aside"))
            .w(px(320.))
            .flex_none()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(c.border)
            .scroll_focus_into_view(&self.aside_scroll)
            .child(body)
            .into_any_element()
    }

    fn tree(&self, tree_id: u64, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.page.trees.iter().find(|t| t.id == tree_id) else {
            return div().into_any_element();
        };
        let note = |s: String| {
            div()
                .px(px(12.))
                .py(px(12.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(c.muted)
                .child(s)
        };
        let red = tw("red-300", 100.);
        match t.body(&self.page.query) {
            TreeBody::Searching => note("Searching\u{2026}".into()).into_any_element(),
            TreeBody::SearchError(e) => note(e.to_owned())
                .id("file-search-error")
                .a11y_message(Message::Alert, Live::Assertive, e.to_owned())
                .debug_selector(sel("file-search-error"))
                .text_color(red)
                .into_any_element(),
            TreeBody::NoMatch => note("No files match.".into()).into_any_element(),
            TreeBody::Loading => note("Loading\u{2026}".into()).into_any_element(),
            TreeBody::Error(e) => div()
                .debug_selector(sel("file-tree-error"))
                .rounded(px(6.))
                .border_1()
                .border_color(tw("red-500", 30.))
                .bg(tw("red-500", 10.))
                .px(px(12.))
                .py(px(8.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(red)
                .child(e.to_owned())
                .into_any_element(),
            TreeBody::Empty(text) => {
                let hidden = t.hidden_in.get("").copied().unwrap_or(0.0) > 0.0;
                note(text)
                    .id("file-tree-empty")
                    .debug_selector(sel("file-tree-empty"))
                    .when(hidden, |d| d.tooltip(tooltip(rules::HIDDEN_HINT.into())))
                    .into_any_element()
            }
            TreeBody::Results { entries, truncated } => {
                let selected = t.selected.clone();
                let n = entries.len();
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .children(entries.iter().map(|e| {
                        let rel = e.rel_path.clone();
                        let rel2 = rel.clone();
                        let rel3 = rel.clone();
                        let is_sel = selected.as_deref() == Some(rel.as_str());
                        let hover = c.panel_2;
                        div()
                            .id(ElementId::Name(format!("files-hit-{tree_id}-{rel}").into()))
                            .debug_selector(sel(format!("files-hit-{rel}")))
                            // FileTree.tsx:254-274: named by its path.
                            .pressable(Role::Button, rel.clone(), c.accent)
                            .on_click(cx.listener({
                                let rel = rel.clone();
                                move |this, _, _, cx| {
                                    let fx = this.page.click_result(tree_id, &rel);
                                    this.run(fx, cx);
                                }
                            }))
                            .flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(px(4.))
                            .rounded(px(6.))
                            .px(px(8.))
                            .py(px(2.))
                            .hover(move |d| d.bg(hover))
                            .when(is_sel, |d| d.bg(c.panel_2))
                            .tooltip(tooltip(rel.clone()))
                            .child(icon("File", 12., c.muted))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_family(fonts::MONO)
                                    .child(rel.clone()),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let at = ev.position;
                                    this.page.open_menu(
                                        tree_id,
                                        &rel2,
                                        false,
                                        f64::from(f32::from(at.x)),
                                        f64::from(f32::from(at.y)),
                                    );
                                    cx.notify();
                                }),
                            )
                            .on_show_menu({
                                let view = cx.entity();
                                move |at, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.page.open_menu(
                                            tree_id,
                                            &rel3,
                                            false,
                                            f64::from(f32::from(at.x)),
                                            f64::from(f32::from(at.y)),
                                        );
                                        cx.notify();
                                    });
                                }
                            })
                            .a11y()
                    }))
                    .when(truncated, |d| {
                        d.child(
                            div()
                                .px(px(12.))
                                .py(px(4.))
                                .text_size(px(10.))
                                .italic()
                                .text_color(c.muted)
                                .child(rules::search_truncated_text(n)),
                        )
                    })
                    .into_any_element()
            }
            TreeBody::Rows => {
                let selected = t.selected.clone();
                let rows = t.rows();
                div()
                    // FileTree.tsx:318 is a plain `<ul>`; the tree role is
                    // the native page's (U22k).
                    .id(ElementId::Name(format!("files-tree-{tree_id}").into()))
                    .role(Role::Tree)
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .children(rows.into_iter().map(|row| match row {
                        TreeRow::Entry { depth, entry } => self.row(
                            tree_id,
                            depth,
                            entry,
                            t.is_open(&entry.rel_path),
                            &selected,
                            c,
                            cx,
                        ),
                        TreeRow::Empty {
                            depth,
                            error,
                            hidden,
                        } => {
                            // FileTree.tsx:448 lined up with the children's names.
                            let pad = 8. + depth as f32 * 12. + 32.;
                            let el = div().py(px(2.)).pr(px(8.)).pl(px(pad)).text_size(px(11.));
                            match error {
                                Some(e) => el
                                    .debug_selector(sel("file-tree-dir-error"))
                                    .text_color(red)
                                    .child(e.to_owned())
                                    .into_any_element(),
                                None => el
                                    .italic()
                                    .text_color(c.muted)
                                    .child(rules::empty_dir_text(hidden))
                                    .into_any_element(),
                            }
                        }
                    }))
                    .a11y()
                    .into_any_element()
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        tree_id: u64,
        depth: usize,
        entry: &crate::data::Entry,
        open: bool,
        selected: &Option<String>,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rel = entry.rel_path.clone();
        let rel_menu = rel.clone();
        let rel_keys = rel.clone();
        let is_dir = entry.is_dir;
        let is_sel = selected.as_deref() == Some(rel.as_str());
        let hover = c.panel_2;
        // FileTree.tsx:377-430: the button's text (the name, and a file's
        // size).
        let size = entry.size_bytes.filter(|_| !is_dir).map(rules::fmt_size);
        let name = match &size {
            Some(s) => format!("{} {s}", entry.name),
            None => entry.name.clone(),
        };
        div()
            .id(ElementId::Name(format!("files-row-{tree_id}-{rel}").into()))
            .debug_selector(sel(format!("files-row-{rel}")))
            .pressable(Role::TreeItem, name, c.accent)
            .aria_level(depth + 1)
            .when(is_dir, |d| d.aria_expanded(open))
            .on_click(cx.listener(move |this, _, _, cx| {
                let fx = this.page.click_row(tree_id, &rel);
                this.run(fx, cx);
            }))
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .pr(px(8.))
            .py(px(2.))
            .pl(px(8. + depth as f32 * 12.))
            .hover(move |d| d.bg(hover))
            .when(is_sel, |d| d.bg(c.panel_2))
            .tooltip(tooltip(entry.name.clone()))
            .child(if is_dir {
                icon(
                    if open { "ChevronDown" } else { "ChevronRight" },
                    12.,
                    c.muted,
                )
                .into_any_element()
            } else {
                div().w(px(12.)).flex_none().into_any_element()
            })
            .child(if is_dir {
                icon("Folder", 12., c.accent)
            } else {
                icon("File", 12., c.muted)
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(fonts::MONO)
                    .child(entry.name.clone()),
            )
            .when_some(size, |d, s| {
                d.child(
                    div()
                        .flex_none()
                        .pl(px(4.))
                        .text_size(px(10.))
                        .text_color(c.muted)
                        .child(s),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let at = ev.position;
                    this.page.open_menu(
                        tree_id,
                        &rel_menu,
                        is_dir,
                        f64::from(f32::from(at.x)),
                        f64::from(f32::from(at.y)),
                    );
                    cx.notify();
                }),
            )
            .on_show_menu({
                let view = cx.entity();
                move |at, _, cx| {
                    view.update(cx, |this, cx| {
                        this.page.open_menu(
                            tree_id,
                            &rel_keys,
                            is_dir,
                            f64::from(f32::from(at.x)),
                            f64::from(f32::from(at.y)),
                        );
                        cx.notify();
                    });
                }
            })
            .a11y()
            .into_any_element()
    }

    fn pane(&self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.page;
        let section = div()
            .id("files-pane")
            .debug_selector(sel("files-pane"))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .overflow_hidden();
        match p.pane() {
            Pane::FindInFolder => section
                .child(self.find_in_folder(c, window, cx))
                .into_any_element(),
            Pane::Empty => section
                .items_center()
                .justify_center()
                .text_size(px(14.))
                .text_color(c.muted)
                .child(
                    div()
                        .debug_selector(sel("files-pick-a-file"))
                        .child("Pick a file to view or edit."),
                )
                .into_any_element(),
            pane => {
                let Some(open) = &p.open else {
                    return section.into_any_element();
                };
                let section = section.child(self.file_bar(c, cx));
                match pane {
                    Pane::Binary => section
                        .child(binary_placeholder(open, c))
                        .into_any_element(),
                    Pane::Image => section.child(self.image_preview(c)).into_any_element(),
                    _ => {
                        let read_only = p.read_only();
                        section
                            .when(p.find.is_some(), |d| d.child(self.find_bar(c, cx)))
                            .when(read_only, |d| {
                                let reason = open
                                    .read_only_reason
                                    .clone()
                                    .unwrap_or_else(|| rules::READ_ONLY_DEFAULT.into());
                                d.child(
                                    div()
                                        .id("files-encoding-readonly")
                                        .a11y_message(Message::Status, Live::Polite, reason.clone())
                                        .debug_selector(sel("files-encoding-readonly"))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(px(6.))
                                        .border_b_1()
                                        .border_color(tw("amber-500", 30.))
                                        .bg(tw("amber-500", 10.))
                                        .px(px(12.))
                                        .py(px(4.))
                                        .text_size(px(11.))
                                        .text_color(tw("amber-200", 100.))
                                        .child(icon("AlertTriangle", 12., tw("amber-200", 100.)))
                                        .child(reason),
                                )
                            })
                            .child(self.editor_area(read_only, c, cx))
                            .into_any_element()
                    }
                }
            }
        }
    }

    fn file_bar(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.page;
        let Some(open) = &p.open else {
            return div().into_any_element();
        };
        let busy = p.busy.is_some();
        let read_only = p.read_only();
        let can_save = p.can_save();
        let badge = rules::encoding_badge(
            open.binary,
            open.encoding.as_deref(),
            open.encoding_label.as_deref(),
        )
        .map(str::to_owned);
        let badge_title = rules::encoding_badge_title(open.read_only_reason.as_deref());
        let extra_title = p
            .roots
            .iter()
            .flatten()
            .find(|r| r.id == open.root)
            .map(|r| r.abs_path.clone())
            .unwrap_or_else(|| "additional directory".into());
        let save_title = rules::save_button_title(open.binary, read_only);
        let muted = c.muted;
        let save_label = if p.busy == Some(Busy::Save) {
            "Saving\u{2026}"
        } else {
            "Save"
        };
        div()
            .debug_selector(sel("files-file-bar"))
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(c.border)
            .bg(alpha(c.panel_2_raw, 40.))
            .px(px(12.))
            .text_size(px(12.))
            .line_height(px(16.))
            .when(open.root != "primary", |d| {
                d.child(
                    div()
                        .id("files-extra-badge")
                        .flex_none()
                        .rounded(px(4.))
                        .bg(c.panel_2)
                        .px(px(4.))
                        .text_size(px(9.))
                        .text_color(c.muted)
                        .child(tracked("EXTRA", TRACKING_WIDE))
                        .tooltip(tooltip(extra_title)),
                )
            })
            .child(
                div()
                    .debug_selector(sel("files-open-path"))
                    .truncate()
                    .font_family(fonts::MONO)
                    .child(open.rel_path.clone()),
            )
            .when(p.dirty, |d| {
                d.child(
                    div()
                        .debug_selector(sel("files-dirty"))
                        .text_color(tw("amber-400", 100.))
                        .child("\u{25cf}"),
                )
            })
            .when_some(badge, |d, b| {
                d.child(
                    div()
                        .id("files-encoding-badge")
                        .debug_selector(sel("files-encoding-badge"))
                        .flex_none()
                        .rounded(px(4.))
                        .bg(c.panel_2)
                        .px(px(4.))
                        .font_family(fonts::MONO)
                        .text_size(px(9.))
                        .text_color(c.muted)
                        .child(tracked(b.to_uppercase(), TRACKING_WIDE))
                        .tooltip(tooltip(badge_title.into())),
                )
            })
            .child(div().flex_1())
            .when(!open.binary, |d| {
                d.child(
                    icon_button("files-find-button", c)
                        .pressable(Role::Button, "Find in file", c.accent)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page.open_find();
                            cx.notify();
                        }))
                        .child(icon("Search", 14., muted))
                        .tooltip(tooltip("Find in file".into()))
                        .a11y(),
                )
            })
            .child(
                icon_button("files-rename", c)
                    // page.tsx:510-514.
                    .pressable(Role::Button, "Rename / move", c.accent)
                    .tab_stop(!busy)
                    .child(icon("Pencil", 14., muted))
                    .tooltip(tooltip("Rename / move".into()))
                    .when(busy, |d| d.opacity(0.4))
                    .when(!busy, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.page.ask_rename();
                            cx.notify();
                        }))
                    })
                    .a11y_disabled(busy),
            )
            .child({
                icon_button_over("files-delete", tw("red-500", 20.))
                    // page.tsx:519-523.
                    .pressable(Role::Button, "Delete", c.accent)
                    .tab_stop(!busy)
                    .child(icon("Trash2", 14., tw("red-300", 100.)))
                    .tooltip(tooltip("Delete".into()))
                    .when(busy, |d| d.opacity(0.4))
                    .when(!busy, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.page.ask_delete();
                            cx.notify();
                        }))
                    })
                    .a11y_disabled(busy)
            })
            .child(
                div()
                    .id("files-save")
                    .debug_selector(sel("files-save"))
                    // page.tsx:528-536: its text, and its `title`.
                    .pressable(Role::Button, save_label, c.accent)
                    .when_some(save_title, |d, t| d.aria_description(t))
                    .tab_stop(can_save)
                    .when(can_save, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            let fx = this.page.save();
                            this.run(fx, cx);
                        }))
                    })
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .bg(c.accent)
                    .px(px(8.))
                    .py(px(2.))
                    .text_size(px(11.))
                    .text_color(tw("white", 100.))
                    .when(!can_save, |d| d.opacity(0.4))
                    .when_some(save_title, |d, t| d.tooltip(tooltip(t.into())))
                    .child(icon("Save", 12., tw("white", 100.)))
                    .child(save_label)
                    .a11y_disabled(!can_save),
            )
            .into_any_element()
    }

    fn editor_area(&self, read_only: bool, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let lang = self
            .page
            .open
            .as_ref()
            .map_or("text", |o| rules::editor_language(&o.rel_path));
        let body = match &self.editor {
            Some(e) => Editor::new(e)
                .readonly(read_only)
                .bordered(false)
                .h_full()
                .into_any_element(),
            // The first frame, before the editor exists: the text, plain
            // (HighlightedEditor.tsx:56-66), in a `<pre>`: `white-space:
            // pre`, so no line wraps (U36c2n).
            None => div()
                .debug_selector(sel("files-highlighted-editor-loading"))
                .p(px(16.))
                .font_family(fonts::MONO)
                .text_size(px(12.))
                .line_height(px(20.))
                .whitespace_nowrap()
                .child(tab_text(self.page.draft.clone()))
                .into_any_element(),
        };
        let band = match (&self.editor, self.page.highlight_line(), &self.page.open) {
            (Some(editor), Some(line), Some(open)) => {
                let editor = editor.clone();
                let link_key = format!("{}:{}:{line}", open.root, open.rel_path);
                let fill_color = alpha(c.accent_raw, 15.);
                let border_color = c.accent;
                let scrolled_for = self.highlight_scrolled.clone();
                let last_layout = self.highlight_band.clone();
                Some(
                    div()
                        .debug_selector(sel("files-highlighted-line-band"))
                        .absolute()
                        .inset_0()
                        .child(
                            canvas(
                                move |bounds, _window, cx| {
                                    let (line_height, input_bounds, scroll_offset, row_range) = {
                                        let state = editor.read(cx);
                                        let Some(lh) = state.line_height() else {
                                            last_layout.set(None);
                                            return None;
                                        };
                                        let buffer_line = line.saturating_sub(1) as usize;
                                        if buffer_line >= state.text().lines_len() {
                                            last_layout.set(None);
                                            return None;
                                        }
                                        let Some(rows) = state
                                            .display_map()
                                            .buffer_line_to_display_row_range(buffer_line)
                                            .filter(|r| !r.is_empty())
                                        else {
                                            last_layout.set(None);
                                            return None;
                                        };
                                        (lh, state.input_bounds(), state.scroll_offset(), rows)
                                    };
                                    let content_top = line_height * row_range.start as f32;
                                    let band_height =
                                        line_height * (row_range.end - row_range.start) as f32;
                                    // CC 2.1.335 (HighlightedEditor.tsx:82-86): scroll
                                    // the target line to the middle once per link.
                                    let should_scroll =
                                        scrolled_for.borrow().as_deref() != Some(link_key.as_str());
                                    if should_scroll && input_bounds.size.height > px(0.) {
                                        *scrolled_for.borrow_mut() = Some(link_key.clone());
                                        let target_scroll_top = (content_top
                                            - (input_bounds.size.height - band_height) / 2.)
                                            .max(px(0.));
                                        let target_offset =
                                            point(scroll_offset.x, -target_scroll_top);
                                        // Once this frame is done: a redraw asked
                                        // for while drawing is lost (GF657).
                                        let editor = editor.downgrade();
                                        cx.defer(move |cx| {
                                            editor
                                                .update(cx, |state, cx| {
                                                    state.set_scroll_offset(target_offset, cx);
                                                })
                                                .ok();
                                        });
                                    }
                                    let band_top =
                                        input_bounds.origin.y + scroll_offset.y + content_top;
                                    let band_bounds = Bounds::new(
                                        point(bounds.origin.x, band_top),
                                        size(bounds.size.width, band_height),
                                    );
                                    let layout = HighlightBandLayout {
                                        bounds: band_bounds,
                                        border_width: px(2.),
                                        fill: fill_color,
                                        border: border_color,
                                    };
                                    last_layout.set(Some(layout));
                                    Some(layout)
                                },
                                move |bounds, layout, window, _cx| {
                                    let Some(layout) = layout else {
                                        return;
                                    };
                                    window.with_content_mask(
                                        Some(ContentMask { bounds }),
                                        |window| {
                                            window.paint_quad(fill(layout.bounds, layout.fill));
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    layout.bounds.origin,
                                                    size(
                                                        layout.border_width,
                                                        layout.bounds.size.height,
                                                    ),
                                                ),
                                                layout.border,
                                            ));
                                        },
                                    );
                                },
                            )
                            .size_full(),
                        ),
                )
            }
            _ => None,
        };
        div()
            .id("files-editor")
            .debug_selector(sel(format!("files-editor-{lang}")))
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            // HighlightedEditor.tsx paints on `var(--background)`.
            .bg(c.background)
            .on_key_down(cx.listener(|this, ev: &gpui_kit::KeyDownEvent, _, cx| {
                this.editor_key(ev, cx);
            }))
            .child(body)
            .when_some(band, |d, band| d.child(band))
            .into_any_element()
    }

    fn image_preview(&self, c: &Colors) -> AnyElement {
        // One that can't be drawn is a binary file like any other.
        let (open, colors) = (self.page.open.clone(), *c);
        let broken = move || match &open {
            Some(open) => binary_placeholder(open, &colors),
            None => div().into_any_element(),
        };
        let Some((_, image)) = &self.image else {
            return broken();
        };
        div()
            .debug_selector(sel("files-image"))
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .p(px(24.))
            .bg(c.background)
            .child(image.img().max_w_full().max_h_full().with_fallback(broken))
            .into_any_element()
    }

    fn find_bar(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.page;
        let Some(f) = &p.find else {
            return div().into_any_element();
        };
        let matches = p.find_count();
        let counter = rules::find_counter(&f.query, matches, f.active);
        let case_on = f.case_sensitive;
        let muted = c.muted;
        // FindInFile.tsx:185-201: `disabled={matches.length === 0}`.
        let arrow = |id: &str, name: &str, title: &str, forward: bool, cx: &mut Context<Self>| {
            icon_button(id, c)
                .pressable(Role::Button, title.to_owned(), c.accent)
                .tab_stop(matches > 0)
                .child(icon(name, 14., muted))
                .tooltip(tooltip(title.into()))
                .when(matches == 0, |d| d.opacity(0.4))
                .when(matches > 0, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.page.find_step(forward);
                        cx.notify();
                    }))
                })
                .a11y_disabled(matches == 0)
        };
        div()
            .debug_selector(sel("files-find-in-file"))
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(c.border)
            .bg(alpha(c.panel_2_raw, 60.))
            .px(px(12.))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(
                div()
                    .debug_selector(sel("files-find-input"))
                    .w(px(256.))
                    .on_action(cx.listener(|this, _: &InputEscape, _, cx| {
                        this.page.close_find();
                        cx.notify();
                    }))
                    // `w-64 px-2 py-0.5 font-mono text-xs` on the background
                    // (FindInFile.tsx:167, U21p13n).
                    .child(TextBox::XS.mono().pad(8., 2.).framed(
                        // FindInFile.tsx:166.
                        Input::new(&self.find_input).aria_label("Find in file"),
                        c.border,
                        c.background,
                    )),
            )
            .child(
                div()
                    .id("files-find-case")
                    .debug_selector(sel("files-find-case"))
                    // FindInFile.tsx:169-173: `title`, `aria-pressed`.
                    .pressable(Role::Button, rules::case_title(case_on), c.accent)
                    .toggle(case_on)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page.toggle_find_case();
                        cx.notify();
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(4.))
                    .when(case_on, |d| d.bg(c.panel))
                    .child(icon(
                        "CaseSensitive",
                        14.,
                        if case_on { c.foreground } else { c.muted },
                    ))
                    .tooltip(tooltip(rules::case_title(case_on).into()))
                    .a11y(),
            )
            .child(
                div()
                    .debug_selector(sel("files-find-counter"))
                    .text_color(c.muted)
                    .child(counter),
            )
            .child(div().flex_1())
            .child(arrow(
                "files-find-prev",
                "ArrowUp",
                "Previous match (Shift+Enter)",
                false,
                cx,
            ))
            .child(arrow(
                "files-find-next",
                "ArrowDown",
                "Next match (Enter)",
                true,
                cx,
            ))
            .child(
                icon_button("files-find-close", c)
                    // FindInFile.tsx:203-206.
                    .pressable(Role::Button, "Close find (Esc)", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page.close_find();
                        cx.notify();
                    }))
                    .child(icon("X", 14., muted))
                    .tooltip(tooltip("Close find (Esc)".into()))
                    .a11y(),
            )
            .into_any_element()
    }

    /// The results as rows, made once for an answer and the folds (GF886).
    fn folder_results(&self, f: &FindInFolder) -> Rc<FolderResults> {
        let mut kept = self.result_rows.borrow_mut();
        if kept.revision != f.revision() {
            *kept = Rc::new(FolderResults::new(f));
        }
        kept.clone()
    }

    fn result_file(
        rel: &str,
        hits: usize,
        open: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rel_toggle = rel.to_owned();
        let (hover, muted) = (c.panel_2, c.muted);
        div()
            .id(ElementId::Name(format!("files-folder-file-{rel}").into()))
            .debug_selector(sel(format!("files-folder-file-{rel}")))
            // FindInFolder.tsx:240-257: its text (the path and the count).
            .pressable(Role::Button, format!("{rel} {hits}"), c.accent)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page.toggle_folder_group(&rel_toggle);
                cx.notify();
            }))
            .flex()
            .w_full()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .py(px(4.))
            .hover(move |d| d.bg(hover))
            .tooltip(tooltip(rel.to_owned()))
            .child(icon(
                if open { "ChevronDown" } else { "ChevronRight" },
                12.,
                muted,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(fonts::MONO)
                    .child(rel.to_owned()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(hits.to_string()),
            )
            .a11y()
            .into_any_element()
    }

    fn result_hit(i: usize, m: &ContentMatch, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let (hover, muted) = (c.panel_2, c.muted);
        // FindInFolder.tsx:262-274: its text (the line number and the line).
        let text = rules::collapse_spaces(&[&m.text]).remove(0);
        let name = format!("{} {text}", rules::num(m.line));
        let line = div().min_w_0().flex_1().truncate().font_family(fonts::MONO);
        let line = match rules::matched_line(&m.text, m.col, m.col_end) {
            None => line.child(text),
            Some((a, b, z)) => {
                let [a, b, z]: [String; 3] = rules::collapse_spaces(&[&a, &b, &z])
                    .try_into()
                    .unwrap_or_default();
                line.flex()
                    .child(div().flex_none().child(a))
                    .child(
                        div()
                            .flex_none()
                            .rounded(px(2.))
                            .bg(alpha(c.accent_raw, 30.))
                            .text_color(c.foreground)
                            .child(b),
                    )
                    .child(div().min_w_0().truncate().child(z))
            }
        };
        div()
            .id(ElementId::Name(format!("files-folder-hit-{i}").into()))
            .debug_selector(sel(format!("files-folder-hit-{i}")))
            .pressable(Role::Button, name, c.accent)
            .on_click(cx.listener(move |this, _, _, cx| {
                let fx = this.page.pick_hit(i);
                this.run(fx, cx);
            }))
            .flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .px(px(24.))
            .py(px(2.))
            .hover(move |d| d.bg(hover))
            .child(
                div()
                    .w(px(48.))
                    .flex_none()
                    .text_right()
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(rules::num(m.line)),
            )
            .child(line)
            .a11y()
            .into_any_element()
    }

    fn find_in_folder(
        &self,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(f) = &self.page.folder_find else {
            return div().into_any_element();
        };
        let scroll = area_handle("files-folder-results-scroll", window, cx);
        let muted = c.muted;
        let results = self.folder_results(f);
        let total = f.total();
        let display = f.display().to_owned();
        let query_empty = claudius_agent::js::trim(&f.query).is_empty();
        let case_on = f.case_sensitive;
        let header = div()
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(c.border)
            .bg(alpha(c.panel_2_raw, 40.))
            .px(px(12.))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(icon("FolderSearch", 14., muted))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Find in folder"),
            )
            .child(
                div()
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_color(c.muted)
                    .child(display.clone()),
            )
            .child(div().flex_1())
            .child(
                icon_button("files-folder-close", c)
                    // FindInFolder.tsx:150-153.
                    .pressable(Role::Button, "Close (Esc)", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page.close_folder_find();
                        cx.notify();
                    }))
                    .child(icon("X", 14., muted))
                    .tooltip(tooltip("Close (Esc)".into()))
                    .a11y(),
            );
        let status = f.status_in(results.files);
        let bar = div()
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(c.border)
            .px(px(12.))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(
                div()
                    .debug_selector(sel("files-folder-find-input"))
                    .flex_1()
                    .on_action(cx.listener(|this, _: &InputEscape, _, cx| {
                        this.page.close_folder_find();
                        cx.notify();
                    }))
                    .child(
                        search_box(
                            "files-folder-find-box",
                            // FindInFolder.tsx:173.
                            Input::new(&self.folder_input).aria_label("Find in folder"),
                            TextBox::XS.mono(),
                            c.background,
                            false,
                            c,
                        )
                        .when(!f.query.is_empty(), |d| {
                            d.child(
                                // FindInFolder.tsx:177-186: `title="Clear"`.
                                clear_button("files-folder-find-clear", "Clear", c)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.folder_input
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        let fx = this.page.set_folder_query("");
                                        this.run(fx, cx);
                                    }))
                                    .a11y(),
                            )
                        }),
                    ),
            )
            .child(
                div()
                    .id("files-folder-case")
                    .debug_selector(sel("files-folder-case"))
                    // FindInFolder.tsx:188-200: its text, `aria-pressed`
                    // and its `title`.
                    .pressable(Role::Button, "Aa", c.accent)
                    .aria_description(rules::case_title(case_on))
                    .toggle(case_on)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let fx = this.page.toggle_folder_case();
                        this.run(fx, cx);
                    }))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(c.border)
                    .px(px(6.))
                    .text_size(px(10.))
                    .text_color(if case_on { c.foreground } else { c.muted })
                    .when(case_on, |d| d.bg(c.panel_2))
                    .child(tracked("Aa", TRACKING_WIDE))
                    .tooltip(tooltip(rules::case_title(case_on).into()))
                    .a11y(),
            )
            .child(
                div()
                    .id("files-folder-status")
                    .a11y_message(Message::Status, Live::Polite, status.clone())
                    .debug_selector(sel("files-folder-status"))
                    .min_w(px(110.))
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(10.))
                    .text_color(c.muted)
                    .when(f.loading, |d| {
                        d.child(spinning(icon("Loader2", 12., muted), "files-folder-spin"))
                    })
                    .child(status),
            );
        let error = f.error.clone().map(|e| {
            div()
                .id("find-in-folder-error")
                .a11y_message(Message::Alert, Live::Assertive, e.clone())
                .debug_selector(sel("find-in-folder-error"))
                .border_b_1()
                .border_color(tw("red-500", 30.))
                .bg(tw("red-500", 10.))
                .px(px(12.))
                .py(px(4.))
                .text_size(px(11.))
                .text_color(tw("red-300", 100.))
                .child(e)
        });
        let center = |s: String| {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .px(px(16.))
                .py(px(40.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(c.muted)
                .child(s)
        };
        let body = if query_empty {
            center(format!("Type to search inside {display}.")).into_any_element()
        } else if results.files == 0 && !f.loading && f.error.is_none() {
            center("No matches in this folder.".into())
                .debug_selector(sel("files-folder-none"))
                .into_any_element()
        } else {
            let footer = rules::folder_footer(f.truncated, f.scanned, total);
            let matches = f.matches.as_deref().unwrap_or_default();
            let list = self.results.draw(
                &results.table,
                &scroll,
                window,
                cx,
                |i, cx| match &results.rows[i] {
                    ResultRow::File {
                        rel,
                        hits,
                        open,
                        line,
                    } => div()
                        .when(*line, |d| d.border_b_1().border_color(c.border))
                        .child(Self::result_file(rel, *hits, *open, c, cx))
                        .into_any_element(),
                    ResultRow::Hit { hit, line } => div()
                        .when(*line, |d| d.border_b_1().border_color(c.border))
                        .children(matches.get(*hit).map(|m| Self::result_hit(*hit, m, c, cx)))
                        .into_any_element(),
                },
            );
            div()
                .py(px(4.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(list)
                .when_some(footer, |d, t| {
                    d.child(
                        div()
                            .debug_selector(sel("files-folder-footer"))
                            .px(px(12.))
                            .py(px(8.))
                            .text_size(px(10.))
                            .italic()
                            .text_color(muted)
                            .child(t),
                    )
                })
                .into_any_element()
        };
        div()
            .debug_selector(sel("files-find-in-folder"))
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .child(header)
            .child(bar)
            .children(error)
            .child(
                div()
                    .id("files-folder-results")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .scroll_focus_into_view(&scroll)
                    .child(body),
            )
            .into_any_element()
    }

    fn menu(&self, c: &Colors, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.page.menu.as_ref()?;
        let vp = window.viewport_size();
        // FilePathContextMenu.tsx:60-65: the TS clamps by its estimate for
        // the first paint and again by the measured panel before it shows.
        // The panel's size is known here: `w-56`, and a 1 px border and
        // `py-1` around its 28 px items.
        let items = if m.is_dir { 2. } else { 1. };
        let (left, top) = rules::clamp_menu(
            m.x,
            m.y,
            MENU_WIDTH,
            10. + MENU_ITEM_HEIGHT * items,
            f64::from(f32::from(vp.width)),
            f64::from(f32::from(vp.height)),
        );
        let hover = c.panel_2;
        let busy = m.busy;
        // FilePathContextMenu.tsx:123-134: `role="menuitem"`.
        let item = |id: &str, icon_name: &str, label: String, enabled: bool| {
            div()
                .id(ElementId::Name(id.to_owned().into()))
                .debug_selector(sel(id.to_owned()))
                .pressable(Role::MenuItem, label.clone(), c.accent)
                .tab_stop(enabled)
                .flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .hover(move |d| d.bg(hover))
                .text_color(c.foreground)
                .child(icon(icon_name, 12., c.muted))
                .child(label)
        };
        let reveal = item(
            "files-menu-reveal",
            "FolderOpen",
            rules::reveal_label().to_owned(),
            !busy,
        )
        .when(busy, |d| d.opacity(0.5))
        .when(!busy, |d| {
            d.on_click(cx.listener(|this, _, window, cx| {
                this.leave_menu(window, cx);
                let fx = this.page.reveal();
                this.run(fx, cx);
            }))
        })
        .a11y_disabled(busy);
        // The native page's own item (the TS menu has only Reveal).
        let find = m.is_dir.then(|| {
            item(
                "files-menu-find",
                "FolderSearch",
                "Find in folder".into(),
                true,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.leave_menu(window, cx);
                this.page.menu_find_in_folder();
                cx.notify();
            }))
            .a11y()
        });
        let panel = div()
            .id("file-path-context-menu")
            .debug_selector(sel("file-path-context-menu"))
            // FilePathContextMenu.tsx:117-118.
            .role(Role::Menu)
            .aria_label(format!("Actions for {}", m.rel_path))
            .key_context(MENU_CONTEXT)
            .w(px(MENU_WIDTH as f32))
            .rounded(px(6.))
            .border_1()
            .border_color(c.border)
            .bg(c.panel)
            .py(px(4.))
            // `text-xs`: 12 px on a 16 px line (an item is 28 px high).
            .text_size(px(12.))
            .line_height(px(16.))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                if ev.button != MouseButton::Right {
                    this.page.close_menu();
                    cx.notify();
                }
            }))
            .child(reveal)
            .children(find);
        Some(
            deferred(
                anchored()
                    .position(point(px(left as f32), px(top as f32)))
                    .child(panel.a11y()),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// The open `prompt()` / `confirm()` (`claudius-dialog`).
    fn dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            if answer.ok() {
                let text = answer.into_text().unwrap_or_default();
                let fx = this.page.confirm_dialog(&text);
                this.run(fx, cx);
            } else {
                let fx = this.page.cancel_dialog();
                this.run(fx, cx);
                cx.notify();
            }
        }))
    }
}

/// BinaryFilePlaceholder.tsx:35.
fn binary_placeholder(open: &crate::data::FileContent, c: &Colors) -> AnyElement {
    let caption = rules::binary_caption(&open.rel_path, open.size_bytes);
    let summary = format!(
        "{} — {caption}. {}",
        rules::BINARY_HEADLINE,
        rules::BINARY_BODY
    );
    div()
        .id("files-binary-placeholder")
        .a11y_message(Message::Status, Live::Polite, summary)
        .debug_selector(sel("files-binary-placeholder"))
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .p(px(24.))
        .text_center()
        .text_color(c.muted)
        .child(icon("FileQuestion", 32., c.muted).opacity(0.6))
        .child(
            div()
                .text_size(px(14.))
                .text_color(c.foreground)
                .child(rules::BINARY_HEADLINE),
        )
        .child(
            div()
                .font_family(fonts::MONO)
                .text_size(px(11.))
                .child(caption),
        )
        .child(
            div()
                .max_w(px(384.))
                .text_size(px(11.))
                .child(rules::BINARY_BODY),
        )
        .into_any_element()
}

/// The page's `prompt()` / `confirm()` as the shared dialog, with the ids,
/// the mono field and the in-place drawing the page's own dialog had.
fn dialog_spec(d: &Dialog) -> Spec {
    let ids = Ids {
        backdrop: "files-dialog".into(),
        card: "files-dialog-card".into(),
        message: "files-dialog-message".into(),
        input: "files-dialog-input".into(),
        cancel: "files-dialog-cancel".into(),
        ok: "files-dialog-ok".into(),
    };
    let spec = match d {
        Dialog::Rename { target } => Spec::prompt(rules::RENAME_PROMPT, target.rel.clone(), ids),
        Dialog::Create {
            message, default, ..
        } => Spec::prompt(*message, default.clone(), ids),
        Dialog::Delete { question, .. } | Dialog::Discard { question, .. } => {
            Spec::confirm(question.clone(), ids)
        }
    };
    spec.look(Look {
        priority: None,
        mono_input: true,
        ..Look::default()
    })
}

impl Render for FilesScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_widgets(window, cx);
        let c = Colors::of(self.theme);
        let error = self.page.error.clone();
        let menu = self.menu(&c, window, cx);
        let dialog = self.dialog(cx);
        div()
            .id("files-screen")
            .debug_selector(sel("files-screen"))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(c.background)
            .text_color(c.foreground)
            .on_action(cx.listener(|this, _: &OpenFind, _, cx| {
                this.page.open_find();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenFolderFind, _, cx| {
                this.page.open_root_folder_find();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.on_dismiss(window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    if this.page.menu.is_some() {
                        this.page.close_menu();
                        cx.notify();
                    }
                }),
            )
            .child(self.header(&c, cx))
            .when_some(error, |d, e| {
                d.child(
                    div()
                        .debug_selector(sel("files-error"))
                        .border_b_1()
                        .border_color(tw("red-500", 30.))
                        .bg(tw("red-500", 10.))
                        .px(px(12.))
                        .py(px(4.))
                        .text_size(px(11.))
                        .text_color(tw("red-300", 100.))
                        .child(e),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.tree_column(&c, cx))
                    .child(self.pane(&c, window, cx)),
            )
            .children(menu)
            .children(dialog)
    }
}
