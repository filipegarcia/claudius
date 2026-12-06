//! [`GitScreen`]: the Git page on screen over a [`GitData`]. The host keeps
//! one, tells it the workspace whenever the route shows the page
//! ([`GitScreen::sync`]: `None` unmounts it, as leaving the route does),
//! and draws it as the content area. The page's rules are [`GitPage`]'s;
//! this carries out its [`Out`]s (the requests, the poll's timer, the
//! questions) and draws its state.
//!
//! U12b's parts of `components/git`, drawn here:
//! - `GitFileView` + `FileEditor`: the diff pane's header (the Staged /
//!   Unstaged toggle, the Unified / Split layout toggle) over the editable
//!   file (a gpui-component code editor: the added lines filled, the
//!   overview ruler as the minimap, the old side read-only on the left in
//!   Split), or the read-only `DiffViewer` for a file gone from disk.
//! - `GitConsole`: the bottom panel (collapsed strip or the entries, the
//!   copy / clear / hide buttons and the `$` prompt with its history).
//! - `ChangeContextMenu`: a row's right click opens it at the pointer
//!   ([`GitEvent::ContextMenu`] is still emitted for the host).
//! - `GitFileWindow`: "Open in new window" (a row's double click, its
//!   button, the menu's item) opens a second GPUI window with
//!   [`GitScreen::file_window`] in it ([`GitEvent::OpenInWindow`] is
//!   emitted too).
//! - U12f: the page's toggles in the host's `localStorage`: read once
//!   ([`GitScreen::load_prefs`]) and written through [`GitEvent::Store`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{
    Editor, EditorState, GutterDecoration, GutterDecorationCollection, Input, InputEvent,
    InputState, OverviewRulerDecoration, OverviewRulerDecorationCollection, OverviewRulerLane,
    RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, TabSize, Textarea,
    TextareaState,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClipboardItem, Context, Div,
    ElementId, Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, ParentElement as _, Pixels,
    Point, Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, WindowBounds, WindowOptions, WindowVisibility, anchored, deferred,
    div, point, px, size,
};

use crate::branches::{self, BranchAction, BranchPrompt};
use crate::changes::{self, DiffMode, DiffSelection, DirNode, GROUPS};
use crate::commit_box::CommitBox;
use crate::console::{self as git_console, ConsoleStatus};
use crate::data::GitData;
use crate::diff::{DiffView, Line, diff_view};
use crate::editor::{self as file_editor, shows_split};
use crate::menu::{self as change_menu, MenuItem};
use crate::page::{self, GitPage, MenuKey, Out, Reply, Req, Scope};
use crate::pr_badge::{self, BadgeTone};
use crate::types::{BranchInfo, GitFileChange, js_number, plural};

gpui_kit::actions!(
    git,
    [
        SelectNext,
        SelectPrev,
        DeleteSelected,
        Dismiss,
        CommitAndPush,
        JumpToSource,
        RollbackSelected,
        SaveFile,
        MenuUp,
        MenuDown,
        MenuHome,
        MenuEnd,
        MenuLeft,
        MenuRight,
        MenuEnter
    ]
);

/// The screen's key context.
pub const CONTEXT: &str = "GitScreen";
/// The commit box's key context (⌘⇧⏎).
pub const COMMIT_CONTEXT: &str = "GitCommitBox";
/// The editor's key context (⌘S).
pub const EDITOR_CONTEXT: &str = "GitFileEditor";
/// The open context menu's key context (the arrows, Enter).
pub const MENU_CONTEXT: &str = "GitChangeMenu";

/// `claudius.git.groupByDirectory` (page.tsx:160).
pub const GROUP_BY_DIR_KEY: &str = "claudius.git.groupByDirectory";
/// `claudius.git.consoleOpen` (page.tsx:223).
pub const CONSOLE_OPEN_KEY: &str = "claudius.git.consoleOpen";
/// `claudius.git.consoleHeight` (page.tsx:224).
pub const CONSOLE_HEIGHT_KEY: &str = "claudius.git.consoleHeight";
/// `claudius.git.splitMode` (GitFileView.tsx:18).
pub const SPLIT_MODE_KEY: &str = "claudius.git.splitMode";

/// The pop-out window's title (app/layout.tsx's `metadata.title`).
pub const FILE_WINDOW_TITLE: &str = "Claudius";

/// What the page keeps in `localStorage` (U12f), as it reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// `=== "1"`.
    pub group_by_directory: bool,
    /// `=== "1"`.
    pub console_open: bool,
    /// The default when missing or not a number, else clamped to 80..600.
    pub console_height: f64,
    /// Split unless stored as anything but `"1"` (a first visit splits).
    pub split_mode: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            group_by_directory: false,
            console_open: false,
            console_height: git_console::CONSOLE_DEFAULT,
            split_mode: true,
        }
    }
}

impl Prefs {
    /// The toggles from the host's store (`get` is `localStorage.getItem`).
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Prefs {
        Prefs {
            group_by_directory: get(GROUP_BY_DIR_KEY).as_deref() == Some("1"),
            console_open: get(CONSOLE_OPEN_KEY).as_deref() == Some("1"),
            console_height: git_console::console_height(get(CONSOLE_HEIGHT_KEY).as_deref()),
            split_mode: get(SPLIT_MODE_KEY).is_none_or(|v| v == "1"),
        }
    }
}

fn flag(on: bool) -> String {
    if on { "1" } else { "0" }.into()
}

/// The page's keys: ↑ ↓ walk the changes, Delete / Backspace delete the
/// selected one (asking first), Escape closes the popover, and ⌘⇧⏎ in the
/// message runs Commit & Push (⌘⏎, the text area's secondary Enter, commits).
pub fn bind(cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    let combo = if mac {
        "cmd-shift-enter"
    } else {
        "ctrl-shift-enter"
    };
    let (rollback, save) = if mac {
        ("alt-cmd-z", "cmd-s")
    } else {
        ("ctrl-alt-z", "ctrl-s")
    };
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, Some(CONTEXT)),
        KeyBinding::new("up", SelectPrev, Some(CONTEXT)),
        KeyBinding::new("delete", DeleteSelected, Some(CONTEXT)),
        KeyBinding::new("backspace", DeleteSelected, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("f4", JumpToSource, Some(CONTEXT)),
        KeyBinding::new(rollback, RollbackSelected, Some(CONTEXT)),
        KeyBinding::new(combo, CommitAndPush, Some(COMMIT_CONTEXT)),
        KeyBinding::new(save, SaveFile, Some(EDITOR_CONTEXT)),
        // `(e.metaKey || e.ctrlKey)`: Ctrl+S saves on a Mac too.
        KeyBinding::new("ctrl-s", SaveFile, Some(EDITOR_CONTEXT)),
        KeyBinding::new("up", MenuUp, Some(MENU_CONTEXT)),
        KeyBinding::new("down", MenuDown, Some(MENU_CONTEXT)),
        KeyBinding::new("home", MenuHome, Some(MENU_CONTEXT)),
        KeyBinding::new("end", MenuEnd, Some(MENU_CONTEXT)),
        KeyBinding::new("left", MenuLeft, Some(MENU_CONTEXT)),
        KeyBinding::new("right", MenuRight, Some(MENU_CONTEXT)),
        KeyBinding::new("enter", MenuEnter, Some(MENU_CONTEXT)),
        KeyBinding::new("space", MenuEnter, Some(MENU_CONTEXT)),
    ]);
}

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum GitEvent {
    /// `router.push(url)` (the Chat link, a conflict's new chat).
    Navigate(String),
    /// `GitFileView` / `Window` (U12b): the change in its own window.
    OpenInWindow(DiffSelection),
    /// `GitConsole` (U12b): "View in console →".
    ShowConsole,
    /// `ChangeContextMenu` (U12b): a row's right click, at the pointer.
    ContextMenu {
        path: String,
        mode: DiffMode,
        position: Point<Pixels>,
    },
    /// `localStorage.setItem(key, value)` (U12f): the host keeps it.
    Store { key: String, value: String },
}

/// The page's palette colors and the Tailwind steps it uses.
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

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn text_px<E: Styled>(size: f32, line: f32) -> impl Fn(E) -> E {
    move |d: E| d.text_size(px(size)).line_height(px(line))
}

fn sel(id: String) -> impl Fn() -> String {
    move || id.clone()
}

/// A clickable element with a test selector.
fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    div()
        .id(ElementId::Name(id.clone().into()))
        .debug_selector(sel(id))
}

/// A checkbox (`accent-[var(--accent)]`): `Some(true)` checked, `None`
/// indeterminate.
fn checkbox(id: String, state: Option<bool>, enabled: bool, c: &Colors) -> Stateful<Div> {
    let on = state != Some(false);
    hit(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(12.))
        .rounded(px(3.))
        .border_1()
        .border_color(if on { h(c.accent) } else { h(c.muted) })
        .when(on, |d| d.bg(h(c.accent)))
        .when(!enabled, |d| d.opacity(0.4))
        .when(state == Some(true), |d| {
            d.child(icon("Check", 9., h(step("white"))))
        })
        .when(state.is_none(), |d| {
            d.child(div().w(px(6.)).h(px(1.5)).bg(h(step("white"))))
        })
}

/// A header button (`flex h-6 items-center gap-1 rounded px-1.5`).
fn header_button(id: &str, enabled: bool, c: &Colors) -> Stateful<Div> {
    header_button_hover(id, enabled, c, h(c.panel_2), h(c.foreground))
}

/// [`header_button`] with its own hover colors.
fn header_button_hover(
    id: &str,
    enabled: bool,
    c: &Colors,
    panel_2: Hsla,
    fg: Hsla,
) -> Stateful<Div> {
    hit(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .px(px(6.))
        .rounded(px(4.))
        .text_color(h(c.muted))
        .when(enabled, |d| d.hover(move |d| d.bg(panel_2).text_color(fg)))
        .when(!enabled, |d| d.opacity(0.4))
}

/// A count pill on a sync button.
fn count_badge(id: &str, n: f64, c: &Colors) -> Div {
    let id = id.to_owned();
    div()
        .debug_selector(sel(id))
        .ml(px(2.))
        .min_w(px(14.))
        .px(px(4.))
        .flex()
        .justify_center()
        .rounded_full()
        .bg(a(c.accent, 20.))
        .font_family(fonts::MONO)
        .map(text_px(10., 12.))
        .text_color(h(c.accent))
        .child(js_number(n))
}

/// `StatusIcon` (ChangesList.tsx:1031).
fn status_icon(code: &str, c: &Colors) -> AnyElement {
    let (name, tone) = match code {
        "A" => ("FilePlus", h(step("emerald-400"))),
        "M" | "T" => ("FileDiff", h(step("amber-400"))),
        "D" => ("FileX", h(step("red-400"))),
        "R" | "C" => ("ArrowRightLeft", h(step("sky-400"))),
        "?" => ("FileQuestion", h(c.muted)),
        _ => ("FileDiff", h(c.muted)),
    };
    icon(name, 12., tone)
}

const ROW_INSET_PX: f32 = 12.;
const INDENT_STEP_PX: f32 = 18.;
const PANEL_WIDTH: f32 = 360.;

/// The page's ids for its requests: the page they belong to and the ticket.
struct Mounted {
    page: GitPage,
    generation: u64,
}

/// A code editor the file view shows, and the decorations it carries.
struct CodeView {
    path: String,
    /// The model's revision (or the old text) the editor's text is from.
    shown: u64,
    text_for: String,
    state: Entity<EditorState>,
    stripes: RangeDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    gutter: GutterDecorationCollection,
    /// The diff (and dirtiness) the decorations were computed for.
    marks_for: Option<(String, bool)>,
    /// Split's scroll sync: the scroll top last seen, and the passes left
    /// to absorb the echo of a scroll we set (the TS's `ignoreNextEvents`).
    seen_top: f32,
    echo: u8,
    _sub: Option<Subscription>,
}

pub struct GitScreen {
    data: Arc<dyn GitData>,
    mounted: Option<Mounted>,
    /// The toggles as last read or written (U12f).
    prefs: Prefs,
    /// A file window's workspace and pick (`None`: the page).
    window_of: Option<(Scope, DiffSelection)>,
    /// The file windows this page opened.
    windows: Vec<(AnyWindowHandle, Entity<GitScreen>)>,
    /// The prompt's `running` at the last draw (its end refocuses it).
    prompt_running: bool,
    console_input: Option<Entity<InputState>>,
    console_shown: Option<u64>,
    console_placeholder: Option<&'static str>,
    console_scroll: ScrollHandle,
    /// The entries count / open state the body was last scrolled for.
    console_scrolled: (usize, bool),
    menu_focus: Option<FocusHandle>,
    menu_focused: bool,
    /// The pointer over the Git submenu's trigger row / its panel, and
    /// whether it was over either at the last draw: leaving both closes the
    /// submenu (ChangeContextMenu.tsx:478, the wrapper's `onMouseLeave`).
    sub_hover: (bool, bool),
    sub_inside: bool,
    focus_commit: bool,
    editor_view: Option<CodeView>,
    old_view: Option<CodeView>,
    generation: u64,
    theme: ThemeName,
    /// `claudius.git.groupByDirectory`: kept across mounts.
    group_by_directory: bool,
    view_options_open: bool,
    hidden: bool,
    focus: Option<FocusHandle>,
    message: Option<Entity<TextareaState>>,
    /// The commit box revision the text area shows.
    shown_revision: Option<(u64, u64)>,
    /// The placeholder and disabled state the text area shows.
    shown_placeholder: Option<(&'static str, bool)>,
    branch_filter: Option<Entity<InputState>>,
    prompt_input: Option<Entity<InputState>>,
    /// The prompt the input was last filled for.
    prompt_shown: Option<BranchPrompt>,
    /// Where the press that closed the branch popover from outside was:
    /// the chip's click on that same press doesn't reopen it (the TS
    /// outside-click `ref` wraps the chip too, BranchSwitcher.tsx:447).
    popover_closed_at: Option<Point<Pixels>>,
    poll_timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<GitEvent> for GitScreen {}

/// The request `req` answered, as a [`Reply`].
fn request(data: &Arc<dyn GitData>, ws: &str, req: Req) -> BoxFuture<'static, Reply> {
    match req {
        Req::Status => {
            let started = Instant::now();
            let f = data.status(ws);
            async move {
                let r = f.await;
                Reply::Status(r, started.elapsed().as_secs_f64() * 1000.)
            }
            .boxed()
        }
        Req::Diff { path, mode } => data.diff(ws, &path, mode).map(Reply::Diff).boxed(),
        Req::Stage { paths, op } => data.stage(ws, &paths, op).map(Reply::Done).boxed(),
        Req::Commit {
            message,
            stage_paths,
        } => data
            .commit(ws, &message, &stage_paths)
            .map(Reply::Commit)
            .boxed(),
        Req::CommitMessage { paths } => data.commit_message(ws, &paths).map(Reply::Text).boxed(),
        Req::GetDraft => data.commit_draft(ws).map(Reply::Text).boxed(),
        Req::SaveDraft { message } => data
            .save_commit_draft(ws, &message)
            .map(Reply::Done)
            .boxed(),
        Req::ClearDraft => data.clear_commit_draft(ws).map(Reply::Done).boxed(),
        Req::Branches => data.branches(ws).map(Reply::Branches).boxed(),
        Req::Checkout {
            name,
            create,
            start_point,
        } => data
            .checkout(ws, &name, create, start_point.as_deref())
            .map(Reply::Done)
            .boxed(),
        Req::Rename { old_name, new_name } => data
            .rename_branch(ws, &old_name, &new_name)
            .map(Reply::Output)
            .boxed(),
        Req::Delete { name, target } => data
            .delete_branch(ws, &name, target)
            .map(Reply::Output)
            .boxed(),
        Req::Compare { base, head } => data
            .compare_branches(ws, &base, &head)
            .map(Reply::Output)
            .boxed(),
        Req::DiffWithWorktree { head } => data
            .diff_with_worktree(ws, &head)
            .map(Reply::Output)
            .boxed(),
        Req::Merge { name } => data.merge(ws, &name).map(Reply::Merge).boxed(),
        Req::Rebase {
            onto,
            checkout_branch,
        } => data
            .rebase(ws, &onto, checkout_branch.as_deref())
            .map(Reply::Merge)
            .boxed(),
        Req::PullMerge => data.pull_merge(ws).map(Reply::Merge).boxed(),
        Req::Remote { op } => data.remote(ws, op).map(Reply::Output).boxed(),
        Req::PrStatus => data.pr_status(ws).map(Reply::Pr).boxed(),
        Req::ReadFile { path } => data.read_file(ws, &path).map(Reply::File).boxed(),
        Req::SaveFile { path, text } => data.save_file(ws, &path, &text).map(Reply::Done).boxed(),
        Req::Show { path, rev } => data.show(ws, &path, &rev).map(Reply::Text).boxed(),
        Req::Shell { command } => data.shell(ws, &command).map(Reply::Shell).boxed(),
        Req::Reveal { path } => data.reveal(ws, &path).map(Reply::Done).boxed(),
    }
}

impl GitScreen {
    /// The screen over `data`, showing nothing until [`Self::sync`].
    pub fn new(data: Arc<dyn GitData>, _cx: &mut Context<Self>) -> Self {
        GitScreen {
            data,
            mounted: None,
            prefs: Prefs::default(),
            window_of: None,
            windows: Vec::new(),
            prompt_running: false,
            console_input: None,
            console_shown: None,
            console_placeholder: None,
            console_scroll: ScrollHandle::new(),
            console_scrolled: (0, false),
            menu_focus: None,
            menu_focused: false,
            sub_hover: (false, false),
            sub_inside: false,
            focus_commit: false,
            editor_view: None,
            old_view: None,
            generation: 0,
            theme: ThemeName::Dark,
            group_by_directory: false,
            view_options_open: false,
            hidden: false,
            focus: None,
            message: None,
            shown_revision: None,
            shown_placeholder: None,
            branch_filter: None,
            prompt_input: None,
            prompt_shown: None,
            popover_closed_at: None,
            poll_timer: None,
            _subscriptions: Vec::new(),
        }
    }

    /// The page state (tests, the screenshots).
    pub fn page(&self) -> Option<&GitPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The route showed (`Some`) or left (`None`) the Git page of a
    /// workspace: a new workspace mounts a new page, the same one keeps it.
    pub fn sync(&mut self, scope: Option<Scope>, theme: ThemeName, cx: &mut Context<Self>) {
        let theme_changed = self.theme != theme;
        self.theme = theme;
        match (scope, self.mounted.as_mut()) {
            (None, None) => {}
            (None, Some(_)) => self.unmount(),
            (Some(s), Some(m)) if m.page.scope().id == s.id => {
                if m.page.scope() != &s {
                    m.page.set_scope(s);
                    cx.notify();
                }
            }
            (Some(s), _) => {
                self.unmount();
                self.generation += 1;
                let (mut page, outs) = GitPage::new(s);
                self.apply_prefs(&mut page);
                self.mounted = Some(Mounted {
                    page,
                    generation: self.generation,
                });
                self.shown_revision = None;
                // The page's effects write the console's state on mount.
                let p = self.prefs.clone();
                self.store(CONSOLE_OPEN_KEY, flag(p.console_open), cx);
                self.store(CONSOLE_HEIGHT_KEY, js_number(p.console_height), cx);
                self.run(outs, cx);
            }
        }
        if theme_changed {
            cx.notify();
        }
    }

    fn unmount(&mut self) {
        if let Some(mut m) = self.mounted.take() {
            m.page.dispose();
        }
        self.poll_timer = None;
        self.view_options_open = false;
        self.prompt_shown = None;
        self.editor_view = None;
        self.old_view = None;
        self.console_shown = None;
        self.menu_focused = false;
    }

    /// The toggles from the host's `localStorage` (U12f): read once, as the
    /// page's `useState` initializers do; every mount after starts from
    /// them, and every change is written back ([`GitEvent::Store`]).
    pub fn load_prefs(&mut self, get: impl Fn(&str) -> Option<String>) {
        self.set_prefs(Prefs::read(get));
    }

    /// The toggles as given (a file window starts from its page's).
    pub fn set_prefs(&mut self, prefs: Prefs) {
        self.group_by_directory = prefs.group_by_directory;
        self.prefs = prefs;
        if let Some(m) = self.mounted.as_mut() {
            let p = self.prefs.clone();
            m.page.group_by_directory = p.group_by_directory;
            m.page.console.open = p.console_open;
            m.page.console.height = p.console_height;
            m.page.split_mode = p.split_mode;
        }
    }

    /// The toggles as the screen holds them.
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    fn apply_prefs(&self, page: &mut GitPage) {
        page.group_by_directory = self.prefs.group_by_directory;
        page.console.open = self.prefs.console_open;
        page.console.height = self.prefs.console_height;
        page.split_mode = self.prefs.split_mode;
    }

    fn store(&mut self, key: &str, value: String, cx: &mut Context<Self>) {
        cx.emit(GitEvent::Store {
            key: key.into(),
            value,
        });
    }

    /// The page's toggles into the store when they change (the TS's
    /// `useEffect`s on `consoleOpen` / `splitMode`, and the Group By
    /// handler's write).
    fn persist(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let (open, split, by_dir) = (
            m.page.console.open,
            m.page.split_mode,
            m.page.group_by_directory,
        );
        if open != self.prefs.console_open {
            self.prefs.console_open = open;
            self.store(CONSOLE_OPEN_KEY, flag(open), cx);
        }
        if split != self.prefs.split_mode {
            self.prefs.split_mode = split;
            self.store(SPLIT_MODE_KEY, flag(split), cx);
        }
        if by_dir != self.prefs.group_by_directory {
            self.prefs.group_by_directory = by_dir;
            self.group_by_directory = by_dir;
            self.store(GROUP_BY_DIR_KEY, flag(by_dir), cx);
        }
    }

    /// The pop-out window's screen (`/<ws>/git/file?path=&mode=`): the
    /// header, and the change's file view over its own status poll.
    pub fn file_window(
        data: Arc<dyn GitData>,
        scope: Scope,
        sel: DiffSelection,
        theme: ThemeName,
        prefs: Prefs,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut s = GitScreen::new(data, cx);
        s.theme = theme;
        s.set_prefs(prefs);
        s.window_of = Some((scope.clone(), sel.clone()));
        s.generation += 1;
        let (mut page, outs) = GitPage::new_window(scope, &sel.path, Some(sel.mode));
        s.apply_prefs(&mut page);
        s.mounted = Some(Mounted {
            page,
            generation: s.generation,
        });
        s.run(outs, cx);
        s
    }

    /// Whether this screen is a file window.
    pub fn is_file_window(&self) -> bool {
        self.window_of.is_some()
    }

    /// The file windows this page opened, and their screens (tests).
    pub fn file_windows(&self) -> Vec<(AnyWindowHandle, Entity<GitScreen>)> {
        self.windows.clone()
    }

    /// `openGitFileWindow(wsId, sel)`: a second window (1100 × 800) over
    /// the same data, its toggles shared with this page.
    pub fn open_file_window(&mut self, sel: DiffSelection, cx: &mut Context<Self>) {
        cx.emit(GitEvent::OpenInWindow(sel.clone()));
        let Some(scope) = self.mounted.as_ref().map(|m| m.page.scope().clone()) else {
            return;
        };
        let (data, theme, prefs) = (self.data.clone(), self.theme, self.prefs.clone());
        // `window.open(url, "_blank", "popup,width=1100,height=800")`: a
        // new window each time, titled as the app's pages are
        // (app/layout.tsx's "Claudius").
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1100.), px(800.)),
                cx,
            ))),
            titlebar: Some(gpui_kit::TitlebarOptions {
                title: Some(FILE_WINDOW_TITLE.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, move |_window, cx| {
            cx.new(|cx| GitScreen::file_window(data, scope, sel, theme, prefs, cx))
        });
        let Ok((handle, child)) = opened else {
            return;
        };
        let sub = cx.subscribe(&child, |this: &mut Self, _, ev: &GitEvent, cx| match ev {
            GitEvent::Store { key, value } => {
                if key == SPLIT_MODE_KEY {
                    this.prefs.split_mode = value == "1";
                    if let Some(m) = this.mounted.as_mut() {
                        let outs = m.page.set_split_mode(value == "1");
                        this.run(outs, cx);
                    }
                }
                cx.emit(ev.clone());
            }
            GitEvent::Navigate(_) => cx.emit(ev.clone()),
            _ => {}
        });
        self._subscriptions.push(sub);
        self.windows.push((handle, child));
    }

    /// Runs a page step and carries out what it returns.
    pub fn act(&mut self, f: impl FnOnce(&mut GitPage) -> Vec<Out>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let outs = f(&mut m.page);
        self.run(outs, cx);
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let generation = m.generation;
        let ws = m.page.scope().id.clone();
        for out in outs {
            match out {
                Out::Send(ticket, req) => {
                    let fut = request(&self.data, &ws, req);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                                this.act(|p| p.reply(ticket, reply), cx);
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Arm { timer, ms } => {
                    let delay = Duration::from_millis(ms.max(0.) as u64);
                    self.poll_timer = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(delay).await;
                        this.update(cx, |this, cx| {
                            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                                let visible = !this.hidden;
                                this.act(|p| p.timer_fired(timer, visible), cx);
                            }
                        })
                        .ok();
                    }));
                }
                Out::Navigate(url) => cx.emit(GitEvent::Navigate(url)),
                Out::After { ms, then } => {
                    let delay = Duration::from_millis(ms.max(0.) as u64);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(delay).await;
                        this.update(cx, |this, cx| {
                            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                                this.act(|p| p.later(then), cx);
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Clipboard(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Out::SavePatch { file_name, text } => {
                    // The browser's download: the user picks where (the
                    // Downloads folder first).
                    let dir = std::env::var_os("HOME")
                        .map(|h| std::path::PathBuf::from(h).join("Downloads"))
                        .unwrap_or_default();
                    let picked = cx.prompt_for_new_path(&dir, Some(&file_name));
                    cx.spawn(async move |_, _| {
                        if let Ok(Ok(Some(path))) = picked.await {
                            let _ = std::fs::write(path, text);
                        }
                    })
                    .detach();
                }
                Out::OpenWindow(sel) => self.open_file_window(sel, cx),
                Out::FocusCommit => self.focus_commit = true,
            }
        }
        self.persist(cx);
        cx.notify();
    }

    fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.hidden == hidden {
            return;
        }
        self.hidden = hidden;
        if !hidden {
            self.act(GitPage::became_visible, cx);
        }
    }

    /// The text inputs, the focus and the visibility observer, at the first
    /// draw (the host makes the screen without a window).
    fn ensure_window_parts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_some() {
            return;
        }
        self.focus = Some(cx.focus_handle());
        let message = cx.new(|cx| TextareaState::new(window, cx).rows(3));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search branches…"));
        let prompt = cx.new(|cx| InputState::new(window, cx));
        self._subscriptions = vec![
            cx.subscribe(
                &message,
                |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        if let Some(m) = this.mounted.as_mut()
                            && m.page.commit_box.message() != text
                        {
                            m.page.commit_box.set_message(&text);
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter {
                        secondary: true,
                        shift,
                    } => {
                        if *shift {
                            this.act(GitPage::combo, cx);
                        } else {
                            this.act(GitPage::submit, cx);
                        }
                    }
                    _ => {}
                },
            ),
            cx.subscribe(&filter, |this: &mut Self, input, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let text = input.read(cx).value().to_string();
                    if let Some(m) = this.mounted.as_mut() {
                        m.page.branches.filter = text;
                        cx.notify();
                    }
                }
            }),
            cx.subscribe(&prompt, |this: &mut Self, input, ev: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    let text = input.read(cx).value().to_string();
                    this.act(|p| p.answer_branch_prompt(Some(&text)), cx);
                }
            }),
            cx.observe_window_visibility(window, |this: &mut Self, v, _window, cx| {
                this.set_hidden(v == WindowVisibility::Hidden, cx);
            }),
        ];
        self.message = Some(message);
        self.branch_filter = Some(filter);
        self.prompt_input = Some(prompt);
    }

    /// The model's text into the inputs: a reset of the commit box, the
    /// popover's filter, the prompt's default.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let cb = &m.page.commit_box;
        let rev = (m.generation, cb.revision());
        if self.shown_revision != Some(rev) {
            self.shown_revision = Some(rev);
            let text = cb.message().to_owned();
            if let Some(input) = &self.message {
                input.update(cx, |s, cx| s.set_value(text, window, cx));
            }
        }
        let placeholder = cb.placeholder();
        let generating = cb.generating;
        if self.shown_placeholder != Some((placeholder, generating))
            && let Some(input) = &self.message
        {
            self.shown_placeholder = Some((placeholder, generating));
            input.update(cx, |s, cx| {
                s.set_placeholder(placeholder, window, cx);
                s.set_disabled(generating, cx);
            });
        }
        let filter = m.page.branches.filter.clone();
        if let Some(input) = &self.branch_filter
            && input.read(cx).value().as_ref() != filter
        {
            input.update(cx, |s, cx| s.set_value(filter, window, cx));
        }
        let prompt = m.page.branches.prompt.clone();
        if prompt != self.prompt_shown {
            if let (Some(p), Some(input)) = (&prompt, &self.prompt_input) {
                let value = p.default_value();
                input.update(cx, |s, cx| {
                    s.set_value(value, window, cx);
                    s.focus(window, cx);
                });
            }
            self.prompt_shown = prompt;
        }
    }

    // ---- drawing ----------------------------------------------------------

    fn header(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let busy = p.busy;
        let repo = p.is_repo();
        let sync_ok = p.sync_enabled();
        let stage_ok = p.stage_enabled();
        let ahead = p.ahead();
        let behind = p.behind();
        let label = |b: page::Busy, idle: &'static str, running: &'static str| {
            if busy == Some(b) { running } else { idle }
        };
        let (fg, muted) = (h(c.foreground), h(c.muted));
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .px(px(16.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .map(text_px(12., 16.))
            .child(
                hit("git-chat-link")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(GitEvent::Navigate("/".into()));
                    })),
            )
            .child(div().opacity(0.5).child("·"))
            .child(icon("GitBranch", 14., muted))
            .child(div().font_weight(FontWeight::MEDIUM).child("Git"))
            .child(
                // Shrinks (with an ellipsis) before the buttons do.
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_color(muted)
                    .child(p.scope().root_path.clone()),
            );
        if repo {
            row = row
                .child(div().opacity(0.5).child("·"))
                .child(self.branch_chip(p, c, cx));
        }
        if let Some(ab) = page::ahead_behind(p.data.as_ref()) {
            row = row.child(
                div()
                    .debug_selector(|| "ahead-behind".into())
                    .rounded(px(4.))
                    .bg(h(c.panel_2))
                    .px(px(6.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .map(text_px(10., 12.))
                    .text_color(muted)
                    .child(ab),
            );
        }
        if let Some(badge) = &p.pr_badge {
            row = row.child(pr_badge_element(badge, c, cx));
        }
        let remote = |id: &str, op: crate::data::RemoteOp, cx: &mut Context<Self>| {
            header_button(id, sync_ok, c).when(sync_ok, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.act(|p| p.run_remote(op), cx);
                }))
            })
        };
        let stage = |id: &str, op: crate::data::StageOp, cx: &mut Context<Self>| {
            header_button(id, stage_ok, c).when(stage_ok, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.act(|p| p.run_stage(op), cx);
                }))
            })
        };
        use crate::data::{RemoteOp, StageOp};
        let small = |s: &'static str| div().map(text_px(11., 14.)).child(s);
        let red300 = h(step("red-300"));
        let red_hover = a(step("red-500"), 15.);
        let refresh_ok = !p.status_loading;
        let buttons = div()
            .ml_auto()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                remote("git-fetch", RemoteOp::Fetch, cx)
                    .tooltip(tooltip("git fetch --all --prune".into()))
                    .child(icon("CloudDownload", 12., muted))
                    .child(small(label(page::Busy::Fetch, "Fetch", "Fetching…"))),
            )
            .child(
                remote("git-pull", RemoteOp::Pull, cx)
                    .tooltip(tooltip(page::pull_title(behind)))
                    .child(icon("ArrowDownToLine", 12., muted))
                    .child(small(label(page::Busy::Pull, "Pull", "Pulling…")))
                    .when(behind > 0., |d| {
                        d.child(count_badge("pull-badge", behind, c))
                    }),
            )
            .child(
                header_button("pull-with-claude-button", sync_ok, c)
                    .when(sync_ok, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.act(GitPage::run_pull_with_claude, cx);
                        }))
                    })
                    .tooltip(tooltip(page::pull_resolve_title(behind)))
                    .child(icon("Sparkles", 12., muted))
                    .child(icon("ArrowDownToLine", 12., muted))
                    .child(small(label(page::Busy::Pull, "Pull + resolve", "Pulling…")))
                    .when(behind > 0., |d| {
                        d.child(count_badge("pull-resolve-badge", behind, c))
                    }),
            )
            .child(
                remote("git-push", RemoteOp::Push, cx)
                    .tooltip(tooltip(page::push_title(ahead)))
                    .child(icon("ArrowUpFromLine", 12., muted))
                    .child(small(label(page::Busy::Push, "Push", "Pushing…")))
                    .when(ahead > 0., |d| d.child(count_badge("push-badge", ahead, c))),
            )
            .child(div().mx(px(4.)).h(px(12.)).w(px(1.)).bg(h(c.border)))
            .child(
                stage("git-stage", StageOp::Stage, cx)
                    .tooltip(tooltip("Stage selected".into()))
                    .child(icon("Plus", 12., muted))
                    .child(small("Stage")),
            )
            .child(
                stage("git-unstage", StageOp::Unstage, cx)
                    .tooltip(tooltip("Unstage selected".into()))
                    .child(icon("Minus", 12., muted))
                    .child(small("Unstage")),
            )
            .child(
                header_button_hover("git-rollback", stage_ok, c, red_hover, red300)
                    .when(stage_ok, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.act(|p| p.run_stage(StageOp::Discard), cx);
                        }))
                    })
                    .text_color(red300)
                    .tooltip(tooltip("Discard local changes (rollback)".into()))
                    .child(icon("Undo2", 12., red300))
                    .child(small("Rollback")),
            )
            .child(
                header_button("git-refresh", refresh_ok, c)
                    .w(px(24.))
                    .justify_center()
                    .tooltip(tooltip("Refresh".into()))
                    .child(icon("RefreshCw", 14., muted))
                    .when(refresh_ok, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.act(GitPage::refresh, cx)))
                    }),
            );
        row.child(buttons).into_any_element()
    }

    fn branch_chip(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let current = p.branch_label();
        let enabled = p.busy.is_none() && current.is_some();
        let open = p.branches.open;
        let (panel_2, fg, muted) = (h(c.panel_2), h(c.foreground), h(c.muted));
        let chip = header_button("branch-switcher-button", enabled, c)
            .map(text_px(12., 16.))
            .when(open, |d| d.bg(panel_2).text_color(fg))
            .when(!open, |d| d.text_color(muted))
            .tooltip(tooltip(branches::chip_title(current.as_deref())))
            .child(
                div()
                    .font_family(fonts::MONO)
                    .when(p.detached(), |d| d.text_color(h(step("amber-300"))))
                    .child(branches::chip_label(current.as_deref())),
            )
            .child(div().opacity(0.6).child(icon("ChevronDown", 12., muted)))
            .when(enabled || open, |d| {
                d.on_click(cx.listener(|this, ev: &gpui_kit::ClickEvent, window, cx| {
                    let closed_by_this_press = match ev {
                        gpui_kit::ClickEvent::Mouse(m) => {
                            this.popover_closed_at.take() == Some(m.down.position)
                        }
                        _ => {
                            this.popover_closed_at = None;
                            false
                        }
                    };
                    if closed_by_this_press {
                        return;
                    }
                    this.act(GitPage::toggle_branches, cx);
                    this.focus_filter(window, cx);
                }))
            });
        div()
            .relative()
            .flex_none()
            .child(chip)
            .when(open, |d| d.child(self.branch_popover(p, c, cx)))
            .into_any_element()
    }

    fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.page().is_some_and(|p| p.branches.open);
        if open && let Some(f) = &self.branch_filter {
            f.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn branch_popover(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let b = &p.branches;
        let current = p.branch_label();
        let sections = b.sections();
        let muted = h(c.muted);
        let red300 = h(step("red-300"));
        let mut list = div()
            .id("branch-switcher-list")
            .max_h(px(320.))
            .overflow_y_scroll();
        let section = |label: String| {
            div()
                .px(px(12.))
                .py(px(4.))
                .map(text_px(10., 14.))
                .text_color(muted)
                .child(label.to_uppercase())
        };
        if let Some(cur) = &sections.current {
            list = list.child(
                div()
                    .py(px(4.))
                    .child(section("Current".into()))
                    .child(self.branch_row(b, cur, true, c, cx)),
            );
        }
        if !sections.locals.is_empty() {
            let rows: Vec<AnyElement> = sections
                .other_locals()
                .map(|br| self.branch_row(b, br, false, c, cx))
                .collect();
            list = list.child(
                div()
                    .py(px(4.))
                    .child(section(branches::local_label(p.detached()).into()))
                    .children(rows),
            );
        }
        if !sections.remotes.is_empty() {
            let rows: Vec<AnyElement> = sections
                .remotes
                .iter()
                .map(|br| self.branch_row(b, br, false, c, cx))
                .collect();
            list = list.child(
                div()
                    .py(px(4.))
                    .child(section("Remote".into()))
                    .children(rows),
            );
        }
        if let Some(t) = b.empty_text() {
            list = list.child(
                div()
                    .debug_selector(|| "branch-switcher-empty".into())
                    .px(px(12.))
                    .py(px(16.))
                    .flex()
                    .justify_center()
                    .map(text_px(11., 14.))
                    .text_color(muted)
                    .child(t),
            );
        }
        let error_box = |id: &'static str, text: String| {
            div()
                .debug_selector(move || id.into())
                .flex()
                .items_start()
                .gap(px(6.))
                .px(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(a(step("red-500"), 30.))
                .bg(a(step("red-500"), 10.))
                .map(text_px(11., 14.))
                .text_color(red300)
                .child(text)
        };
        let panel_2 = h(c.panel_2);
        let mut pop = div()
            .id("branch-switcher-popover")
            .debug_selector(|| "branch-switcher-popover".into())
            .occlude()
            .w(px(320.))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .shadow_2xl()
            .text_color(h(c.foreground))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(h(c.border))
                    .child(icon("GitBranch", 12., muted))
                    .child(
                        div()
                            .flex_1()
                            .debug_selector(|| "branch-switcher-search".into())
                            .when_some(self.branch_filter.as_ref(), |d, f| {
                                d.child(
                                    Input::new(f)
                                        .appearance(false)
                                        .h(px(20.))
                                        .text_size(px(12.)),
                                )
                            }),
                    )
                    .child(
                        header_button("branch-switcher-refresh", !b.loading, c)
                            .w(px(20.))
                            .h(px(20.))
                            .justify_center()
                            .tooltip(tooltip("Refresh".into()))
                            .child(icon("RefreshCw", 12., muted))
                            .when(!b.loading, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.act(GitPage::reload_branches, cx);
                                }))
                            }),
                    ),
            );
        if let Some(e) = &b.action_error {
            pop = pop.child(error_box("branch-switcher-action-error", e.clone()));
        }
        if let Some(e) = &b.load_error {
            pop = pop.child(error_box("branch-switcher-load-error", e.clone()));
        }
        pop = pop.child(list).child(
            div().border_t_1().border_color(h(c.border)).child(
                hit("branch-switcher-new")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .hover(move |d| d.bg(panel_2))
                    .child(icon("Plus", 14., h(c.foreground)))
                    .child("New branch…")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(
                            |p| p.branch_action(BranchAction::NewBranch { start_point: None }),
                            cx,
                        );
                    })),
            ),
        );
        let mut menu_el = None;
        if let Some(key) = &b.menu_for
            && let Some(br) = b.branch_for_key(key)
        {
            let items = branches::actions_for(br, current.as_deref());
            let mut menu = div()
                .debug_selector({
                    let id = format!("branch-menu-{}-{}", br.kind, br.name);
                    sel(id)
                })
                .occlude()
                .w(px(288.))
                .rounded(px(8.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .shadow_2xl()
                .overflow_hidden()
                .child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .border_b_1()
                        .border_color(h(c.border))
                        .font_family(fonts::MONO)
                        .map(text_px(10., 14.))
                        .child(br.name.clone()),
                );
            for (i, item) in items.into_iter().enumerate() {
                let enabled = b.item_enabled(&item);
                let danger = item.danger;
                let red_hover = a(step("red-500"), 15.);
                let action = item.action.clone();
                menu = menu.child(
                    hit(format!("branch-menu-item-{i}"))
                        .px(px(12.))
                        .py(px(6.))
                        .map(text_px(12., 16.))
                        .when(danger, |d| d.text_color(red300))
                        .when(!enabled, |d| d.opacity(0.4))
                        .when(enabled, |d| {
                            d.hover(move |d| d.bg(if danger { red_hover } else { panel_2 }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let action = action.clone();
                                    this.act(|p| p.branch_action(action), cx);
                                }))
                        })
                        .child(item.label),
                );
            }
            menu_el = Some(menu);
        }
        // The submenu beside the list, in one box (a click in it isn't
        // outside the popover).
        let outer = div()
            .absolute()
            .left_0()
            .top_full()
            .mt(px(4.))
            .flex()
            .items_start()
            .gap(px(4.))
            .child(pop)
            .children(menu_el);
        deferred(outer.on_mouse_down_out(cx.listener(
            |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                if let Some(m) = this.mounted.as_mut()
                    && m.page.question.is_none()
                    && m.page.branches.prompt.is_none()
                {
                    m.page.branches.close();
                    this.popover_closed_at = Some(ev.position);
                    cx.notify();
                }
            },
        )))
        .with_priority(1)
        .into_any_element()
    }

    fn branch_row(
        &self,
        b: &branches::BranchSwitcher,
        br: &BranchInfo,
        current: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tag = if current {
            "current"
        } else if br.is_remote() {
            "remote"
        } else {
            "local"
        };
        let key = format!("{tag}:{}", br.name);
        let menu_open = b.menu_for.as_deref() == Some(key.as_str());
        let busy = b.busy_name.as_deref() == Some(br.name.as_str());
        let (panel, panel_2, muted, fg) = (h(c.panel), h(c.panel_2), h(c.muted), h(c.foreground));
        let lead = if current {
            icon("Check", 12., h(c.accent))
        } else if br.is_remote() {
            icon("Cloud", 12., muted)
        } else {
            icon("GitBranch", 12., muted)
        };
        let name = br.name.clone();
        let pick = hit(format!("branch-row-{}-{}", br.kind, br.name))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .map(text_px(12., 16.))
            .when(busy, |d| d.opacity(0.6))
            .when(!busy, |d| {
                d.hover(move |d| d.bg(panel_2))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let name = name.clone();
                        this.act(|p| p.branch_action(BranchAction::Checkout(name)), cx);
                    }))
            })
            .tooltip(tooltip(br.name.clone()))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .child(br.name.clone()),
            )
            .when_some(br.upstream.clone().filter(|_| br.is_local()), |d, up| {
                d.child(
                    div()
                        .flex_none()
                        .font_family(fonts::MONO)
                        .map(text_px(10., 14.))
                        .text_color(muted)
                        .child(up),
                )
            });
        let toggle = hit(format!("branch-actions-{}-{}", br.kind, br.name))
            .mr(px(4.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(4.))
            .hover(move |d| d.bg(panel).text_color(fg))
            .tooltip(tooltip(
                if menu_open {
                    "Hide branch actions"
                } else {
                    "Show branch actions"
                }
                .into(),
            ))
            .child(icon(
                "ChevronRight",
                12.,
                if menu_open { fg } else { muted },
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(m) = this.mounted.as_mut() {
                    m.page.branches.toggle_menu(&key);
                    cx.notify();
                }
            }));
        div()
            .relative()
            .when(current, |d| d.bg(a(c.panel_2, 60.)))
            .when(menu_open, |d| d.bg(panel_2))
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .child(pick)
                    .child(toggle),
            )
            .into_any_element()
    }

    fn banner(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = p.banner()?.to_owned();
        let red300 = h(step("red-300"));
        let _ = c;
        Some(
            div()
                .debug_selector(|| "git-banner".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(4.))
                .border_b_1()
                .border_color(a(step("red-500"), 30.))
                .bg(a(step("red-500"), 10.))
                .map(text_px(11., 14.))
                .text_color(red300)
                .child(icon("AlertTriangle", 12., red300))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .child(text),
                )
                .child(
                    hit("git-banner-console")
                        .flex_none()
                        .child("View in console →")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.mounted.as_mut() {
                                m.page.console.open = true;
                            }
                            cx.emit(GitEvent::ShowConsole);
                            this.persist(cx);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    fn empty(id: &'static str, text: &'static str, c: &Colors) -> AnyElement {
        div()
            .debug_selector(move || id.into())
            .px(px(16.))
            .py(px(48.))
            .flex()
            .justify_center()
            .map(text_px(14., 20.))
            .text_color(h(c.muted))
            .child(text)
            .into_any_element()
    }

    fn changes(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let Some(data) = &p.data else {
            return Self::empty("git-empty", "Loading…", c);
        };
        if !data.is_repo {
            return Self::empty("git-empty", "This workspace isn't a git repository.", c);
        }
        let groups = p.groups();
        let n = groups.visible_len();
        let all = p.all_checked();
        let muted = h(c.muted);
        let (panel_2, fg) = (h(c.panel_2), h(c.foreground));
        let refreshing = p.status_loading;
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(h(c.border))
            .map(text_px(11., 14.))
            .text_color(muted)
            .child(
                checkbox("changes-select-all".into(), all, n > 0, c).when(n > 0, |d| {
                    let next = all != Some(true);
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(m) = this.mounted.as_mut() {
                            m.page.toggle_all(next);
                            cx.notify();
                        }
                    }))
                }),
            )
            .child("CHANGES")
            .child(div().ml_auto().child(format!("{n} file{}", plural(n))))
            .child(self.view_options(c, cx))
            .child(
                hit("changes-refresh")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(4.))
                    .when(refreshing, |d| d.opacity(0.4))
                    .when(!refreshing, |d| {
                        d.hover(move |d| d.bg(panel_2).text_color(fg))
                            .on_click(cx.listener(|this, _, _, cx| this.act(GitPage::refresh, cx)))
                    })
                    .tooltip(tooltip("Refresh — re-run git status".into()))
                    .child(icon("RefreshCw", 12., muted)),
            );
        if n == 0 {
            return div()
                .map(text_px(12., 16.))
                .child(header)
                .child(Self::empty(
                    "git-empty",
                    "No changes — working tree is clean.",
                    c,
                ))
                .into_any_element();
        }
        let mut list = div()
            .debug_selector(|| "changes-list".into())
            .map(text_px(12., 16.))
            .child(header);
        for (key, mode, title) in GROUPS {
            let items = groups.get(key);
            if items.is_empty() {
                continue;
            }
            let collapsed = p.collapsed_groups.contains(&key);
            let fg80 = a(c.foreground, 80.);
            let mut group = div().border_b_1().border_color(a(c.border, 60.)).child(
                hit(format!("changes-group-{}", key.as_str()))
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(px(4.))
                    .px(px(12.))
                    .py(px(4.))
                    .map(text_px(11., 14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg80)
                    .hover(move |d| d.bg(panel_2))
                    .child(icon(
                        if collapsed {
                            "ChevronRight"
                        } else {
                            "ChevronDown"
                        },
                        12.,
                        muted,
                    ))
                    .child(title)
                    .child(
                        div()
                            .ml(px(4.))
                            .text_color(muted)
                            .child(items.len().to_string()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(m) = this.mounted.as_mut() {
                            m.page.toggle_group(key);
                            cx.notify();
                        }
                    })),
            );
            if !collapsed {
                if p.group_by_directory {
                    let tree = changes::build_dir_tree(items);
                    group = group.children(self.dir_children(p, &tree, mode, 0, c, cx));
                } else {
                    for f in items {
                        group = group.child(self.file_row(p, f, mode, 0, false, c, cx));
                    }
                }
            }
            list = list.child(group);
        }
        list.into_any_element()
    }

    fn view_options(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let open = self.view_options_open;
        let (panel_2, fg, muted) = (h(c.panel_2), h(c.foreground), h(c.muted));
        let button = hit("changes-view-options")
            .flex()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(4.))
            .when(open, |d| d.bg(panel_2))
            .hover(move |d| d.bg(panel_2).text_color(fg))
            .tooltip(tooltip("View options".into()))
            .child(icon("Eye", 12., if open { fg } else { muted }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.view_options_open = !this.view_options_open;
                cx.notify();
            }));
        let by_dir = self.group_by_directory;
        div()
            .relative()
            .child(button)
            .when(open, |d| {
                d.child(
                    deferred(
                        div()
                            .id("changes-view-options-menu")
                            .occlude()
                            .absolute()
                            .right_0()
                            .top_full()
                            .mt(px(4.))
                            .min_w(px(160.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.border))
                            .bg(h(c.panel))
                            .p(px(4.))
                            .shadow_lg()
                            .map(text_px(12., 16.))
                            .child(
                                div()
                                    .px(px(8.))
                                    .pb(px(4.))
                                    .pt(px(2.))
                                    .map(text_px(11., 14.))
                                    .text_color(muted)
                                    .child("Group By"),
                            )
                            .child(
                                hit("changes-group-by-directory")
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .rounded(px(4.))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .text_color(fg)
                                    .hover(move |d| d.bg(panel_2))
                                    .child(
                                        div()
                                            .size(px(12.))
                                            .when(by_dir, |d| d.child(icon("Check", 12., fg))),
                                    )
                                    .child("Directory")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.view_options_open = false;
                                        if let Some(m) = this.mounted.as_mut() {
                                            m.page.group_by_directory = !by_dir;
                                        }
                                        this.persist(cx);
                                        cx.notify();
                                    })),
                            )
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.view_options_open = false;
                                cx.notify();
                            })),
                    )
                    .with_priority(1),
                )
            })
            .into_any_element()
    }

    fn dir_children(
        &self,
        p: &GitPage,
        node: &DirNode,
        mode: DiffMode,
        depth: usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for d in &node.dirs {
            out.extend(self.dir_row(p, d, mode, depth, c, cx));
        }
        for f in &node.files {
            out.push(self.file_row(p, f, mode, depth, true, c, cx));
        }
        out
    }

    fn dir_row(
        &self,
        p: &GitPage,
        node: &DirNode,
        mode: DiffMode,
        depth: usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let key = changes::dir_key(mode, &node.path);
        let collapsed = p.collapsed_dirs.contains(&key);
        let state = changes::dir_checked(node, |path| p.checked.contains(path));
        let (panel_2, muted) = (h(c.panel_2), h(c.muted));
        let paths = node.file_paths.clone();
        let next = state != Some(true);
        let k1 = key.clone();
        let row = hit(format!("changes-dir-{}-{}", mode.as_str(), node.path))
            .flex()
            .items_center()
            .gap(px(6.))
            .py(px(2.))
            .pr(px(12.))
            .pl(px(ROW_INSET_PX + depth as f32 * INDENT_STEP_PX))
            .hover(move |d| d.bg(panel_2))
            .tooltip(tooltip(node.path.clone()))
            .child(icon(
                if collapsed {
                    "ChevronRight"
                } else {
                    "ChevronDown"
                },
                12.,
                muted,
            ))
            .child(
                checkbox(
                    format!("changes-dir-check-{}-{}", mode.as_str(), node.path),
                    state,
                    true,
                    c,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(m) = this.mounted.as_mut() {
                        m.page.toggle_dir(&paths, next);
                        cx.notify();
                    }
                })),
            )
            .child(icon("Folder", 12., muted))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .child(node.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .child(node.file_paths.len().to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(m) = this.mounted.as_mut() {
                    m.page.toggle_dir_collapsed(&k1);
                    cx.notify();
                }
            }));
        let mut out = vec![row.into_any_element()];
        if !collapsed {
            out.extend(self.dir_children(p, node, mode, depth + 1, c, cx));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn file_row(
        &self,
        p: &GitPage,
        f: &GitFileChange,
        mode: DiffMode,
        depth: usize,
        grouped: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_sel = p
            .selected
            .as_ref()
            .is_some_and(|s| s.path == f.path && s.mode == mode);
        let deleting = p.deleting_path.as_deref() == Some(f.path.as_str());
        let untracked_row = mode == DiffMode::Untracked;
        let (panel, panel_2, muted, fg) = (h(c.panel), h(c.panel_2), h(c.muted), h(c.foreground));
        let group = SharedString::from(format!("row-{}-{}", mode.as_str(), f.path));
        let hover_action = |id: String| {
            hit(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(16.))
                .rounded(px(4.))
                .when(!is_sel, |d| d.opacity(0.))
                .group_hover(group.clone(), |s| s.opacity(1.))
                .when(deleting, |d| d.opacity(0.4))
        };
        let path = f.path.clone();
        let check_path = f.path.clone();
        let checked = p.checked.contains(&f.path);
        let selection = DiffSelection::new(&f.path, mode);
        let (s1, s2, s3) = (selection.clone(), selection.clone(), selection.clone());
        let mut label = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .child(status_icon(changes::status_char_for_group(f, mode), c));
        if changes::is_partial_stage(f) {
            label = label.child(
                div()
                    .id(ElementId::Name(
                        format!("partial-{}-{}", mode.as_str(), f.path).into(),
                    ))
                    .flex_none()
                    .rounded(px(3.))
                    .bg(a(step("amber-500"), 15.))
                    .px(px(4.))
                    .font_family(fonts::MONO)
                    .map(text_px(9., 12.))
                    .text_color(h(step("amber-300")))
                    .tooltip(tooltip(changes::partial_title(f)))
                    .child(format!("+{}", f.worktree)),
            );
        }
        label = label.child(
            div()
                .min_w_0()
                .truncate()
                .font_family(fonts::MONO)
                .child(changes::display_path(f, mode, grouped)),
        );
        let row = div()
            .id(ElementId::Name(
                format!("change-row-{}-{}", mode.as_str(), f.path).into(),
            ))
            .debug_selector(sel(format!("change-row-{}-{}", mode.as_str(), f.path)))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(6.))
            .py(px(2.))
            .pr(px(12.))
            .pl(px(ROW_INSET_PX + depth as f32 * INDENT_STEP_PX))
            .hover(move |d| d.bg(panel_2))
            .when(is_sel, |d| d.bg(panel_2))
            .tooltip(tooltip(changes::row_title(f, mode, true)))
            .child(
                checkbox(
                    format!("change-check-{}-{}", mode.as_str(), f.path),
                    Some(checked),
                    true,
                    c,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(m) = this.mounted.as_mut() {
                        m.page.toggle_check(&check_path, !checked);
                        cx.notify();
                    }
                })),
            )
            .child(label)
            .child(
                hover_action(format!("changes-open-window-{}-{}", mode.as_str(), f.path))
                    .hover(move |d| d.bg(panel).text_color(fg))
                    .tooltip(tooltip("Open in new window".into()))
                    .child(icon("ExternalLink", 12., muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_file_window(s1.clone(), cx);
                    })),
            )
            .when(!untracked_row, |d| {
                let path = path.clone();
                let amber = a(step("amber-500"), 15.);
                d.child(
                    hover_action(format!("changes-revert-{}-{}", mode.as_str(), f.path))
                        .when(!deleting, |d| d.hover(move |d| d.bg(amber)))
                        .tooltip(tooltip("Revert change (restore to HEAD)".into()))
                        .child(icon("Undo2", 12., muted))
                        .when(!deleting, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let path = path.clone();
                                this.act(|p| p.revert_single(&path), cx);
                            }))
                        }),
                )
            })
            .child({
                let path = path.clone();
                let red = a(step("red-500"), 15.);
                hover_action(format!("changes-delete-{}-{}", mode.as_str(), f.path))
                    .when(!deleting, |d| d.hover(move |d| d.bg(red)))
                    .tooltip(tooltip(
                        if untracked_row {
                            "Delete file from disk"
                        } else {
                            "Delete file (git rm — stages deletion)"
                        }
                        .into(),
                    ))
                    .child(icon("Trash2", 12., muted))
                    .when(!deleting, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let path = path.clone();
                            this.act(|p| p.remove_single(&path), cx);
                        }))
                    })
            })
            .on_click(
                cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                    if ev.click_count() >= 2 {
                        this.open_file_window(s2.clone(), cx);
                        return;
                    }
                    let s = s2.clone();
                    this.act(|p| p.select_change(Some(s)), cx);
                    if let Some(f) = &this.focus {
                        window.focus(f, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, window, cx| {
                    let s = s3.clone();
                    let position = ev.position;
                    let vp = window.viewport_size();
                    let (x, y) = (
                        f64::from(f32::from(position.x)),
                        f64::from(f32::from(position.y)),
                    );
                    let (vw, vh) = (
                        f64::from(f32::from(vp.width)),
                        f64::from(f32::from(vp.height)),
                    );
                    this.act(
                        |p| {
                            let out = p.select_change(Some(s.clone()));
                            p.open_menu(&s.path, s.mode, x, y, vw, vh);
                            out
                        },
                        cx,
                    );
                    this.menu_focused = false;
                    cx.emit(GitEvent::ContextMenu {
                        path: s.path,
                        mode: s.mode,
                        position,
                    });
                }),
            );
        row.into_any_element()
    }

    fn commit_box(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let cb = &p.commit_box;
        let n = p.checked.len();
        let busy = p.busy == Some(page::Busy::Commit);
        let can_commit = cb.can_commit(busy, n);
        let can_generate = cb.can_generate(busy, n);
        let combo_enabled = cb.combo_enabled(busy, n);
        let (muted, fg) = (h(c.muted), h(c.foreground));
        let white = h(step("white"));
        let branch = p.branch_label();
        let header = div()
            .debug_selector(|| "commit-header".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(4.))
            .map(text_px(11., 14.))
            .text_color(muted)
            .child(icon("GitCommit", 12., muted))
            .child(
                div()
                    .flex()
                    .child("Commit ")
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(fg)
                            .child(n.to_string()),
                    )
                    .child(format!(" file{}", plural(n)))
                    .when_some(branch, |d, b| {
                        d.child(" to ")
                            .child(div().font_family(fonts::MONO).text_color(fg).child(b))
                    }),
            );
        let area = div()
            .key_context(COMMIT_CONTEXT)
            .debug_selector(|| "commit-message".into())
            .border_y_1()
            .border_color(h(c.border))
            .bg(h(c.background))
            .font_family(fonts::MONO)
            .when(cb.generating, |d| d.opacity(0.6))
            .when_some(self.message.as_ref(), |d, m| {
                d.child(
                    Textarea::new(m)
                        .appearance(false)
                        .disabled(cb.generating)
                        .text_size(px(12.))
                        .px(px(12.))
                        .py(px(8.)),
                )
            })
            .on_action(cx.listener(|this, _: &CommitAndPush, _, cx| {
                this.act(GitPage::combo, cx);
            }));
        let error = cb.error.clone().map(|e| {
            div()
                .debug_selector(|| "commit-error".into())
                .border_b_1()
                .border_color(a(step("red-500"), 30.))
                .bg(a(step("red-500"), 10.))
                .px(px(12.))
                .py(px(4.))
                .map(text_px(11., 14.))
                .text_color(h(step("red-300")))
                .child(e)
        });
        let panel = h(c.panel);
        let generate = hit("commit-generate")
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel_2))
            .px(px(10.))
            .py(px(4.))
            .map(text_px(11., 14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .when(!can_generate, |d| d.opacity(0.4))
            .when(can_generate, |d| {
                d.hover(move |d| d.bg(panel))
                    .on_click(cx.listener(|this, _, _, cx| this.act(GitPage::generate, cx)))
            })
            .tooltip(tooltip(CommitBox::generate_title(n).into()))
            .child(icon("Sparkles", 12., fg))
            .child(cb.generate_label());
        let commit = hit("commit-button")
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .bg(h(c.accent))
            .px(px(12.))
            .py(px(4.))
            .map(text_px(11., 14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(white)
            .when(!can_commit, |d| d.opacity(0.4))
            .when(can_commit, |d| {
                d.hover(|d| d.opacity(0.9))
                    .on_click(cx.listener(|this, _, _, cx| this.act(GitPage::submit, cx)))
            })
            .child(icon("GitCommit", 12., white))
            .child(CommitBox::commit_label(busy));
        let in_flight = cb.combo_step.is_some();
        let combo_bg = if cb.cancelling {
            h(c.panel_2)
        } else if in_flight {
            h(step("red-600"))
        } else {
            h(c.accent)
        };
        let combo_fg = if cb.cancelling { muted } else { white };
        let combo = hit("commit-and-push-button")
            .flex()
            .items_center()
            .gap(px(6.))
            .whitespace_nowrap()
            .rounded(px(6.))
            .bg(combo_bg)
            .px(px(10.))
            .py(px(4.))
            .map(text_px(11., 14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(combo_fg)
            .when(!combo_enabled, |d| d.opacity(0.4))
            .when(combo_enabled, |d| {
                d.hover(|d| d.opacity(0.9))
                    .on_click(cx.listener(|this, _, _, cx| this.act(GitPage::combo, cx)))
            })
            .tooltip(tooltip(cb.combo_title(n)))
            .map(|d| {
                if cb.cancelling {
                    d.child(icon("Loader2", 12., combo_fg))
                } else if in_flight {
                    d.child(icon("StopCircle", 12., combo_fg))
                } else {
                    d.child(icon("Sparkles", 12., combo_fg)).child(icon(
                        "ArrowUpFromLine",
                        12.,
                        combo_fg,
                    ))
                }
            })
            .child(cb.combo_label());
        div()
            .debug_selector(|| "commit-box".into())
            .flex()
            .flex_none()
            .flex_col()
            .border_t_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .child(header)
            .child(area)
            .children(error)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_x(px(8.))
                    .gap_y(px(6.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        div()
                            .id("commit-hint")
                            .min_w_0()
                            .truncate()
                            .map(text_px(10., 14.))
                            .text_color(muted)
                            .tooltip(tooltip(
                                "⌘/Ctrl + Enter to commit · add ⇧ to also push".into(),
                            ))
                            .child("⌘/Ctrl + ⏎ · ⇧⏎ for + push"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .child(generate)
                            .child(div().h(px(14.)).w(px(1.)).bg(h(c.border)))
                            .child(commit)
                            .child(combo),
                    ),
            )
            .into_any_element()
    }

    fn diff_pane(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let muted = h(c.muted);
        let Some(selected) = p.selected.clone() else {
            return div()
                .debug_selector(|| "diff-none".into())
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .map(text_px(14., 20.))
                .text_color(muted)
                .child("Pick a changed file to see the diff.")
                .into_any_element();
        };
        let (panel, panel_2, fg) = (h(c.panel), h(c.panel_2), h(c.foreground));
        let accent20 = a(c.accent, 20.);
        let mode_tab = |m: DiffMode, cx: &mut Context<Self>| {
            let on = selected.mode == m;
            hit(format!("diff-mode-{}", m.as_str()))
                .px(px(8.))
                .py(px(2.))
                .when(m == DiffMode::Worktree, |d| {
                    d.border_l_1().border_color(h(c.border))
                })
                .when(on, |d| d.bg(accent20).text_color(fg))
                .when(!on, |d| d.text_color(muted).hover(move |d| d.bg(panel_2)))
                .child(m.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.act(|p| p.set_diff_mode(m), cx);
                }))
        };
        let mode = if p.needs_mode_toggle() {
            div()
                .debug_selector(|| "diff-mode-toggle".into())
                .flex()
                .flex_none()
                .overflow_hidden()
                .rounded(px(4.))
                .border_1()
                .border_color(h(c.border))
                .bg(panel)
                .map(text_px(10., 14.))
                .child(mode_tab(DiffMode::Staged, cx))
                .child(mode_tab(DiffMode::Worktree, cx))
                .into_any_element()
        } else {
            div()
                .debug_selector(|| "diff-mode-label".into())
                .flex_none()
                .rounded(px(4.))
                .bg(panel)
                .px(px(6.))
                .py(px(2.))
                .map(text_px(10., 14.))
                .text_color(muted)
                .child(selected.mode.label())
                .into_any_element()
        };
        let s = selected.clone();
        let split = p.split_mode;
        let untracked = selected.mode == DiffMode::Untracked;
        let layout_tab = |id: &'static str, label: &'static str, on: bool, enabled: bool| {
            hit(id)
                .px(px(8.))
                .py(px(2.))
                .when(on, |d| d.bg(accent20).text_color(fg))
                .when(!on, |d| d.text_color(muted))
                .when(!on && enabled, |d| d.hover(move |d| d.bg(panel_2)))
                .when(!enabled, |d| d.opacity(0.4))
                .child(label)
        };
        let layout = div()
            .debug_selector(|| "diff-layout-toggle".into())
            .ml_auto()
            .flex()
            .flex_none()
            .overflow_hidden()
            .rounded(px(4.))
            .border_1()
            .border_color(h(c.border))
            .bg(panel)
            .map(text_px(10., 14.))
            .child(
                layout_tab("diff-layout-unified", "Unified", !split, true)
                    .tooltip(tooltip(
                        "Unified — single editable panel with diff highlights".into(),
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(|p| p.set_split_mode(false), cx);
                    })),
            )
            .child(
                layout_tab("diff-layout-split", "Split", split, !untracked)
                    .border_l_1()
                    .border_color(h(c.border))
                    .tooltip(tooltip(
                        if untracked {
                            "Untracked files have no old version to compare"
                        } else {
                            "Side-by-side — old left, current right"
                        }
                        .into(),
                    ))
                    .when(!untracked, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.act(|p| p.set_split_mode(true), cx);
                        }))
                    }),
            );
        let in_window = self.window_of.is_some();
        let header = div()
            .debug_selector(|| "diff-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .px(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .map(text_px(12., 16.))
            .child(
                div()
                    .id("diff-path")
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .tooltip(tooltip(selected.path.clone()))
                    .child(selected.path.clone()),
            )
            .child(mode)
            .child(layout)
            .when(!in_window, |d| {
                d.child(
                    hit("diff-open-window")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(20.))
                        .rounded(px(4.))
                        .hover(move |d| d.bg(panel_2).text_color(fg))
                        .tooltip(tooltip("Open in new window".into()))
                        .child(icon("ExternalLink", 12., muted))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_file_window(s.clone(), cx);
                        })),
                )
            });
        if p.can_edit() {
            return div()
                .debug_selector(|| "diff-pane".into())
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(header)
                .child(self.file_editor(p, c, cx))
                .into_any_element();
        }
        let d = &p.diff;
        let payload = d.payload.clone().unwrap_or_default();
        let body = match diff_view(&payload.diff, payload.binary, d.loading, d.error.as_deref()) {
            DiffView::Loading => centered("diff-loading", "Loading diff…", c),
            DiffView::Binary => centered("diff-binary", "Binary file — diff not shown.", c),
            DiffView::Empty => centered("diff-empty", "No textual changes.", c),
            DiffView::Error(e) => div()
                .debug_selector(|| "diff-error".into())
                .m(px(12.))
                .rounded(px(6.))
                .border_1()
                .border_color(a(step("red-500"), 30.))
                .bg(a(step("red-500"), 10.))
                .px(px(12.))
                .py(px(8.))
                .map(text_px(12., 16.))
                .text_color(h(step("red-300")))
                .child(e)
                .into_any_element(),
            DiffView::Rows(lines) => diff_rows(&lines, c),
        };
        div()
            .debug_selector(|| "diff-pane".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn question(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let q = p.question.as_ref()?;
        let card =
            div()
                .debug_selector(|| "git-question".into())
                .child(div().text_size(px(13.)).child(q.message.clone()))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            dialog_button("git-question-cancel", "Cancel", false, c).on_click(
                                cx.listener(|this, _, _, cx| this.act(|p| p.answer(false), cx)),
                            ),
                        )
                        .child(dialog_button("git-question-ok", "OK", true, c).on_click(
                            cx.listener(|this, _, _, cx| this.act(|p| p.answer(true), cx)),
                        )),
                );
        Some(dialog(card, c))
    }

    fn prompt(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = p.branches.prompt.as_ref()?;
        let input = self.prompt_input.clone()?;
        let card =
            div()
                .debug_selector(|| "git-prompt".into())
                .child(div().text_size(px(13.)).child(prompt.label()))
                .child(
                    div()
                        .debug_selector(|| "git-prompt-input".into())
                        .child(Input::new(&input).h(px(26.)).text_size(px(12.))),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            dialog_button("git-prompt-cancel", "Cancel", false, c).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.act(|p| p.answer_branch_prompt(None), cx)
                                }),
                            ),
                        )
                        .child(dialog_button("git-prompt-ok", "OK", true, c).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let text = input.read(cx).value().to_string();
                                this.act(|p| p.answer_branch_prompt(Some(&text)), cx);
                            }),
                        )),
                );
        Some(dialog(card, c))
    }
}

fn centered(id: &'static str, text: &'static str, c: &Colors) -> AnyElement {
    div()
        .debug_selector(move || id.into())
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .map(text_px(12., 16.))
        .text_color(h(c.muted))
        .child(text)
        .into_any_element()
}

/// `<DiffViewer diff={diff} binary={binary} />` with no loading or error
/// (the `/diff` overlay's, U10b1): the binary notice, "No textual
/// changes.", or the table.
pub fn diff_viewer(diff: &str, binary: bool, theme: ThemeName) -> AnyElement {
    let c = Colors::of(theme);
    match diff_view(diff, binary, false, None) {
        DiffView::Binary => centered("diff-binary", "Binary file — diff not shown.", &c),
        DiffView::Rows(lines) => diff_rows(&lines, &c),
        _ => centered("diff-empty", "No textual changes.", &c),
    }
}

/// The `DiffViewer` table (DiffViewer.tsx:96).
fn diff_rows(lines: &[Line], c: &Colors) -> AnyElement {
    let muted = h(c.muted);
    let gutter_border = a(c.border, 40.);
    let width = |n: usize| px(16. + 7. * n.max(1) as f32);
    let left_w = width(
        lines
            .iter()
            .map(|l| l.gutter_left().len())
            .max()
            .unwrap_or(1),
    );
    let right_w = width(
        lines
            .iter()
            .map(|l| l.gutter_right().len())
            .max()
            .unwrap_or(1),
    );
    let rows = lines.iter().enumerate().map(|(i, l)| {
        let (bg, fg) = match l {
            Line::Add { .. } => (
                Some(a(step("emerald-500"), 10.)),
                Some(h(step("emerald-100"))),
            ),
            Line::Del { .. } => (Some(a(step("red-500"), 10.)), Some(h(step("red-100")))),
            Line::Hunk { .. } => (Some(a(c.panel_2, 60.)), Some(muted)),
            Line::Meta { .. } => (None, Some(muted)),
            Line::Ctx { .. } => (None, None),
        };
        let gutter = |text: String, w: Pixels| {
            div()
                .flex_none()
                .w(w)
                .px(px(8.))
                .flex()
                .justify_end()
                .border_r_1()
                .border_color(gutter_border)
                .text_size(px(10.))
                .text_color(muted)
                .child(text)
        };
        div()
            .debug_selector(sel(format!("diff-row-{i}")))
            .flex()
            .min_w_full()
            .when_some(bg, |d, bg| d.bg(bg))
            .when_some(fg, |d, fg| d.text_color(fg))
            .child(gutter(l.gutter_left(), left_w))
            .child(gutter(l.gutter_right(), right_w))
            .child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .text_color(muted)
                    .child(l.prefix()),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .whitespace_nowrap()
                    .child(SharedString::from(l.text().to_owned())),
            )
    });
    div()
        .id("diff-rows")
        .debug_selector(|| "diff-rows".into())
        .flex_1()
        .min_h_0()
        .overflow_scroll()
        .bg(h(c.background))
        .font_family(fonts::MONO)
        .map(text_px(12., 20.))
        .children(rows)
        .into_any_element()
}

fn dialog_button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    c: &Colors,
) -> Stateful<Div> {
    let (panel, panel_2) = (h(c.panel), h(c.panel_2));
    hit(id)
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .text_size(px(12.))
        .when(primary, |d| {
            d.bg(h(c.accent))
                .text_color(h(step("white")))
                .border_color(h(c.accent))
        })
        .when(!primary, |d| d.bg(panel).hover(move |d| d.bg(panel_2)))
        .child(label)
}

/// A `confirm()` / `prompt()` in the window.
fn dialog(card: Div, c: &Colors) -> AnyElement {
    deferred(
        div()
            .id("git-dialog")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(a(step("black"), 40.))
            .occlude()
            .child(
                card.w(px(420.))
                    .p(px(16.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel))
                    .text_color(h(c.foreground))
                    .shadow_2xl()
                    .flex()
                    .flex_col()
                    .gap(px(12.)),
            ),
    )
    .with_priority(2)
    .into_any_element()
}

fn pr_badge_element(
    badge: &crate::types::PrBadge,
    c: &Colors,
    cx: &mut Context<GitScreen>,
) -> AnyElement {
    let (border, bg, fg) = match pr_badge::pr_badge_tone(badge) {
        BadgeTone::Merged => (
            a(step("purple-400"), 40.),
            a(step("purple-400"), 10.),
            h(step("purple-300")),
        ),
        BadgeTone::Closed => (
            a(step("red-400"), 40.),
            a(step("red-400"), 10.),
            h(step("red-300")),
        ),
        BadgeTone::Draft => (h(c.border), h(c.panel_2), h(c.muted)),
        BadgeTone::Open => (
            a(step("emerald-400"), 40.),
            a(step("emerald-400"), 10.),
            h(step("emerald-300")),
        ),
    };
    let mark = pr_badge::pr_checks_mark(badge).map(|m| {
        let tone = match badge.checks.as_str() {
            "passing" => h(step("emerald-400")),
            "failing" => h(step("red-400")),
            _ => h(step("amber-400")),
        };
        div().text_color(tone).child(m)
    });
    let href = pr_badge::pr_badge_href(badge).map(str::to_owned);
    hit("pr-badge")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(6.))
        .py(px(2.))
        .map(text_px(10., 12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .tooltip(tooltip(pr_badge::pr_badge_title(badge)))
        .child(icon("GitPullRequest", 12., fg))
        .child(pr_badge::pr_badge_label(badge))
        .when(badge.state == "draft", |d| {
            d.child(div().opacity(0.8).child("draft"))
        })
        .children(mark)
        .when_some(href, |d, url| {
            d.on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        })
        .into_any_element()
}

impl Render for GitScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_window_parts(window, cx);
        self.ensure_u12b_parts(window, cx);
        self.sync_inputs(window, cx);
        self.sync_u12b(window, cx);
        let c = Colors::of(self.theme);
        let focus = self.focus.clone().expect("made above");
        let root = div()
            .id("git-screen")
            .debug_selector(|| "git-screen".into())
            // The pop-out window has none of the page's keys
            // (GitFileWindow.tsx mounts no key handler).
            .when(self.window_of.is_none(), |d| d.key_context(CONTEXT))
            .track_focus(&focus)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                this.act(|p| p.step(true), cx);
            }))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.act(|p| p.step(false), cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteSelected, _, cx| {
                // Not while the row menu is open: a focused menu item isn't
                // "the selected file" (page.tsx:758).
                let free = this.page().is_some_and(|p| {
                    p.question.is_none()
                        && p.branches.prompt.is_none()
                        && !p.branches.open
                        && p.menu.is_none()
                });
                if free {
                    this.act(GitPage::delete_key, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &JumpToSource, window, cx| {
                // Not while typing or in the menu (page.tsx:858).
                if this.focus.as_ref().is_some_and(|f| f.is_focused(window)) {
                    this.act(GitPage::jump_key, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &RollbackSelected, window, cx| {
                if this.focus.as_ref().is_some_and(|f| f.is_focused(window)) {
                    this.act(GitPage::rollback_key, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                if let Some(m) = this.mounted.as_mut()
                    && m.page.menu.is_some()
                {
                    // The menu's Escape: closed, focus back (ChangeContextMenu.tsx:367).
                    m.page.close_menu();
                    if let Some(f) = &this.focus {
                        window.focus(f, cx);
                    }
                    cx.notify();
                    return;
                }
                if let Some(m) = this.mounted.as_mut() {
                    if m.page.question.is_some() {
                        let outs = m.page.answer(false);
                        this.run(outs, cx);
                    } else if m.page.branches.open || m.page.branches.prompt.is_some() {
                        m.page.branches.escape();
                    }
                    this.view_options_open = false;
                    cx.notify();
                }
            }));
        let Some(m) = self.mounted.as_ref() else {
            return root.child(Self::empty("git-empty", "No active workspace.", &c));
        };
        let p = &m.page;
        if p.window.is_some() {
            let body = self.window_body(p, &c, cx);
            let question = self.question(p, &c, cx);
            return root.child(body).children(question);
        }
        let header = self.header(p, &c, cx);
        let banner = self.banner(p, &c, cx);
        let changes = self.changes(p, &c, cx);
        let commit = self.commit_box(p, &c, cx);
        let diff = self.diff_pane(p, &c, cx);
        let question = self.question(p, &c, cx);
        let prompt = self.prompt(p, &c, cx);
        let console = self.console_panel(p, &c, cx);
        let menu = self.context_menu(p, &c, window, cx);
        root.child(header)
            .children(banner)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_col()
                            .w(px(PANEL_WIDTH))
                            .border_r_1()
                            .border_color(h(c.border))
                            .child(
                                div()
                                    .id("changes-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .child(changes),
                            )
                            .child(commit),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(diff),
                    ),
            )
            .child(console)
            .children(question)
            .children(prompt)
            .children(menu)
    }
}

// ---- U12b: the editor, the console, the context menu, the file window ---

/// The UTF-8 byte range of each line of `text` (its newline included, so a
/// fill reaches the line's end and an empty line has one).
fn line_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            out.push(start..i + 1);
            start = i + 1;
        }
    }
    if start < text.len() || out.is_empty() {
        out.push(start..text.len());
    }
    out
}

/// The ranges of the 1-based `lines` that exist in `text`.
fn ranges_of(text: &str, lines: &[f64]) -> Vec<std::ops::Range<usize>> {
    let all = line_ranges(text);
    lines
        .iter()
        .filter(|n| **n >= 1. && n.fract() == 0.)
        .filter_map(|n| all.get(*n as usize - 1).cloned())
        .filter(|r| !r.is_empty())
        .collect()
}

/// The open submenu's `(left, top, width, height)` in the window: beside
/// its trigger, flipped left when it would run off the window, shifted up
/// to stay inside it (Submenu's layout).
fn submenu_rect(p: &GitPage, vw: Pixels, vh: Pixels) -> Option<(f64, f64, f64, f64)> {
    let m = p.menu.as_ref().filter(|m| m.sub_open)?;
    let items = p.menu_items();
    let sub = p.submenu_items();
    let trigger = items
        .iter()
        .position(|it| matches!(it, MenuItem::Submenu { .. }))
        .unwrap_or(0);
    let h = change_menu::panel_height(&sub);
    let (x, y) = change_menu::submenu_origin(
        m.left,
        m.top,
        change_menu::row_top(&items, trigger),
        h,
        f64::from(f32::from(vw)),
        f64::from(f32::from(vh)),
    );
    Some((x, y, change_menu::EST_WIDTH, h))
}

/// claudius-gpui-theme gives code editors the chat block's `#0a0a0a`; the
/// TS's editor paints on `var(--background)` (as the Files page's, whose
/// rule this is).
fn paint_editors_on_background(theme: ThemeName, cx: &mut App) {
    let want = Some(hsla(Tokens::of(theme).palette.background));
    let t = gpui_kit::component::Theme::global_mut(cx);
    if t.highlight_theme.style.editor_background != want {
        let mut h = (*t.highlight_theme).clone();
        h.style.editor_background = want;
        t.highlight_theme = Arc::new(h);
    }
}

/// A key on the console's prompt: ↑ / ↓ walk the history (GitConsole.tsx:175),
/// ahead of the input's own caret moves. Whether it was taken.
fn prompt_key(this: &mut GitScreen, ks: &gpui_kit::Keystroke, cx: &mut Context<GitScreen>) -> bool {
    if ks.modifiers.modified() {
        return false;
    }
    let Some(m) = this.mounted.as_mut() else {
        return false;
    };
    let handled = match ks.key.as_str() {
        "up" => m.page.console.prompt.up(),
        "down" => m.page.console.prompt.down(),
        _ => false,
    };
    if handled {
        cx.notify();
    }
    handled
}

impl GitScreen {
    /// The console's prompt and the menu's focus, at the first draw.
    fn ensure_u12b_parts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.console_input.is_some() {
            return;
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(git_console::PROMPT_PLACEHOLDER));
        let sub = cx.subscribe(
            &input,
            |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    if let Some(m) = this.mounted.as_mut()
                        && m.page.console.prompt.input != text
                    {
                        m.page.console_typed(&text);
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => this.act(GitPage::console_submit, cx),
                _ => {}
            },
        );
        self._subscriptions.push(sub);
        let focus = input.read(cx).focus_handle(cx);
        let weak = cx.entity().downgrade();
        let sub = cx.intercept_keystrokes(move |ev, window, cx| {
            if !focus.is_focused(window) {
                return;
            }
            let Some(view) = weak.upgrade() else { return };
            if view.update(cx, |v, cx| prompt_key(v, &ev.keystroke, cx)) {
                cx.stop_propagation();
            }
        });
        self._subscriptions.push(sub);
        self.console_input = Some(input);
        self.menu_focus = Some(cx.focus_handle());
        let sub = cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            // `window.blur` closes the menu.
            if !window.is_window_active()
                && let Some(m) = this.mounted.as_mut()
                && m.page.menu.is_some()
            {
                m.page.close_menu();
                cx.notify();
            }
        });
        self._subscriptions.push(sub);
    }

    /// The model into the U12b widgets: the prompt's text, the menu's
    /// focus, the commit box's focus, the console's scroll, the editors.
    fn sync_u12b(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let prompt = &m.page.console.prompt;
        let (rev, text, ph, running) = (
            prompt.revision,
            prompt.input.clone(),
            prompt.placeholder(),
            prompt.running || m.page.busy.is_some(),
        );
        let menu_open = m.page.menu.is_some();
        let prompt_running = m.page.console.prompt.running;
        let console = (m.page.console.entries.len(), m.page.console.open);
        if let Some(input) = self.console_input.clone() {
            if self.console_shown != Some(rev) {
                self.console_shown = Some(rev);
                if input.read(cx).value().as_ref() != text {
                    input.update(cx, |s, cx| s.set_value(text, window, cx));
                }
            }
            if self.console_placeholder != Some(ph) {
                self.console_placeholder = Some(ph);
                input.update(cx, |s, cx| s.set_placeholder(ph, window, cx));
            }
            input.update(cx, |s, cx| s.set_disabled(running, cx));
        }
        if menu_open && !self.menu_focused {
            self.menu_focused = true;
            if let Some(f) = &self.menu_focus {
                window.focus(f, cx);
            }
        }
        if !menu_open {
            self.menu_focused = false;
        }
        self.sync_submenu_hover(cx);
        if std::mem::take(&mut self.focus_commit)
            && let Some(t) = &self.message
        {
            t.update(cx, |s, cx| s.focus(window, cx));
        }
        // A typed run's end gives the prompt the focus back
        // (GitConsole.tsx:156, `requestAnimationFrame(… focus())`).
        let was_running = std::mem::replace(&mut self.prompt_running, prompt_running);
        if was_running
            && !prompt_running
            && let Some(input) = &self.console_input
        {
            input.update(cx, |s, cx| s.focus(window, cx));
        }
        if console != self.console_scrolled {
            self.console_scrolled = console;
            self.console_scroll.scroll_to_bottom();
        }
        self.sync_code_views(window, cx);
        self.sync_split_scroll(cx);
    }

    /// The Git submenu's wrapper (its trigger row and its panel) lost the
    /// pointer: the submenu closes (ChangeContextMenu.tsx:478). Decided at
    /// the draw, once both rows' hover changes of a move have landed.
    fn sync_submenu_hover(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let open = m.page.menu.as_ref().is_some_and(|m| m.sub_open);
        if !open {
            // The panel is gone, so its hover won't report leaving.
            self.sub_hover.1 = false;
        }
        let inside = self.sub_hover.0 || self.sub_hover.1;
        if open
            && self.sub_inside
            && !inside
            && let Some(menu) = m.page.menu.as_mut()
        {
            menu.sub_open = false;
            menu.sub_focus = None;
            cx.notify();
        }
        self.sub_inside = inside;
    }

    /// Split's two sides scroll together (FileEditor.tsx:576-631): the
    /// side the user scrolled puts the other at the diff's matching line
    /// (`buildLineMap`'s `oldToNew` / `newToOld`), unless it is already
    /// within half a pixel; the side moved that way absorbs its own echo.
    fn sync_split_scroll(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let (Some(left), Some(right)) = (self.old_view.as_mut(), self.editor_view.as_mut()) else {
            return;
        };
        let top = |v: &CodeView, cx: &App| -f32::from(v.state.read(cx).scroll_offset().y);
        let moved = |v: &mut CodeView, now: f32| {
            let moved = (now - v.seen_top).abs() > 0.5;
            v.seen_top = now;
            let echo = v.echo > 0;
            v.echo = v.echo.saturating_sub(1);
            if moved && echo {
                v.echo = 0;
            }
            moved && !echo
        };
        let (lt, rt) = (top(left, cx), top(right, cx));
        let (l_moved, r_moved) = (moved(left, lt), moved(right, rt));
        if !l_moved && !r_moved {
            return;
        }
        let Some(line_h) = left.state.read(cx).line_height().map(f32::from) else {
            return;
        };
        if line_h <= 0. {
            return;
        }
        let diff = m.page.diff.payload.as_ref().map_or("", |d| d.diff.as_str());
        let map = file_editor::LineMap::new(
            diff,
            file_editor::count_lines(&left.text_for),
            file_editor::count_lines(&right.state.read(cx).value()),
        );
        // `top / LINE_HEIGHT_PX + 1`, mapped, back to a top. The left side
        // leads when both moved (its handler runs first in the TS too).
        let (to, line, current) = if l_moved {
            (right, map.old_to_new(f64::from(lt / line_h) + 1.), rt)
        } else {
            (left, map.new_to_old(f64::from(rt / line_h) + 1.), lt)
        };
        let desired = (((line - 1.) as f32) * line_h).max(0.);
        if (current - desired).abs() > 0.5 {
            to.echo = 2;
            let x = to.state.read(cx).scroll_offset().x;
            to.state
                .update(cx, |s, cx| s.set_scroll_offset(point(x, px(-desired)), cx));
        }
    }

    /// Both sides' scroll tops in Split, `(old, new)` (tests).
    pub fn split_scroll_tops(&self, cx: &App) -> Option<(f32, f32)> {
        let top = |v: &CodeView| -f32::from(v.state.read(cx).scroll_offset().y);
        Some((
            top(self.old_view.as_ref()?),
            top(self.editor_view.as_ref()?),
        ))
    }

    /// The old side's laid-out line height (tests).
    pub fn split_line_height(&self, cx: &App) -> Option<f32> {
        self.old_view
            .as_ref()?
            .state
            .read(cx)
            .line_height()
            .map(f32::from)
    }

    /// The editor's two code views follow the model: made for a loaded
    /// file, their text replaced when the model rewrote it, their marks
    /// recomputed when the diff (or the draft's dirtiness) moved.
    fn sync_code_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let p = &m.page;
        let diff = p
            .diff
            .payload
            .as_ref()
            .map(|d| d.diff.clone())
            .unwrap_or_default();
        let Some(e) = p
            .editor
            .as_ref()
            .filter(|e| !e.loading && e.binary_size.is_none())
        else {
            self.editor_view = None;
            self.old_view = None;
            return;
        };
        let (path, rev, draft, dirty) = (e.path.clone(), e.revision, e.draft.clone(), e.dirty());
        let mode = p.selected.as_ref().map_or(DiffMode::Worktree, |s| s.mode);
        let split = shows_split(p.split_mode, mode);
        let old = e.old_content.clone();
        paint_editors_on_background(self.theme, cx);
        // ── the editable side
        let remake = self.editor_view.as_ref().is_none_or(|v| v.path != path);
        if remake {
            self.editor_view = Some(Self::code_view(&path, rev, &draft, window, cx, true));
        } else if let Some(v) = self.editor_view.as_mut()
            && v.shown != rev
        {
            v.shown = rev;
            v.text_for = draft.clone();
            v.marks_for = None;
            v.state
                .update(cx, |s, cx| s.set_value(draft.clone(), window, cx));
        }
        if let Some(v) = self.editor_view.as_mut() {
            let key = (diff.clone(), dirty);
            if v.marks_for.as_ref() != Some(&key) {
                let text = v.state.read(cx).value().to_string();
                let added = file_editor::added_line_numbers(&diff);
                let fill = a(step("emerald-500"), 15.);
                let mark = a(step("emerald-500"), 70.);
                let ranges = ranges_of(&text, &added);
                v.stripes.set(
                    ranges
                        .iter()
                        .map(|r| {
                            RangeDecoration::new(r.clone())
                                .with_style(RangeDecorationStyle::Fill)
                                .with_color(fill)
                        })
                        .collect(),
                    cx,
                );
                v.ruler.set(
                    ranges
                        .iter()
                        .map(|r| {
                            OverviewRulerDecoration::new(r.clone())
                                .with_lane(OverviewRulerLane::Full)
                                .with_color(mark)
                        })
                        .collect(),
                    cx,
                );
                // The "was here before" lines (only while the draft is the
                // file: the TS drops the tooltips once it's dirty).
                let tips: Vec<f64> = if dirty {
                    Vec::new()
                } else {
                    file_editor::removed_by_new_line(&diff)
                        .into_iter()
                        .map(|(n, _)| n)
                        .collect()
                };
                let amber = a(step("amber-400"), 80.);
                v.gutter.set(
                    ranges_of(&text, &tips)
                        .into_iter()
                        .map(|r| GutterDecoration::new(r).with_color(amber))
                        .collect(),
                    cx,
                );
                v.marks_for = Some(key);
            }
        }
        // ── the old side (Split)
        match (split, old) {
            (true, Some(old)) => {
                let fresh = self
                    .old_view
                    .as_ref()
                    .is_none_or(|v| v.path != path || v.text_for != old);
                if fresh {
                    self.old_view = Some(Self::code_view(&path, 0, &old, window, cx, false));
                }
                // The marks follow the diff, which can answer after the old
                // side did.
                let key = (diff.clone(), false);
                if let Some(v) = self.old_view.as_mut()
                    && v.marks_for.as_ref() != Some(&key)
                {
                    let removed = file_editor::removed_line_numbers(&diff);
                    let ranges = ranges_of(&old, &removed);
                    let (fill, mark) = (a(step("red-500"), 15.), a(step("red-500"), 70.));
                    v.stripes.set(
                        ranges
                            .iter()
                            .map(|r| {
                                RangeDecoration::new(r.clone())
                                    .with_style(RangeDecorationStyle::Fill)
                                    .with_color(fill)
                            })
                            .collect(),
                        cx,
                    );
                    v.ruler.set(
                        ranges
                            .iter()
                            .map(|r| {
                                OverviewRulerDecoration::new(r.clone())
                                    .with_lane(OverviewRulerLane::Full)
                                    .with_color(mark)
                            })
                            .collect(),
                        cx,
                    );
                    v.marks_for = Some(key);
                }
            }
            _ => self.old_view = None,
        }
    }

    fn code_view(
        path: &str,
        shown: u64,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        editable: bool,
    ) -> CodeView {
        let value = text.to_owned();
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                // `wrap="off"` (FileEditor.tsx:1041): a line is one row,
                // so Split's sides scroll line for line.
                .soft_wrap(false)
                .searchable(false)
                .tab_size(TabSize {
                    tab_size: 2,
                    hard_tabs: false,
                })
                .default_value(value)
        });
        let (stripes, ruler, gutter) = state.update(cx, |s, cx| {
            (
                s.create_range_decorations_collection(Vec::new(), cx),
                s.create_overview_ruler_decorations_collection(Vec::new(), cx),
                s.create_gutter_decorations_collection(Vec::new(), cx),
            )
        });
        let sub = editable.then(|| {
            cx.subscribe(&state, |this: &mut Self, ed, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = ed.read(cx).value().to_string();
                    if let Some(m) = this.mounted.as_mut() {
                        m.page.editor_edit(&v);
                        cx.notify();
                    }
                }
            })
        });
        CodeView {
            path: path.into(),
            shown,
            text_for: text.into(),
            state,
            stripes,
            ruler,
            gutter,
            marks_for: None,
            seen_top: 0.,
            echo: 0,
            _sub: sub,
        }
    }

    /// Replaces the editor's text, as typing would (tests, screenshots).
    pub fn type_in_editor(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_u12b(window, cx);
        if let Some(v) = &self.editor_view {
            v.state
                .update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        }
        if let Some(m) = self.mounted.as_mut() {
            m.page.editor_edit(text);
        }
        cx.notify();
    }

    /// The editable side's text as the editor holds it (tests).
    pub fn editor_text(&self, cx: &App) -> Option<String> {
        self.editor_view
            .as_ref()
            .map(|v| v.state.read(cx).value().to_string())
    }

    /// The old side's text (tests).
    pub fn old_text(&self, cx: &App) -> Option<String> {
        self.old_view
            .as_ref()
            .map(|v| v.state.read(cx).value().to_string())
    }

    /// The editable side's stripes, ruler marks and gutter marks (tests).
    pub fn editor_marks(&self, cx: &App) -> Option<[Vec<std::ops::Range<usize>>; 3]> {
        self.editor_view.as_ref().map(|v| {
            [
                v.stripes.get_ranges(cx),
                v.ruler.get_ranges(cx),
                v.gutter.get_ranges(cx),
            ]
        })
    }

    /// The old side's stripes and ruler marks (tests).
    pub fn old_marks(&self, cx: &App) -> Option<[Vec<std::ops::Range<usize>>; 2]> {
        self.old_view
            .as_ref()
            .map(|v| [v.stripes.get_ranges(cx), v.ruler.get_ranges(cx)])
    }

    /// Focuses the screen itself, as a click on its background does
    /// (tests).
    pub fn focus_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.focus {
            window.focus(f, cx);
        }
    }

    /// Types into the console's prompt (tests, screenshots).
    pub fn type_in_console(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_u12b_parts(window, cx);
        if let Some(i) = &self.console_input {
            i.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        }
        if let Some(m) = self.mounted.as_mut() {
            m.page.console_typed(text);
        }
        cx.notify();
    }

    // ---- drawing: the editor ------------------------------------------

    fn file_editor(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let Some(e) = p.editor.as_ref() else {
            return div().into_any_element();
        };
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let mode = p.selected.as_ref().map_or(DiffMode::Worktree, |s| s.mode);
        let split = shows_split(p.split_mode, mode);
        let diff = p
            .diff
            .payload
            .as_ref()
            .map(|d| d.diff.as_str())
            .unwrap_or("");
        let added = file_editor::added_line_numbers(diff).len();
        let removed = file_editor::removed_line_numbers(diff).len();
        let dirty = e.dirty();
        let pill = |id: &'static str, bg: Hsla, color: Hsla, text: String| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .rounded(px(4.))
                .px(px(6.))
                .py(px(2.))
                .font_family(fonts::MONO)
                .bg(bg)
                .text_color(color)
                .child(text)
        };
        let can_discard = e.can_discard();
        let can_save = e.can_save();
        let read_only = e.read_only();
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 30.))
            .map(text_px(11., 14.))
            .child(if dirty {
                pill(
                    "git-file-editor-state",
                    a(step("amber-500"), 20.),
                    h(step("amber-200")),
                    "modified".into(),
                )
            } else {
                pill("git-file-editor-state", panel_2, muted, "saved".into())
            })
            .when(e.saved_flash, |d| {
                d.child(pill(
                    "git-file-editor-written",
                    a(step("emerald-500"), 20.),
                    h(step("emerald-200")),
                    "✓ written".into(),
                ))
            })
            .when(added > 0, |d| {
                d.child(
                    pill(
                        "git-file-editor-added",
                        a(step("emerald-500"), 15.),
                        h(step("emerald-300")),
                        format!("+{added}"),
                    )
                    .tooltip(tooltip(file_editor::ADDED_TITLE.into())),
                )
            })
            .when(split && removed > 0, |d| {
                d.child(
                    pill(
                        "git-file-editor-removed",
                        a(step("red-500"), 15.),
                        h(step("red-300")),
                        format!("−{removed}"),
                    )
                    .tooltip(tooltip(file_editor::REMOVED_TITLE.into())),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .child("Edit directly · save with")
                    .child(
                        div()
                            .rounded(px(3.))
                            .bg(panel_2)
                            .px(px(4.))
                            .font_family(fonts::MONO)
                            .child("⌘S"),
                    ),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        header_button("git-file-editor-discard", can_discard, c)
                            .tooltip(tooltip(
                                "Revert in-editor changes (does not touch the file)".into(),
                            ))
                            .child(icon("RotateCcw", 12., muted))
                            .child(div().map(text_px(11., 14.)).child("Discard edits"))
                            .when(can_discard, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.mounted.as_mut() {
                                        m.page.editor_discard();
                                    }
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(
                        hit("git-file-editor-save")
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .h(px(24.))
                            .px(px(6.))
                            .rounded(px(4.))
                            .bg(a(c.accent, 20.))
                            .text_color(fg)
                            .when(!can_save, |d| d.opacity(0.4))
                            .tooltip(tooltip(
                                file_editor::save_title(e.binary_size.is_some(), read_only).into(),
                            ))
                            .child(icon(if e.saving { "Loader2" } else { "Save" }, 12., fg))
                            .child(div().map(text_px(11., 14.)).child(if e.saving {
                                "Saving…"
                            } else {
                                "Save"
                            }))
                            .when(can_save, |d| {
                                d.hover(|d| d.opacity(0.9)).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.act(GitPage::editor_save, cx)
                                    }),
                                )
                            }),
                    ),
            );
        let red300 = h(step("red-300"));
        let error = e.error.clone().map(|err| {
            div()
                .debug_selector(|| "git-file-editor-error".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .py(px(4.))
                .border_b_1()
                .border_color(a(step("red-500"), 30.))
                .bg(a(step("red-500"), 10.))
                .map(text_px(11., 14.))
                .text_color(red300)
                .child(icon("AlertTriangle", 12., red300))
                .child(div().truncate().font_family(fonts::MONO).child(err))
        });
        let amber = h(step("amber-200"));
        let notice = e
            .read_only_reason
            .clone()
            .filter(|_| e.binary_size.is_none())
            .map(|r| {
                div()
                    .debug_selector(|| "git-file-editor-encoding-readonly".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .px(px(12.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(a(step("amber-500"), 30.))
                    .bg(a(step("amber-500"), 10.))
                    .map(text_px(11., 14.))
                    .text_color(amber)
                    .child(icon("AlertTriangle", 12., amber))
                    .child(r)
            });
        let body = if e.loading {
            centered("git-file-editor-loading", "Loading file…", c)
        } else if let Some(size) = e.binary_size {
            div()
                .debug_selector(|| "git-file-editor-binary-placeholder".into())
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .p(px(24.))
                .text_color(muted)
                .child(icon("FileQuestion", 32., muted))
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(fg)
                        .child("Binary file — not shown as text"),
                )
                .child(
                    div()
                        .font_family(fonts::MONO)
                        .map(text_px(11., 14.))
                        .child(file_editor::binary_caption(&e.path, Some(size))),
                )
                .child(div().max_w(px(384.)).map(text_px(11., 14.)).child(
                    "This file isn't text (a spreadsheet, archive, database, media file or similar), so it can't be opened in the editor.",
                ))
                .into_any_element()
        } else if split {
            let pane_head = |id: &'static str, text: String, spinning: bool| {
                div()
                    .debug_selector(move || id.into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(24.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(a(c.border, 60.))
                    .bg(a(c.panel, 40.))
                    .font_family(fonts::MONO)
                    .map(text_px(10., 14.))
                    .text_color(muted)
                    .child(text)
                    .when(spinning, |d| {
                        d.child(div().ml_auto().child(icon("Loader2", 12., muted)))
                    })
            };
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(pane_head(
                            "git-file-editor-old-header",
                            format!("{} · read-only", file_editor::old_label(mode)),
                            e.old_loading,
                        ))
                        .child(self.code_panel("git-file-editor-readonly", false, true, c)),
                )
                .child(div().w(px(1.)).flex_none().bg(h(c.border)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(pane_head(
                            "git-file-editor-new-header",
                            format!(
                                "working tree · {}",
                                if read_only { "read-only" } else { "editable" }
                            ),
                            false,
                        ))
                        .child(self.code_panel("git-file-editor-textarea", true, read_only, c)),
                )
                .into_any_element()
        } else {
            self.code_panel("git-file-editor-textarea", true, read_only, c)
        };
        div()
            .debug_selector(|| "git-file-editor".into())
            .key_context(EDITOR_CONTEXT)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .on_action(cx.listener(|this, _: &SaveFile, _, cx| {
                this.act(GitPage::editor_save, cx);
            }))
            .child(bar)
            .children(error)
            .children(notice)
            .child(body)
            .into_any_element()
    }

    /// One side's code editor (`CodePanel`).
    fn code_panel(
        &self,
        id: &'static str,
        editable: bool,
        read_only: bool,
        c: &Colors,
    ) -> AnyElement {
        let view = if editable {
            self.editor_view.as_ref()
        } else {
            self.old_view.as_ref()
        };
        let body = match view {
            Some(v) => Editor::new(&v.state)
                .readonly(read_only)
                .bordered(false)
                .h_full()
                .into_any_element(),
            None => div().into_any_element(),
        };
        div()
            .debug_selector(move || id.into())
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(h(c.background))
            .font_family(fonts::MONO)
            .text_size(px(12.))
            .child(body)
            .into_any_element()
    }

    // ---- drawing: the console --------------------------------------------

    fn console_panel(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let con = &p.console;
        let (muted, fg, panel_2) = (h(c.muted), h(c.foreground), h(c.panel_2));
        let n = con.entries.len();
        let errors = con.error_count();
        let red300 = h(step("red-300"));
        let count = |id: &'static str| {
            div()
                .debug_selector(move || id.into())
                .rounded(px(3.))
                .bg(panel_2)
                .px(px(4.))
                .font_family(fonts::MONO)
                .map(text_px(10., 12.))
                .child(n.to_string())
        };
        let err_badge = |id: &'static str| {
            div()
                .debug_selector(move || id.into())
                .rounded(px(3.))
                .bg(a(step("red-500"), 20.))
                .px(px(4.))
                .font_family(fonts::MONO)
                .map(text_px(10., 12.))
                .text_color(red300)
                .child(format!("{errors} err"))
        };
        if !con.open {
            return div()
                .debug_selector(|| "git-console".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .px(px(12.))
                .border_t_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .map(text_px(11., 14.))
                .text_color(muted)
                .child(
                    hit("git-console-toggle")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .hover(move |d| d.text_color(fg))
                        .child(icon("ChevronUp", 12., muted))
                        .child(icon("Terminal", 12., muted))
                        .child("Console")
                        .when(n > 0, |d| d.child(count("git-console-count")))
                        .when(errors > 0, |d| {
                            d.child(err_badge("git-console-error-count"))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.mounted.as_mut() {
                                m.page.console.open = true;
                            }
                            this.persist(cx);
                            cx.notify();
                        })),
                )
                .into_any_element();
        }
        let small_button = |id: &'static str, name: &'static str, enabled: bool| {
            hit(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(px(4.))
                .when(!enabled, |d| d.opacity(0.4))
                .when(enabled, |d| d.hover(move |d| d.bg(panel_2).text_color(fg)))
                .child(icon(name, 12., muted))
        };
        let copied = con.copied_errors;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .px(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .map(text_px(11., 14.))
            .text_color(muted)
            .child(icon("Terminal", 12., muted))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child("Console"),
            )
            .when(n > 0, |d| d.child(count("git-console-count")))
            .when(errors > 0, |d| d.child(err_badge("git-console-errors")))
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        hit("git-console-copy-errors")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded(px(4.))
                            .when(errors == 0, |d| d.opacity(0.4))
                            .tooltip(tooltip(git_console::copy_errors_title(errors)))
                            .child(if copied {
                                icon("Check", 12., h(step("emerald-300")))
                            } else {
                                icon("ClipboardCopy", 12., muted)
                            })
                            .when(errors > 0, |d| {
                                d.hover(move |d| d.bg(panel_2)).on_click(cx.listener(
                                    |this, _, _, cx| this.act(GitPage::console_copy_errors, cx),
                                ))
                            }),
                    )
                    .child(
                        small_button("git-console-scroll-bottom", "ArrowDownToLine", true)
                            .tooltip(tooltip("Scroll to bottom".into()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.console_scroll.scroll_to_bottom();
                                cx.notify();
                            })),
                    )
                    .child(
                        small_button("git-console-clear", "Trash2", n > 0)
                            .tooltip(tooltip("Clear console".into()))
                            .when(n > 0, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.mounted.as_mut() {
                                        m.page.console.clear();
                                    }
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(
                        small_button("git-console-hide", "ChevronDown", true)
                            .tooltip(tooltip("Hide console".into()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = this.mounted.as_mut() {
                                    m.page.console.open = false;
                                }
                                this.persist(cx);
                                cx.notify();
                            })),
                    ),
            );
        let body: AnyElement = if n == 0 {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child("No git output yet.")
                .into_any_element()
        } else {
            let rows = con.entries.iter().enumerate().map(|(i, e)| {
                let tone = match e.status {
                    ConsoleStatus::Error => red300,
                    ConsoleStatus::Ok => h(step("emerald-300")),
                    ConsoleStatus::Info => fg,
                };
                div()
                    .debug_selector(sel(format!("git-console-entry-{i}")))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap_x(px(8.))
                            .map(text_px(10., 14.))
                            .text_color(muted)
                            .child(format!("{}:", git_console::format_time(e.timestamp)))
                            .when_some(e.cwd.clone(), |d, cwd| d.child(format!("[{cwd}]")))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tone)
                                    .child(e.command.clone()),
                            ),
                    )
                    .when(!e.output.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(2.))
                                .whitespace_normal()
                                .map(text_px(11., 15.))
                                .text_color(if e.status == ConsoleStatus::Error {
                                    red300
                                } else {
                                    fg
                                })
                                .child(SharedString::from(e.output.clone())),
                        )
                    })
            });
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(12.))
                .py(px(8.))
                .children(rows)
                .into_any_element()
        };
        let prompt = &con.prompt;
        let disabled = p.busy.is_some();
        let can_submit = prompt.can_submit(disabled);
        let running = prompt.running;
        let prompt_row = div()
            .debug_selector(|| "git-console-prompt".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .font_family(fonts::MONO)
            .map(text_px(11., 14.))
            .child(
                div()
                    .id("git-console-dollar")
                    .text_color(muted)
                    .tooltip(tooltip(
                        "Runs in the workspace root via bash -c. Pipes, redirects, and chaining all work."
                            .into(),
                    ))
                    .child("$"),
            )
            .child(
                div()
                    .id("git-console-prompt-input")
                    .debug_selector(|| "git-console-prompt-input".into())
                    .flex_1()
                    .min_w_0()
                    .when(running || disabled, |d| d.opacity(0.5))
                    .when_some(self.console_input.as_ref(), |d, i| {
                        d.child(
                            Input::new(i)
                                .appearance(false)
                                .h(px(18.))
                                .text_size(px(11.)),
                        )
                    }),
            )
            .child(
                hit("git-console-prompt-submit")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(4.))
                    .when(!can_submit, |d| d.opacity(0.4))
                    .tooltip(tooltip("Run (Enter) — ↑/↓ recall history".into()))
                    .child(icon(
                        if running { "Loader2" } else { "CornerDownLeft" },
                        12.,
                        muted,
                    ))
                    .when(can_submit, |d| {
                        d.hover(move |d| d.bg(h(c.panel)).text_color(fg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(GitPage::console_submit, cx);
                            }))
                    }),
            );
        div()
            .debug_selector(|| "git-console-open".into())
            .flex()
            .flex_col()
            .flex_none()
            .h(px(con.height as f32))
            .border_t_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .child(
                // The resizer's strip (its drag is U12g's).
                div()
                    .flex()
                    .flex_none()
                    .h(px(6.))
                    .items_center()
                    .justify_center()
                    .child(div().h(px(1.)).w(px(32.)).bg(h(c.border))),
            )
            .child(header)
            .child(
                div()
                    .id("git-console-body")
                    .debug_selector(|| "git-console-body".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.console_scroll)
                    .font_family(fonts::MONO)
                    .map(text_px(11., 15.))
                    .child(body),
            )
            .child(prompt_row)
            .into_any_element()
    }

    // ---- drawing: the context menu ----------------------------------------

    fn menu_rows(
        &self,
        items: &[MenuItem],
        focus: Option<usize>,
        sub: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (muted, fg) = (h(c.muted), h(c.foreground));
        let active = a(c.accent, 20.);
        let border = h(c.border);
        let sub_open = self
            .page()
            .and_then(|p| p.menu.as_ref())
            .is_some_and(|m| m.sub_open);
        items
            .iter()
            .enumerate()
            .map(|(i, it)| match it {
                MenuItem::Separator => div().my(px(4.)).h(px(1.)).bg(border).into_any_element(),
                MenuItem::Item(e) => {
                    let entry = e.clone();
                    let on = focus == Some(i);
                    hit(e.test_id)
                        .flex()
                        .w_full()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_color(fg)
                        .when(on, |d| d.bg(active))
                        .when(e.disabled, |d| d.opacity(0.4))
                        .when_some(e.title, |d, t| d.tooltip(tooltip(t.into())))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .w(px(16.))
                                .justify_center()
                                .child(icon(e.icon, 14., muted)),
                        )
                        .child(div().flex_1().truncate().child(e.label))
                        .when_some(e.shortcut, |d, k| {
                            d.child(
                                div()
                                    .flex_none()
                                    .pl(px(16.))
                                    .font_family(fonts::MONO)
                                    .map(text_px(10., 14.))
                                    .text_color(muted)
                                    .child(k),
                            )
                        })
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if !*hovered {
                                return;
                            }
                            if let Some(m) = this.mounted.as_mut() {
                                if sub {
                                    if let Some(menu) = m.page.menu.as_mut()
                                        && !entry.disabled
                                    {
                                        menu.sub_focus = Some(i);
                                    }
                                } else {
                                    m.page.menu_hover(i);
                                }
                                cx.notify();
                            }
                        }))
                        .when(!e.disabled, |d| {
                            let entry = e.clone();
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                let entry = entry.clone();
                                this.act(|p| p.menu_activate(&entry), cx);
                                if let Some(f) = &this.focus {
                                    window.focus(f, cx);
                                }
                            }))
                        })
                        .into_any_element()
                }
                MenuItem::Submenu {
                    label,
                    icon: name,
                    test_id,
                    ..
                } => {
                    let on = focus == Some(i) || sub_open;
                    hit(*test_id)
                        .flex()
                        .w_full()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_color(fg)
                        .when(on, |d| d.bg(active))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .w(px(16.))
                                .justify_center()
                                .child(icon(name, 14., muted)),
                        )
                        .child(div().flex_1().truncate().child(*label))
                        .child(icon("ChevronRight", 12., muted))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.sub_hover.0 = *hovered;
                            if *hovered && let Some(m) = this.mounted.as_mut() {
                                m.page.menu_hover(i);
                            }
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.mounted.as_mut() {
                                m.page.menu_open_sub();
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                }
            })
            .collect()
    }

    fn context_menu(
        &self,
        p: &GitPage,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let m = p.menu.as_ref()?;
        let items = p.menu_items();
        let sub_items = p.submenu_items();
        let panel = |rows: Vec<AnyElement>| {
            div()
                .w(px(change_menu::EST_WIDTH as f32))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .py(px(4.))
                .map(text_px(12., 16.))
                .shadow_lg()
                .children(rows)
        };
        let rows = self.menu_rows(&items, m.focus, false, c, cx);
        let main = panel(rows).debug_selector(|| "change-context-menu".into());
        let vp = window.viewport_size();
        let sub_el = submenu_rect(p, vp.width, vp.height).map(|(x, y, _, _)| {
            let rows = self.menu_rows(&sub_items, m.sub_focus, true, c, cx);
            (
                x,
                y,
                panel(rows).debug_selector(|| "change-context-submenu".into()),
            )
        });
        let focus = self.menu_focus.clone();
        let mut outer =
            div()
                .id("change-context-menu-root")
                .key_context(MENU_CONTEXT)
                .occlude()
                .relative()
                .when_some(focus.as_ref(), |d, f| d.track_focus(f))
                .on_mouse_down_out(cx.listener(
                    |this, ev: &gpui_kit::MouseDownEvent, window, cx| {
                        // `panelRef.contains(target)`: the submenu is in the panel.
                        let vp = window.viewport_size();
                        let (x, y) = (
                            f64::from(f32::from(ev.position.x)),
                            f64::from(f32::from(ev.position.y)),
                        );
                        let in_sub = this
                            .page()
                            .and_then(|p| submenu_rect(p, vp.width, vp.height))
                            .is_some_and(|(l, t, w, h)| x >= l && x < l + w && y >= t && y < t + h);
                        // Any button (the TS's `mousedown`): this runs in the
                        // capture phase, before a row's right press opens the
                        // menu again at the new row.
                        if !in_sub && let Some(m) = this.mounted.as_mut() {
                            m.page.close_menu();
                            cx.notify();
                        }
                    },
                ))
                .on_action(
                    cx.listener(|this, _: &MenuUp, _, cx| {
                        this.act(|p| p.menu_key(MenuKey::Up), cx)
                    }),
                )
                .on_action(cx.listener(|this, _: &MenuDown, _, cx| {
                    this.act(|p| p.menu_key(MenuKey::Down), cx)
                }))
                .on_action(cx.listener(|this, _: &MenuHome, _, cx| {
                    this.act(|p| p.menu_key(MenuKey::Home), cx)
                }))
                .on_action(cx.listener(|this, _: &MenuEnd, _, cx| {
                    this.act(|p| p.menu_key(MenuKey::End), cx)
                }))
                .on_action(cx.listener(|this, _: &MenuLeft, _, cx| {
                    this.act(|p| p.menu_key(MenuKey::Left), cx)
                }))
                .on_action(cx.listener(|this, _: &MenuRight, _, cx| {
                    this.act(|p| p.menu_key(MenuKey::Right), cx)
                }))
                .on_action(cx.listener(|this, _: &MenuEnter, window, cx| {
                    this.act(|p| p.menu_key(MenuKey::Enter), cx);
                    if this.page().is_some_and(|p| p.menu.is_none())
                        && let Some(f) = &this.focus
                    {
                        window.focus(f, cx);
                    }
                }))
                .child(main);
        if let Some((x, y, el)) = sub_el {
            outer = outer.child(
                div()
                    .id("change-context-submenu-wrap")
                    .absolute()
                    .left(px((x - m.left) as f32))
                    .top(px((y - m.top) as f32))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.sub_hover.1 = *hovered;
                        cx.notify();
                    }))
                    .child(el),
            );
        }
        Some(
            deferred(
                anchored()
                    .position(point(px(m.left as f32), px(m.top as f32)))
                    .child(outer),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    // ---- drawing: the file window -----------------------------------------

    fn window_body(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let path = p
            .window
            .as_ref()
            .map(|w| w.path.clone())
            .unwrap_or_default();
        let branch = page::branch_label(p.data.as_ref());
        let root = p.data.as_ref().and_then(|d| d.repo_root.clone());
        let refresh_ok = !p.status_loading;
        let header = div()
            .debug_selector(|| "git-window-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .px(px(16.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .map(text_px(12., 16.))
            .child(icon("GitBranch", 14., muted))
            .child(div().font_weight(FontWeight::MEDIUM).child("Git"))
            .when_some(branch, |d, b| {
                d.child(
                    div()
                        .debug_selector(|| "git-window-branch".into())
                        .flex_none()
                        .font_family(fonts::MONO)
                        .child(b),
                )
            })
            .when_some(root, |d, r| {
                d.child(
                    div()
                        .id("git-window-root")
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .text_color(muted)
                        .tooltip(tooltip(r.clone()))
                        .child(r),
                )
            })
            .child(
                header_button("git-window-refresh", refresh_ok, c)
                    .ml_auto()
                    .w(px(24.))
                    .justify_center()
                    .tooltip(tooltip("Refresh — re-run git status".into()))
                    .child(icon("RefreshCw", 14., muted))
                    .when(refresh_ok, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.act(GitPage::refresh, cx)))
                    }),
            );
        let red300 = h(step("red-300"));
        let error = p.status_error.as_deref().map(|e| {
            div()
                .debug_selector(|| "git-window-error".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(4.))
                .border_b_1()
                .border_color(a(step("red-500"), 30.))
                .bg(a(step("red-500"), 10.))
                .map(text_px(11., 14.))
                .text_color(red300)
                .child(icon("AlertTriangle", 12., red300))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .child(git_console::first_line(e).to_owned()),
                )
        });
        let notice = |el: AnyElement| {
            div()
                .debug_selector(|| "git-window-notice".into())
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .px(px(24.))
                .map(text_px(14., 20.))
                .text_color(muted)
                .child(el)
                .into_any_element()
        };
        let body = if path.is_empty() {
            notice("No file specified.".into_any_element())
        } else if p.data.is_none() {
            notice("Loading…".into_any_element())
        } else if !p.is_repo() {
            notice("This workspace isn't a git repository.".into_any_element())
        } else if p.window_target().is_none() || p.selected.is_none() {
            notice(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .child(div().font_family(fonts::MONO).text_color(fg).child(path))
                    .child(" has no pending changes — it was committed, reverted, or moved.")
                    .into_any_element(),
            )
        } else {
            self.diff_pane(p, c, cx)
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .child(header)
            .children(error)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(body),
            )
            .into_any_element()
    }
}
