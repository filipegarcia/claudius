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
//!
//! The page's `confirm()`s and BranchSwitcher's `window.prompt()` are
//! `claudius-dialog`'s dialog over the page, with the browser's keys
//! (Escape cancels, Enter confirms, Tab cycles, the rename's default
//! selected).
//!
//! U12g: the changes panel's seam, the commit box's and the console's top
//! strips drag ([`crate::resize`]: window listeners stand in for
//! `setPointerCapture`, hearing every move and button until the pointer's
//! last button is up, U12g2; GPUI's `on_drag` and a shield over the window
//! hold the hover off), each a named separator; the busy icons turn or pulse
//! ([`crate::motion`]). U12i: the console's entries and the read-only
//! diff's lines are gpui-kit `SelectableText`s in the window's text
//! selection (a drag across them, a double click on a word, ⌘C under the
//! kit's `Root`), the gutters and the `+` / `−` column left out as the TS's
//! `select-none`; Tab in the editable file types two spaces over the
//! selection. U36c2q: the diff's lines are drawn by the theme's `tab_text`,
//! each tab at Chromium's stop, and stay selectable
//! ([`crate::selectable_tab_text`]).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, Live, LongList, Message, Messages as _, Pressable as _, Ring,
    Role, Rows, Toggled, scroll, tab_leaves,
};
use claudius_context_menu::MenuKeys as _;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons, inner_radius};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use gpui_kit::base::{SelectableText, TextSelection};
use gpui_kit::component::input::{
    Editor, EditorState, GutterDecoration, GutterDecorationCollection, IndentInline, Input,
    InputEvent, InputState, OutdentInline, OverviewRulerDecoration,
    OverviewRulerDecorationCollection, OverviewRulerLane, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle, RopeExt as _, TabSize, Textarea,
    TextareaState,
};
use gpui_kit::component::{Icon, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, ClipboardItem,
    Context, CursorStyle, DispatchPhase, Div, ElementId, Empty, Entity, EventEmitter, FocusHandle,
    Focusable as _, FontWeight, Hsla, InteractiveElement, IntoElement, KeyBinding, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    RenderOnce, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled,
    Subscription, Task, WeakEntity, Window, WindowBounds, WindowId, WindowOptions,
    WindowVisibility, anchored, canvas, deferred, div, point, px, relative, size,
};

use claudius_dialog::{Answer, Ids, PageDialog, Spec};

use crate::branches::{self, BranchAction};
use crate::changes::{self, DiffMode, DiffSelection, GroupKey};
use crate::changes_rows::{self, ChangesList, What};
use crate::commit_box::CommitBox;
use crate::console::{self as git_console, ConsoleStatus};
use crate::data::GitData;
use crate::diff::{
    DIFF_ROW_PAGE, DiffPage, DiffView, Line, ParsedDiff, diff_rows_view, page_diff_rows,
};
use crate::editor::{self as file_editor, shows_split};
use crate::menu::{self as change_menu, MenuItem};
use crate::motion;
use crate::page::{self, GitPage, MenuKey, Out, Reply, Req, Scope, Unsaved};
use crate::pr_badge::{self, BadgeTone};
use crate::resize::{self, Button, Buttons, Drag, Strip};
use crate::selectable_tab_text::SelectableTabText;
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
        CopySelectedPath,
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

/// The key context of a file window ([`GitScreen::open_file_window`]), where the
/// app binds the chords every window has.
pub const WINDOW_CONTEXT: &str = "ClaudiusWindow";
/// The commit box's key context (⌘⇧⏎).
pub const COMMIT_CONTEXT: &str = "GitCommitBox";
/// The key context of the changes list's checkboxes (GF480).
const CHECKBOX_CONTEXT: &str = "GitCheckbox";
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
    /// `claudius.git.changesPanelWidth` (U12g): 320 when missing or not a
    /// number, else clamped to 200..720.
    pub panel_width: f64,
    /// `claudius.git.commitBoxHeight` (U12g): `None` when missing or not a
    /// number, else clamped to 60..600.
    pub commit_box_height: Option<f64>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            group_by_directory: false,
            console_open: false,
            console_height: git_console::CONSOLE_DEFAULT,
            split_mode: true,
            panel_width: resize::PANEL_DEFAULT,
            commit_box_height: None,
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
            panel_width: resize::panel_width(get(resize::PANEL_WIDTH_KEY).as_deref()),
            commit_box_height: resize::commit_box_height(
                get(resize::COMMIT_BOX_HEIGHT_KEY).as_deref(),
            ),
        }
    }
}

fn flag(on: bool) -> String {
    if on { "1" } else { "0" }.into()
}

/// The page's keys: ↑ ↓ walk the changes, Delete / Backspace delete the
/// selected one (asking first), Escape closes the popover, and ⌘⇧⏎ in the
/// message runs Commit & Push (⌘⏎, the text area's secondary Enter, commits).
/// A key bound in the page's own context goes through
/// `GitScreen::page_key`: a text field passes it on.
pub fn bind(cx: &mut App) {
    // The menu's Enter opens a question: it must be seen going down.
    claudius_dialog::bind(cx);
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
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-c", CopySelectedPath, Some(CONTEXT)),
        KeyBinding::new("ctrl-c", CopySelectedPath, Some(CONTEXT)),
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
    /// A file window's unsaved text may go: the window closes.
    CloseWindow,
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
    /// The palette's theme (for its `light-theme:` steps).
    theme: ThemeName,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            theme,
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

/// [`icon`] turning as Tailwind's `animate-spin` (`spin 1s linear
/// infinite`), as the other pages' `spinning_icon` (U12g), in a box a test
/// finds by `id` (which also keys the animation's clock). Reduced motion
/// stills it, as `globals.css` does.
fn spinning_icon(name: &str, size: f32, color: Hsla, id: &'static str) -> AnyElement {
    let el = match icons::icon(name) {
        Some(i) => {
            let icon = Icon::new(i).size(px(size)).text_color(color);
            claudius_gpui_theme::motion::spin(icon, id).into_any_element()
        }
        None => div().size(px(size)).into_any_element(),
    };
    div()
        .debug_selector(move || id.into())
        .flex_none()
        .size(px(size))
        .child(el)
        .into_any_element()
}

/// `cn("…", on && "animate-spin")`: [`icon`], turning while `on`.
fn spinning_when(on: bool, name: &str, size: f32, color: Hsla, id: &'static str) -> AnyElement {
    if on {
        spinning_icon(name, size, color, id)
    } else {
        icon(name, size, color)
    }
}

/// `cn("…", on && "animate-pulse")`: [`icon`], fading as the shared
/// `animate-pulse` while `on` (U12g), in a box a test finds by `id`.
fn pulsing_when(on: bool, name: &str, size: f32, color: Hsla, id: &'static str) -> AnyElement {
    let Some(i) = icons::icon(name).filter(|_| on) else {
        return icon(name, size, color);
    };
    let el = Icon::new(i).size(px(size)).text_color(color);
    div()
        .debug_selector(move || id.into())
        .flex_none()
        .size(px(size))
        .child(claudius_gpui_theme::motion::pulse(el, id))
        .into_any_element()
}

/// The pointer's x (the panel's seam) or y (the boxes' strips).
fn coordinate(strip: Strip, at: Point<Pixels>) -> f64 {
    f64::from(f32::from(if strip.horizontal() { at.x } else { at.y }))
}

/// A drag handle's cursor (`cursor-col-resize` / `cursor-ns-resize`).
fn strip_cursor(strip: Strip) -> CursorStyle {
    if strip.horizontal() {
        CursorStyle::ResizeColumn
    } else {
        CursorStyle::ResizeUpDown
    }
}

/// A drag handle's `aria-orientation`: the seam between the panes is a
/// vertical separator, the boxes' strips horizontal ones.
fn strip_orientation(strip: Strip) -> gpui_kit::accesskit::Orientation {
    if strip.horizontal() {
        gpui_kit::accesskit::Orientation::Vertical
    } else {
        gpui_kit::accesskit::Orientation::Horizontal
    }
}

/// Where the page's selectable runs are numbered in the window's text
/// selection (their reading order; the kit numbers text views 1, 2, … in
/// paint order and the prompt previews from 2^48): the diff's lines, then
/// the console's entries below it (U12i).
const DIFF_ORDER: u64 = 1 << 44;
const CONSOLE_ORDER: u64 = DIFF_ORDER + (1 << 32);

/// Read-only text in the window's selection (U12i), its id `id`, `order`
/// its place in reading order (a drag selects what lies between). The
/// selection is painted in the kit's `selection` color, which
/// `claudius_gpui_theme::apply` sets to the theme's `::selection`.
fn selectable(id: ElementId, order: u64, text: impl Into<SharedString>) -> SelectableText {
    SelectableText::new(id, text).document_order(order)
}

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    claudius_gpui_theme::title::title(text)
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

/// What the items of the page's composite widgets share (U22k, U22j2).
///
/// A control of the page takes the focus on a mouse press, as Chromium
/// focuses a pressed `<button>` (claudius-a11y's rule for every page: GPUI
/// focuses a focusable element on its press). The items of a widget the
/// page walks itself are the exception: there the widget's owner keeps the
/// focus and the item's "focus" is the page's selection or the menu's
/// active item, so the owner takes the press. A disabled control
/// (`<button disabled>`) is no Tab stop; it comes from
/// `pressable_or_disabled`, so a focus it keeps shows no ring and AccessKit
/// isn't offered a Focus action on it (T07b2d6g).
trait Control: InteractiveElement + Sized {
    /// A change row (a `ListBoxOption` ↑ / ↓ walk, no Tab stop): a press
    /// focuses the screen, which holds the list's keys (F4, ⌥⌘Z, Delete);
    /// the row's own focus is the selection its click moves, as the TS
    /// row's button takes the focus with the selection (ChangesList.tsx:
    /// 393-398). A focused row would also click itself on Enter or Space
    /// after the arrows moved the selection off it. A press on a control
    /// inside the row (its checkbox, its hidden actions: the TS row's
    /// siblings of its button) focuses that control: GPUI's listener on
    /// the inner one has run and prevented the default.
    fn held_in_list(self, cx: &Context<GitScreen>) -> Self {
        self.tab_stop(false).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                if window.default_prevented() {
                    return;
                }
                if let Some(f) = &this.focus {
                    window.focus(f, cx);
                }
                window.prevent_default();
            }),
        )
    }

    /// The row menu's items: a press focuses the menu, whose arrows walk
    /// its active item (no item is a Tab stop: ChangeContextMenu.tsx moves
    /// the focus itself, and its hover focuses an item, :491, as the native
    /// hover makes it the active one).
    fn held_in_menu(self, cx: &Context<GitScreen>) -> Self {
        self.tab_stop(false).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                if let Some(f) = &this.menu_focus {
                    window.focus(f, cx);
                }
                window.prevent_default();
            }),
        )
    }
}

impl<E: InteractiveElement> Control for E {}

/// A checkbox's `aria-checked`: `None` is the indeterminate state.
fn checked(state: Option<bool>) -> Toggled {
    match state {
        Some(true) => Toggled::True,
        Some(false) => Toggled::False,
        None => Toggled::Mixed,
    }
}

/// The focus ring of a control that hides until its row is hovered: it
/// shows while the keyboard focuses it.
fn shown_ring(
    c: &Colors,
) -> impl Fn(gpui_kit::StyleRefinement) -> gpui_kit::StyleRefinement + Clone {
    let ring = Ring::from(c.accent);
    move |s| ring.style(s).opacity(1.)
}

/// A checkbox (`accent-[var(--accent)]`): `Some(true)` checked, `None`
/// indeterminate.
fn checkbox(id: String, state: Option<bool>, enabled: bool, c: &Colors) -> Stateful<Div> {
    let on = state != Some(false);
    hit(id)
        .key_context(CHECKBOX_CONTEXT)
        // ChangesList.tsx:463, :760, :860: `cursor-pointer`.
        .cursor_pointer()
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

/// The page's ids for its requests: the page they belong to and the ticket.
struct Mounted {
    page: GitPage,
    generation: u64,
}

/// A code editor the file view shows, and the decorations it carries.
struct CodeView {
    path: String,
    /// The model's revision the editable side's text is from.
    shown: u64,
    /// The old side's text.
    text_for: String,
    state: Entity<EditorState>,
    stripes: RangeDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    gutter: GutterDecorationCollection,
    /// The diff (and dirtiness) the decorations were computed for.
    marks_for: Option<Marks>,
    /// 1-based line numbers shown on the minimap (added on the editable side,
    /// removed on the old side).
    markers: Vec<usize>,
    /// 1-based line number -> "Was here before:\n..." tooltip (editable side
    /// only, cleared while dirty).
    gutter_tooltips: HashMap<usize, SharedString>,
    /// Split's scroll sync: the scroll top last seen, and the passes left
    /// to absorb the echo of a scroll we set (the TS's `ignoreNextEvents`).
    seen_top: f32,
    echo: u8,
    _sub: Option<Subscription>,
    _obs: Subscription,
}

/// What a side's decorations were made from: the diff, by identity (the page
/// keeps one [`ParsedDiff`] per text), and whether the draft was dirty.
struct Marks {
    diff: Option<Arc<ParsedDiff>>,
    dirty: bool,
}

impl Marks {
    fn is(&self, diff: Option<&Arc<ParsedDiff>>, dirty: bool) -> bool {
        self.dirty == dirty
            && match (&self.diff, diff) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

/// A file window, its screen, and the subscription to its events.
struct FileWindow {
    window: AnyWindowHandle,
    screen: Entity<GitScreen>,
    _events: Subscription,
}

pub struct GitScreen {
    data: Arc<dyn GitData>,
    mounted: Option<Mounted>,
    /// The pages left with a commit, a message or a patch on its way
    /// ([`GitPage::goes_on`]).
    left: Vec<Mounted>,
    /// The editors with unsaved text of the workspaces whose page isn't
    /// shown (GF369).
    kept: HashMap<String, Unsaved>,
    /// Their commit messages that were typed and not committed (GF375).
    kept_messages: HashMap<String, String>,
    /// Why the commit or the push of a page that was left failed, for the
    /// next one of the workspace.
    kept_errors: HashMap<String, String>,
    /// The toggles as last read or written (U12f).
    prefs: Prefs,
    /// One file's page: a file window, or the `/git/file` route (U31).
    file_view: bool,
    /// The file windows this page opened.
    windows: Vec<FileWindow>,
    /// The closed ones whose operation still runs: what follows it (a push
    /// after a commit) is theirs to send (GF656).
    closing: Vec<(Entity<GitScreen>, Subscription)>,
    /// A file window that closed: it polls no more.
    closed: bool,
    windows_closed: Option<Subscription>,
    /// The prompt's `running` at the last draw (its end refocuses it).
    prompt_running: bool,
    console_input: Option<Entity<InputState>>,
    console_shown: Option<u64>,
    console_placeholder: Option<&'static str>,
    console_scroll: ScrollHandle,
    /// The branch switcher's list: a branch Tab focuses is scrolled into
    /// view (U22k2a). It lasts as long as the popover is open
    /// (`scroll::area_handle`), so the list opens at its start each time.
    branch_scroll: ScrollHandle,
    /// The changes list's scroll: a control Tab focuses is scrolled into
    /// view (U22k2), as a browser does in the TS's `overflow-y-auto` list.
    changes_scroll: ScrollHandle,
    /// The changes list's rows (GF881).
    changes_list: ChangesList,
    /// The entries count / open state the body was last scrolled for;
    /// `None` on a new page, whose first frame scrolls it (GitConsole.tsx:
    /// 102-107, a layout effect that runs on every mount).
    console_scrolled: Option<(usize, bool)>,
    menu_focus: Option<FocusHandle>,
    menu_focused: bool,
    /// The pointer over the Git submenu's trigger row / its panel, and
    /// whether it was over either at the last draw: leaving both closes the
    /// submenu (ChangeContextMenu.tsx:478, the wrapper's `onMouseLeave`).
    sub_hover: (bool, bool),
    sub_inside: bool,
    focus_commit: bool,
    /// The page was just mounted: its next draw focuses the screen, so the
    /// changes' keys work without a click (U22k). The TS listens on the
    /// window (ChangesList.tsx:403), which needs no focus.
    focus_arrival: bool,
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
    /// The open `confirm()` / `prompt()`.
    dialog: Option<PageDialog>,
    /// The question the dialog drew, as its page's generation and its id:
    /// an answer is that one's only.
    shown_question: Option<(u64, u64)>,
    /// Where the press that closed the branch popover from outside was:
    /// the chip's click on that same press doesn't reopen it (the TS
    /// outside-click `ref` wraps the chip too, BranchSwitcher.tsx:447).
    popover_closed_at: Option<Point<Pixels>>,
    poll_timer: Option<Task<()>>,
    pr_poll_timer: Option<Task<()>>,
    /// The handle held (U12g; the TS's `dragRef`s), until its pointer's
    /// last button is up (U12g2).
    drag: Option<Hold>,
    // Capture starts before the handle sees a press, even for presses elsewhere.
    window_buttons: Buttons,
    /// The commit message box's drawn height, for a drag that starts
    /// before it has one of its own (`ta.getBoundingClientRect().height`).
    commit_area: Rc<Cell<f32>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<GitEvent> for GitScreen {}

/// A handle's GPUI drag payload (drawn as nothing). GPUI's drag gives the
/// hold its cursor and holds every other element's hover off, as
/// Chromium's `:hover` follows the pointer capture; the page follows the
/// pointer itself ([`GitScreen::strip_listeners`]).
#[derive(Clone)]
struct StripDrag;

/// A held handle (U12g2). GPUI cancels its own drag at any button's
/// release, where Chromium's capture lasts until the last button is up, so
/// the page tracks the hold itself: from the press to that release.
#[derive(Clone, Copy)]
struct Hold {
    drag: Drag,
    /// GPUI's drag is off for the rest of the hold: a middle press never
    /// starts one (`on_drag` takes the left button), and a release before
    /// the last one cancelled it. The page's shield stands in for it.
    shield: bool,
}

/// The held handle's shield over the window ([`GitScreen::strip_shield`]),
/// over the page's own overlays.
const SHIELD_PRIORITY: usize = 100;

/// A GPUI button as a held handle counts it ([`Button`]).
fn strip_button(b: MouseButton) -> Option<Button> {
    match b {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Middle => Some(Button::Middle),
        MouseButton::Right => Some(Button::Right),
        MouseButton::Navigate(_) => None,
    }
}

impl Render for StripDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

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
        Req::Push { branch } => data.push_branch(ws, &branch).map(Reply::Output).boxed(),
        Req::CancelSigning => data.cancel_signing(ws).map(Reply::Done).boxed(),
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
            left: Vec::new(),
            kept_errors: HashMap::new(),
            kept: HashMap::new(),
            kept_messages: HashMap::new(),
            prefs: Prefs::default(),
            file_view: false,
            windows: Vec::new(),
            closing: Vec::new(),
            closed: false,
            windows_closed: None,
            prompt_running: false,
            console_input: None,
            console_shown: None,
            console_placeholder: None,
            console_scroll: ScrollHandle::new(),
            branch_scroll: ScrollHandle::new(),
            changes_scroll: ScrollHandle::new(),
            changes_list: ChangesList::default(),
            console_scrolled: None,
            menu_focus: None,
            menu_focused: false,
            sub_hover: (false, false),
            sub_inside: false,
            focus_commit: false,
            focus_arrival: false,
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
            dialog: None,
            shown_question: None,
            popover_closed_at: None,
            poll_timer: None,
            pr_poll_timer: None,
            drag: None,
            window_buttons: Buttons::default(),
            commit_area: Rc::new(Cell::new(0.)),
            _subscriptions: Vec::new(),
        }
    }

    /// The changes list's scroll (tests).
    pub fn changes_scroll(&self) -> &ScrollHandle {
        &self.changes_scroll
    }

    /// The console body's scroll (tests).
    pub fn console_scroll(&self) -> &ScrollHandle {
        &self.console_scroll
    }

    /// The page state (tests, the screenshots).
    pub fn theme(&self) -> ThemeName {
        self.theme
    }

    pub fn page(&self) -> Option<&GitPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The route showed (`Some`) or left (`None`) the Git page of a
    /// workspace. `scope` is the route's own workspace, never the active one
    /// (U21p6b11), so another id is a switch by the user and a new page that
    /// starts empty, as the TS's loads a new document (`select`,
    /// useWorkspaces.ts:157-181; GF192). The same id under a new name, root
    /// or prefix keeps the page.
    pub fn sync(&mut self, scope: Option<Scope>, theme: ThemeName, cx: &mut Context<Self>) {
        let theme_changed = self.theme != theme;
        self.theme = theme;
        // The file windows it opened follow too, whatever page shows.
        for child in &self.windows {
            child.screen.update(cx, |s, cx| {
                if s.theme != theme {
                    s.theme = theme;
                    cx.notify();
                }
            });
        }
        match (scope, self.mounted.as_mut()) {
            (None, None) => {}
            (None, Some(_)) => {
                self.unmount(true);
            }
            (Some(s), Some(m)) if m.page.scope().id == s.id => {
                if m.page.scope() != &s {
                    m.page.set_scope(s);
                    cx.notify();
                }
            }
            (Some(s), _) => {
                // A switch loads a new document in the TS: nothing goes on.
                self.unmount(false);
                self.start_over();
                self.generation += 1;
                let (mut page, mut outs) = GitPage::new(s);
                self.apply_prefs(&mut page);
                if let Some(kept) = self.kept.remove(&page.scope().id) {
                    outs.extend(page.restore(kept));
                }
                if let Some(message) = self.kept_messages.remove(&page.scope().id) {
                    page.commit_box.restore(&message);
                }
                page.commit_box.error = self.kept_errors.remove(&page.scope().id);
                self.focus_arrival = true;
                // The new page's changes list and console start at the top
                // (U21p6f).
                self.changes_scroll = ScrollHandle::new();
                self.console_scroll = ScrollHandle::new();
                self.console_scrolled = None;
                let p = self.prefs.clone();
                self.store(CONSOLE_OPEN_KEY, flag(p.console_open), cx);
                self.store(CONSOLE_HEIGHT_KEY, js_number(p.console_height), cx);
                self.mounted = Some(Mounted {
                    page,
                    generation: self.generation,
                });
                self.shown_revision = None;
                self.run(outs, cx);
            }
        }
        if theme_changed {
            cx.notify();
        }
    }

    /// What the screen holds for the page before a new one: none of it is
    /// the new page's. (The toggles are `localStorage`'s and stay; the
    /// buttons held are the window's.)
    fn start_over(&mut self) {
        self.drag = None;
        self.changes_list = ChangesList::default();
        self.popover_closed_at = None;
        self.focus_commit = false;
        self.prompt_running = false;
        self.sub_hover = (false, false);
        self.sub_inside = false;
    }

    /// Lets the page go. With `go_on`, what it started ends all the same
    /// ([`GitPage::goes_on`]).
    fn unmount(&mut self, go_on: bool) {
        let Some(mut m) = self.mounted.take() else {
            return;
        };
        if let Some(kept) = m.page.take_unsaved() {
            self.kept.insert(m.page.scope().id.clone(), kept);
        }
        if let Some(message) = m.page.commit_box.typed_message() {
            let id = m.page.scope().id.clone();
            self.kept_messages.insert(id, message.to_owned());
        }
        m.page.dispose();
        if go_on && m.page.goes_on() {
            self.left.push(m);
        }
        self.poll_timer = None;
        self.pr_poll_timer = None;
        self.view_options_open = false;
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
            m.page.panel_width = p.panel_width;
            m.page.commit_box_height = p.commit_box_height;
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
        page.panel_width = self.prefs.panel_width;
        page.commit_box_height = self.prefs.commit_box_height;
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

    // ---- U12g: the drag handles -----------------------------------------

    /// A handle's press (`onPointerDown`): the drag starts from the pointer
    /// and the size now (the commit box's drawn height when it has none of
    /// its own, CommitBox.tsx:139-145). Not the right button
    /// ([`Button::starts_drag`]), and not while a handle is held: that
    /// press is another button of the held pointer
    /// ([`Self::strip_button_down`] counted it).
    fn press_strip(
        &mut self,
        strip: Strip,
        button: Button,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.drag.is_some()
            || self.window_buttons != Buttons::of(button)
            || !button.starts_drag()
        {
            return;
        }
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let p = &m.page;
        let start_size = match strip {
            Strip::Panel => p.panel_width,
            Strip::CommitBox => p
                .commit_box_height
                .unwrap_or_else(|| f64::from(self.commit_area.get())),
            Strip::Console => p.console.height,
        };
        self.drag = Some(Hold {
            drag: Drag {
                strip,
                start: coordinate(strip, at),
                start_size,
            },
            shield: button != Button::Left,
        });
        cx.notify();
    }

    /// Whether `strip` is the handle held: it keeps its hover look while
    /// the pointer is captured (Chromium's `:hover` follows
    /// `setPointerCapture`; GPUI draws no hover during a drag).
    fn strip_held(&self, strip: Strip) -> bool {
        self.drag.is_some_and(|h| h.drag.strip == strip)
    }

    /// The pointer moved with a handle held (`onPointerMove` under
    /// `setPointerCapture`, so anywhere in the window, and with any of its
    /// buttons down): the size follows it from the first move, and is drawn;
    /// the console's is stored on each change (page.tsx:247-250), and only
    /// on a change, as the page's effect runs.
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(h) = self.drag else {
            return;
        };
        let d = h.drag;
        let size = d.size_at(coordinate(d.strip, at));
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let p = &mut m.page;
        let was = match d.strip {
            Strip::Panel => Some(std::mem::replace(&mut p.panel_width, size)),
            Strip::CommitBox => p.commit_box_height.replace(size),
            Strip::Console => Some(std::mem::replace(&mut p.console.height, size)),
        };
        if was == Some(size) {
            return;
        }
        // GPUI draws the window after a move only while its own drag is on.
        cx.notify();
        if d.strip == Strip::Console {
            self.prefs.console_height = size;
            self.store(CONSOLE_HEIGHT_KEY, js_number(size), cx);
        }
    }

    /// A move in the window with a handle held: with no button down, the
    /// last release never reached the window (a native menu's tracking
    /// takes it, gpui-macos `synthetic_drag`), so the hold ends there, as
    /// that `pointerup` would have; else the size follows.
    fn strip_moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button.is_none() {
            self.window_buttons = Buttons::default();
            self.release_strip(cx);
        } else {
            self.drag_to(e.position, cx);
        }
    }

    /// A button went down in the window with a handle held: a chorded
    /// press, a `pointermove` to the handle (the size is where the pointer
    /// is already), counted until it comes up.
    fn strip_button_down(&mut self, button: MouseButton) {
        if let Some(b) = strip_button(button) {
            self.window_buttons.down(b);
        }
    }

    /// A button came up in the window, or past its edge, with a handle
    /// held: the last one down is the `pointerup` (`onPointerUp`), which
    /// ends the drag; an earlier one is a `pointermove`, and the drag goes
    /// on. GPUI has cancelled its own drag at it either way.
    fn strip_button_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        let last = strip_button(e.button).is_some_and(|b| self.window_buttons.up(b));
        let Some(h) = self.drag.as_mut() else {
            return;
        };
        if last {
            // The captured second release targets the original seam even
            // when the pointer has left its bounds (U12g3a).
            let reset =
                h.drag.strip == Strip::Panel && e.button == MouseButton::Left && e.click_count == 2;
            self.release_strip(cx);
            if reset {
                self.reset_panel(cx);
            }
        } else if !h.shield {
            h.shield = true;
            cx.notify();
        }
    }

    /// The pointer came up (`onPointerUp` / `onPointerCancel`): the panel's
    /// width and the commit box's height are stored now (page.tsx:205-211,
    /// CommitBox.tsx:154-160).
    fn release_strip(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.drag.take() else {
            return;
        };
        let d = h.drag;
        cx.notify();
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let size = match d.strip {
            Strip::Panel => Some(m.page.panel_width),
            Strip::CommitBox => m.page.commit_box_height,
            Strip::Console => None,
        };
        if let Some((key, v)) = resize::stored_on_release(d.strip, size) {
            match d.strip {
                Strip::Panel => self.prefs.panel_width = v,
                _ => self.prefs.commit_box_height = Some(v),
            }
            self.store(key, js_number(v), cx);
        }
    }

    /// The held handle's window listeners (U12g2): its pointer is captured
    /// (`setPointerCapture`), so every move, press and release in the
    /// window, or past its edge, reaches it, in the capture phase (before
    /// a handle's own press). A press and its release may arrive before
    /// the next frame. Count outside presses too so a chord cannot start a drag.
    fn strip_listeners(cx: &mut Context<Self>) -> AnyElement {
        fn held(view: &WeakEntity<GitScreen>, cx: &App) -> Option<Entity<GitScreen>> {
            view.upgrade()
                .filter(|v| v.read(cx).window_buttons != Buttons::default())
        }
        let view = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let on_move = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && let Some(v) = held(&on_move, cx)
                    {
                        v.update(cx, |this, cx| this.strip_moved(e, cx));
                    }
                });
                let on_down = view.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && let Some(v) = on_down.upgrade()
                    {
                        v.update(cx, |this, _| this.strip_button_down(e.button));
                    }
                });
                let on_up = view.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && let Some(v) = held(&on_up, cx)
                    {
                        v.update(cx, |this, cx| this.strip_button_up(e, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// A clear layer over the whole window while a handle is held past a
    /// press (GPUI's drag on, or [`Hold::shield`]): the capture's stand-in.
    /// Nothing under the pointer hovers or takes a press (a chorded
    /// button's press goes to the captured handle in Chromium), and the
    /// handle's cursor shows everywhere. Not over a press that hasn't moved
    /// yet: the seam's double click ends over the seam. The wheel still
    /// scrolls what's under it (`wheel` isn't captured).
    fn strip_shield(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let h = self.drag.filter(|h| h.shield || cx.has_active_drag())?;
        let vp = window.viewport_size();
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("git-strip-shield")
                        .debug_selector(|| "git-strip-shield".into())
                        .w(vp.width)
                        .h(vp.height)
                        .block_mouse_except_scroll()
                        .cursor(strip_cursor(h.drag.strip)),
                ),
            )
            .with_priority(SHIELD_PRIORITY)
            .into_any_element(),
        )
    }

    /// A double click on the panel's seam (`onPanelDragDoubleClick`,
    /// page.tsx:212-217): back to 320, stored. Its second press held the
    /// seam, so the same release's [`Self::release_strip`] (the window's
    /// capture phase, before this) already asks for the redraw.
    fn reset_panel(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        m.page.panel_width = resize::PANEL_DEFAULT;
        self.prefs.panel_width = resize::PANEL_DEFAULT;
        self.store(
            resize::PANEL_WIDTH_KEY,
            js_number(resize::PANEL_DEFAULT),
            cx,
        );
    }

    /// The commit box's and the console's top strip (CommitBox.tsx:351-361,
    /// GitConsole.tsx:267-279): a `role="separator"` named by its
    /// `aria-label`, no tab stop; `group flex h-1.5 cursor-ns-resize
    /// items-center justify-center select-none hover:bg-[var(--accent)]/30`,
    /// its `h-px w-8` hairline turning accent.
    fn row_strip(
        &self,
        id: &'static str,
        strip: Strip,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (accent, lit) = (h(c.accent), a(c.accent, 30.));
        let held = self.strip_held(strip);
        hit(id)
            .group(id)
            .role(Role::Splitter)
            .aria_label(strip.label())
            .aria_orientation(strip_orientation(strip))
            .flex()
            .flex_none()
            .h(px(6.))
            .items_center()
            .justify_center()
            .cursor(strip_cursor(strip))
            .hover(move |d| d.bg(lit))
            .when(held, |d| d.bg(lit))
            .child(
                div()
                    .h(px(1.))
                    .w(px(32.))
                    .bg(if held { accent } else { h(c.border) })
                    .group_hover(id, move |d| d.bg(accent))
                    .when(held, |d| d.debug_selector(move || format!("{id}-held"))),
            )
            .on_any_mouse_down(cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                if let Some(b) = strip_button(e.button) {
                    this.press_strip(strip, b, e.position, cx);
                }
            }))
            .on_drag(StripDrag, |d, _, _, cx| cx.new(|_| d.clone()))
            .a11y()
            .into_any_element()
    }

    /// The seam between the changes list and the diff (page.tsx:1858-1871):
    /// a `role="separator"` "Resize changes panel", no tab stop; a `w-1`
    /// band that lights `bg-[var(--accent)]/30` on hover, grabbed through
    /// its 12 px target (`absolute inset-y-0 -left-1 -right-1`), a double
    /// click resetting it. Drawn as the main row's last child at the
    /// panel's edge (`left`), so the target lies over both panes, as the
    /// TS's positioned span does (Taffy places an absolute child in its
    /// parent's box, so the row needs no `relative`); the band's own 4 px
    /// in the row are an empty spacer.
    fn panel_seam(&self, left: f32, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        const ID: &str = "git-panel-resizer";
        let lit = a(c.accent, 30.);
        let held = self.strip_held(Strip::Panel);
        hit(ID)
            .group(ID)
            .role(Role::Splitter)
            .aria_label(Strip::Panel.label())
            .aria_orientation(strip_orientation(Strip::Panel))
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(left - 4.))
            .w(px(12.))
            .cursor(strip_cursor(Strip::Panel))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(4.))
                    .w(px(4.))
                    .group_hover(ID, move |d| d.bg(lit))
                    .when(held, |d| d.bg(lit).debug_selector(|| format!("{ID}-held"))),
            )
            .on_any_mouse_down(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if let Some(b) = strip_button(e.button) {
                    this.press_strip(Strip::Panel, b, e.position, cx);
                }
            }))
            .on_drag(StripDrag, |d, _, _, cx| cx.new(|_| d.clone()))
            .a11y()
            .into_any_element()
    }

    // ---- U12i: the editor's Tab -------------------------------------------

    /// The editable side's field, when it has the focus and the file can
    /// be written.
    fn tab_target(&self, window: &Window, cx: &App) -> Option<Entity<EditorState>> {
        let e = self.mounted.as_ref()?.page.editor.as_ref()?;
        if e.read_only() {
            return None;
        }
        let state = self.editor_view.as_ref()?.state.clone();
        state
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
            .then_some(state)
    }

    /// Tab in the file's editor (`onRightKeyDown`, FileEditor.tsx:670-686):
    /// in the editable side of a writable file the selection, on one line
    /// or many, becomes exactly two spaces, the caret after them. Shift+Tab,
    /// the read-only old side and a read-only file (`if (readOnly)
    /// return;`) keep the browser's Tab, which leaves the `<textarea>`:
    /// gpui-base's indent and outdent never run here.
    fn editor_tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if back {
            window.focus_prev(cx);
        } else if let Some(state) = self.tab_target(window, cx) {
            state.update(cx, |s, cx| s.replace(file_editor::TAB_TEXT, window, cx));
        } else {
            window.focus_next(cx);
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
        Self::file_page(data, scope, &sel.path, Some(sel.mode), theme, prefs, cx)
    }

    /// `app/[workspaceId]/git/file/page.tsx` mounted (U31): `GitFileWindow`
    /// for the route's `?path=` (`""` when it has none) and its parsed
    /// `?mode=`, the toggles as `localStorage` holds them. The host's main
    /// window shows it on the route; [`Self::file_window`] is the pop-out.
    pub fn file_page(
        data: Arc<dyn GitData>,
        scope: Scope,
        path: &str,
        mode: Option<DiffMode>,
        theme: ThemeName,
        prefs: Prefs,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut s = GitScreen::new(data, cx);
        s.theme = theme;
        s.set_prefs(prefs);
        s.file_view = true;
        s.generation += 1;
        let (mut page, outs) = GitPage::new_window(scope, path, mode);
        s.apply_prefs(&mut page);
        s.mounted = Some(Mounted {
            page,
            generation: s.generation,
        });
        s.run(outs, cx);
        s
    }

    /// The route moved on within a file page's workspace (U31): the
    /// workspace record re-read (a new name or root), another `?path=`
    /// ([`GitPage::set_window_path`]: the same page, as Next keeps it), the
    /// theme. Another workspace is a new page: the host makes a new screen.
    pub fn sync_file(
        &mut self,
        scope: Scope,
        path: &str,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) {
        let mut changed = self.theme != theme;
        self.theme = theme;
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        if m.page.scope() != &scope && m.page.scope().id == scope.id {
            m.page.set_scope(scope);
            changed = true;
        }
        if m.page.window.as_ref().is_some_and(|w| w.path != path) {
            let outs = m.page.set_window_path(path);
            self.run(outs, cx);
        } else if changed {
            cx.notify();
        }
    }

    /// The data this screen reads (the host's file page reads the same).
    pub fn data(&self) -> Arc<dyn GitData> {
        self.data.clone()
    }

    /// Whether this screen shows one file: a file window, or the
    /// `/git/file` route's page.
    pub fn is_file_window(&self) -> bool {
        self.file_view
    }

    /// The file windows this page opened, and their screens (tests).
    pub fn file_windows(&self) -> Vec<(AnyWindowHandle, Entity<GitScreen>)> {
        self.windows
            .iter()
            .map(|w| (w.window, w.screen.clone()))
            .collect()
    }

    /// A window closed: a file window's screen goes with it, once its
    /// operation has ended.
    fn window_closed(&mut self, id: WindowId, cx: &mut Context<Self>) {
        let Some(at) = self.windows.iter().position(|w| w.window.window_id() == id) else {
            return;
        };
        let screen = self.windows.remove(at).screen;
        screen.update(cx, |s, _| {
            s.closed = true;
            s.poll_timer = None;
            s.pr_poll_timer = None;
        });
        if !screen.read(cx).operating() {
            return;
        }
        let ended = cx.observe(&screen, |this: &mut Self, screen, cx| {
            if !screen.read(cx).operating() {
                this.closing.retain(|(s, _)| *s != screen);
            }
        });
        self.closing.push((screen, ended));
    }

    /// The window is about to close: whether it has to wait for an answer.
    fn ask_close(&mut self, cx: &mut Context<Self>) -> bool {
        let asks = self.mounted.as_mut().is_some_and(|m| m.page.ask_close());
        cx.notify();
        asks
    }

    /// Closes `window` if it is a Git file window; unsaved text asks first, as
    /// the window's own close button does.
    pub fn close_file_window(window: &mut Window, cx: &mut App) {
        let Some(root) = window.root::<gpui_kit::base::Root>().flatten() else {
            return;
        };
        let Ok(screen) = root.read(cx).view().clone().downcast::<GitScreen>() else {
            return;
        };
        if screen.read(cx).file_view && !screen.update(cx, |s, cx| s.ask_close(cx)) {
            window.remove_window();
        }
    }

    /// The editor's unsaved text, taken from a file page that goes.
    pub fn take_unsaved(&mut self) -> Option<Unsaved> {
        self.mounted.as_mut()?.page.take_unsaved()
    }

    /// Puts it back ([`Self::take_unsaved`]) on a new page of that file.
    pub fn restore(&mut self, kept: Unsaved, cx: &mut Context<Self>) {
        self.act(|p| p.restore(kept), cx);
    }

    /// The files with unsaved text: this page's, those of the pages left,
    /// and its file windows'.
    pub fn unsaved_files(&self, cx: &App) -> Vec<String> {
        let shown = self.page().and_then(GitPage::unsaved_file);
        let left = self.kept.values().map(Unsaved::path);
        let mut files: Vec<String> = shown.into_iter().chain(left).map(str::to_owned).collect();
        for w in &self.windows {
            files.extend(w.screen.read(cx).unsaved_files(cx));
        }
        files
    }

    fn operating(&self) -> bool {
        self.page().is_some_and(|p| p.busy.is_some())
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
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            let screen = cx.new(|cx| GitScreen::file_window(data, scope, sel, theme, prefs, cx));
            // A control that goes with the focus leaves it to the screen, so
            // the window's keys go on (GF476).
            screen.update(cx, |_, cx| {
                cx.on_focus_lost(window, |this: &mut Self, window, cx| {
                    this.focus_root(window, cx)
                })
                .detach();
            });
            let asks = screen.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                !asks.update(cx, |s, cx| s.ask_close(cx)).unwrap_or_default()
            });
            screen
        });
        let Ok((handle, child)) = opened else {
            return;
        };
        let sub = cx.subscribe(
            &child,
            move |this: &mut Self, _, ev: &GitEvent, cx| match ev {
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
                GitEvent::CloseWindow => cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }),
                _ => {}
            },
        );
        self.windows.push(FileWindow {
            window: handle,
            screen: child,
            _events: sub,
        });
        if self.windows_closed.is_none() {
            let this = cx.entity().downgrade();
            self.windows_closed = Some(cx.on_window_closed(move |cx, id| {
                let _ = this.update(cx, |this, cx| this.window_closed(id, cx));
            }));
        }
    }

    /// ↑ / ↓ scroll the row they select into the changes list, by the
    /// least that shows it (ChangesList.tsx:400, `scrollIntoView({ block:
    /// "nearest" })`, which the TS also runs when the selection was already
    /// at the list's end). Only the arrows call it: a click selects a row
    /// without scrolling, and Tab's reveal is the toolkit's.
    fn reveal_selected(&mut self) {
        let Some(selected) = self.page().and_then(|p| p.selected.clone()) else {
            return;
        };
        // A row that isn't in the list (its group or folder is folded) has
        // no place, and nothing scrolls.
        let key = changes_rows::file_key(&selected.path, selected.mode);
        let list = &self.changes_list.list;
        let Some((top, _)) = list.bounds_of(&key, &self.changes_scroll) else {
            return;
        };
        // Without the line under a group's last row.
        let bottom = top + px(changes_rows::ROW_PX);
        let view = self.changes_scroll.bounds();
        let offset = self.changes_scroll.offset();
        let to = changes::reveal_offset(
            (f32::from(top), f32::from(bottom)),
            (f32::from(view.top()), f32::from(view.bottom())),
            f32::from(offset.y),
            f32::from(self.changes_scroll.max_offset().y),
        );
        // `act` has asked for the next frame already.
        if px(to) != offset.y {
            self.changes_scroll.set_offset(point(offset.x, px(to)));
        }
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
        let of = (m.generation, m.page.scope().id.clone());
        self.carry_out(of, outs, cx);
        self.persist(cx);
        cx.notify();
    }

    /// The answer to a request of the page of `generation`, shown or left.
    fn answered(&mut self, generation: u64, ticket: u64, reply: Reply, cx: &mut Context<Self>) {
        if self.mounted.as_ref().map(|m| m.generation) == Some(generation) {
            return self.act(|p| p.reply(ticket, reply), cx);
        }
        let Some(at) = self.left.iter().position(|m| m.generation == generation) else {
            return;
        };
        let page = &mut self.left[at].page;
        let ws = page.scope().id.clone();
        let before = page.commit_box.message().to_owned();
        let outs = page.reply_left(ticket, reply);
        // Claude's message takes the place of what was typed.
        if page.commit_box.message() != before && self.kept_messages.get(&ws) == Some(&before) {
            self.kept_messages.remove(&ws);
        }
        if !page.goes_on()
            && let Some(error) = self.left.remove(at).page.commit_box.error
        {
            match self.mounted.as_mut().filter(|m| m.page.scope().id == ws) {
                Some(m) => {
                    m.page.commit_box.error = Some(error);
                    cx.notify();
                }
                None => {
                    self.kept_errors.insert(ws.clone(), error);
                }
            }
        }
        self.carry_out((generation, ws), outs, cx);
    }

    fn carry_out(
        &mut self,
        (generation, ws): (u64, String),
        outs: Vec<Out>,
        cx: &mut Context<Self>,
    ) {
        for out in outs {
            match out {
                Out::Send(ticket, req) => {
                    let message = match &req {
                        Req::Commit { message, .. } | Req::SaveDraft { message } => {
                            Some(message.clone())
                        }
                        _ => None,
                    };
                    let ws = ws.clone();
                    let fut = request(&self.data, &ws, req);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            if this.mounted.as_ref().map(|m| m.generation) != Some(generation) {
                                match (message, &reply) {
                                    (Some(sent), Reply::Commit(Ok(_))) => {
                                        this.committed_after_leaving(&ws, &sent, cx);
                                    }
                                    (Some(draft), Reply::Done(Ok(()))) => {
                                        this.drafted_after_leaving(&ws, &draft, cx);
                                    }
                                    _ => {}
                                }
                            }
                            this.answered(generation, ticket, reply, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                // Closed, nothing asks again.
                Out::Arm { .. } | Out::ArmPr { .. } if self.closed => {}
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
                Out::ArmPr { timer, ms } => {
                    let delay = Duration::from_millis(ms.max(0.) as u64);
                    self.pr_poll_timer = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(delay).await;
                        this.update(cx, |this, cx| {
                            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                                let visible = !this.hidden;
                                this.act(|p| p.pr_timer_fired(timer, visible), cx);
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
                Out::SavePatch {
                    file_name,
                    text,
                    done,
                } => {
                    // The browser's download: the user picks where (the
                    // Downloads folder first).
                    let dir = std::env::var_os("HOME")
                        .map(|h| std::path::PathBuf::from(h).join("Downloads"))
                        .unwrap_or_default();
                    let picked = cx.prompt_for_new_path(&dir, Some(&file_name));
                    cx.spawn(async move |this, cx| {
                        let saved = match picked.await {
                            Ok(Ok(Some(path))) => cx
                                .background_spawn(async move {
                                    claudius_core::save_file::save(&path, text.as_bytes())
                                })
                                .await
                                .map_err(|e| e.to_string()),
                            Ok(Err(e)) => Err(e.to_string()),
                            // Cancelled: nothing was saved.
                            Ok(Ok(None)) | Err(_) => return,
                        };
                        this.update(cx, |this, cx| {
                            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                                this.act(
                                    |p| match &saved {
                                        Ok(()) => p.patch_saved(&done),
                                        Err(why) => p.patch_not_saved(why),
                                    },
                                    cx,
                                );
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::OpenWindow(sel) => self.open_file_window(sel, cx),
                Out::FocusCommit => self.focus_commit = true,
                Out::CloseWindow => cx.emit(GitEvent::CloseWindow),
            }
        }
    }

    /// The message Claude wrote after its page was left is the workspace's
    /// draft now. A page already back shows it, unless something is typed
    /// there.
    fn drafted_after_leaving(&mut self, ws: &str, draft: &str, cx: &mut Context<Self>) {
        if let Some(m) = self.mounted.as_mut().filter(|m| m.page.scope().id == ws) {
            m.page.drafted(draft);
            cx.notify();
        }
    }

    /// The commit of `sent` landed after its page was left: the message isn't
    /// kept for the next one any more, nor in the box of one already back. A
    /// commit that fails leaves it.
    fn committed_after_leaving(&mut self, ws: &str, sent: &str, cx: &mut Context<Self>) {
        if self.kept_messages.get(ws).is_some_and(|m| m == sent) {
            self.kept_messages.remove(ws);
        }
        if let Some(m) = self.mounted.as_mut().filter(|m| m.page.scope().id == ws) {
            m.page.commit_box.committed(sent);
            m.page.drafted("");
            cx.notify();
        }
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
        // `placeholder:text-[var(--muted)]` (BranchSwitcher.tsx:477, U43a2).
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search branches…")
                .placeholder_color(claudius_gpui_theme::placeholder_muted(100.))
        });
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
            cx.observe_window_visibility(window, |this: &mut Self, v, _window, cx| {
                this.set_hidden(v == WindowVisibility::Hidden, cx);
            }),
        ];
        self.message = Some(message);
        self.branch_filter = Some(filter);
    }

    /// The model's text into the inputs: a reset of the commit box, the
    /// popover's filter.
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
                // `<Link href="/">` (page.tsx:1600), named by its text.
                hit("git-chat-link")
                    .pressable(Role::Link, "Chat", c.accent)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(GitEvent::Navigate("/".into()));
                    }))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .a11y(),
            )
            .child(div().opacity(0.5).child("·"))
            .child(icon("GitBranch", 14., muted))
            .child(div().font_weight(FontWeight::MEDIUM).child("Git"))
            .child(
                // Shrinks (with an ellipsis) before the buttons do.
                hit("git-root-path")
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_color(muted)
                    .tooltip(tooltip(p.scope().root_path.clone()))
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
        if let Some(chip) = p.base_chip() {
            row = row.child(
                div()
                    .id("git-behind-base")
                    .debug_selector(|| "git-behind-base".into())
                    .flex_none()
                    .whitespace_nowrap()
                    .rounded(px(4.))
                    .bg(h(c.panel_2))
                    .px(px(6.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .map(text_px(10., 12.))
                    .text_color(a(step("amber-300"), 90.))
                    .tooltip(tooltip(chip.title))
                    .child(chip.text),
            );
        }
        if p.base_divergence
            .as_ref()
            .is_some_and(|d| d.pr_has_new_commits)
        {
            let sky300 = h(step("sky-300"));
            row = row.child(
                div()
                    .id("git-pr-new-commits")
                    .debug_selector(|| "git-pr-new-commits".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .whitespace_nowrap()
                    .rounded_full()
                    .border_1()
                    .border_color(a(step("sky-400"), 40.))
                    .bg(a(step("sky-400"), 10.))
                    .px(px(6.))
                    .py(px(2.))
                    .map(text_px(10., 12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(sky300)
                    .tooltip(tooltip(pr_badge::PR_NEW_COMMITS_TITLE.to_owned()))
                    .child(icon("GitCommitHorizontal", 12., sky300))
                    .child("New commits"),
            );
        }
        // Each `<button>` is named by its text (the label, then the count
        // pill's number) and described by its `title` (page.tsx:1664-1784).
        let counted = |label: &'static str, n: f64| {
            if n > 0. {
                format!("{label} {}", js_number(n))
            } else {
                label.to_owned()
            }
        };
        let remote = |id: &str, name: String, op: crate::data::RemoteOp, cx: &mut Context<Self>| {
            header_button(id, sync_ok, c)
                .pressable_or_disabled(!sync_ok, Role::Button, name, c.accent)
                .when(sync_ok, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.act(|p| p.run_remote(op), cx);
                    }))
                })
        };
        let stage =
            |id: &str, name: &'static str, op: crate::data::StageOp, cx: &mut Context<Self>| {
                header_button(id, stage_ok, c)
                    .pressable_or_disabled(!stage_ok, Role::Button, name, c.accent)
                    .when(stage_ok, |d| {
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
                remote(
                    "git-fetch",
                    label(page::Busy::Fetch, "Fetch", "Fetching…").into(),
                    RemoteOp::Fetch,
                    cx,
                )
                .aria_description("git fetch --all --prune")
                .tooltip(tooltip("git fetch --all --prune".into()))
                .child(icon("CloudDownload", 12., muted))
                .child(small(label(page::Busy::Fetch, "Fetch", "Fetching…")))
                .a11y_disabled(!sync_ok),
            )
            .child(
                remote(
                    "git-pull",
                    counted(label(page::Busy::Pull, "Pull", "Pulling…"), behind),
                    RemoteOp::Pull,
                    cx,
                )
                .aria_description(page::pull_title(behind))
                .tooltip(tooltip(page::pull_title(behind)))
                .child(icon("ArrowDownToLine", 12., muted))
                .child(small(label(page::Busy::Pull, "Pull", "Pulling…")))
                .when(behind > 0., |d| {
                    d.child(count_badge("pull-badge", behind, c))
                })
                .a11y_disabled(!sync_ok),
            )
            .child(
                header_button("pull-with-claude-button", sync_ok, c)
                    .pressable_or_disabled(
                        !sync_ok,
                        Role::Button,
                        counted(
                            label(page::Busy::Pull, "Pull + resolve", "Pulling…"),
                            behind,
                        ),
                        c.accent,
                    )
                    .when(sync_ok, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.act(GitPage::run_pull_with_claude, cx);
                        }))
                    })
                    .aria_description(page::pull_resolve_title(behind))
                    .tooltip(tooltip(page::pull_resolve_title(behind)))
                    .child(icon("Sparkles", 12., muted))
                    .child(icon("ArrowDownToLine", 12., muted))
                    .child(small(label(page::Busy::Pull, "Pull + resolve", "Pulling…")))
                    .when(behind > 0., |d| {
                        d.child(count_badge("pull-resolve-badge", behind, c))
                    })
                    .a11y_disabled(!sync_ok),
            )
            .child(
                remote(
                    "git-push",
                    counted(label(page::Busy::Push, "Push", "Pushing…"), ahead),
                    RemoteOp::Push,
                    cx,
                )
                .aria_description(page::push_title(ahead))
                .tooltip(tooltip(page::push_title(ahead)))
                .child(icon("ArrowUpFromLine", 12., muted))
                .child(small(label(page::Busy::Push, "Push", "Pushing…")))
                .when(ahead > 0., |d| d.child(count_badge("push-badge", ahead, c)))
                .a11y_disabled(!sync_ok),
            )
            .child(div().mx(px(4.)).h(px(12.)).w(px(1.)).bg(h(c.border)))
            .child(
                stage("git-stage", "Stage", StageOp::Stage, cx)
                    .aria_description("Stage selected")
                    .tooltip(tooltip("Stage selected".into()))
                    .child(icon("Plus", 12., muted))
                    .child(small("Stage"))
                    .a11y_disabled(!stage_ok),
            )
            .child(
                stage("git-unstage", "Unstage", StageOp::Unstage, cx)
                    .aria_description("Unstage selected")
                    .tooltip(tooltip("Unstage selected".into()))
                    .child(icon("Minus", 12., muted))
                    .child(small("Unstage"))
                    .a11y_disabled(!stage_ok),
            )
            .child(
                header_button_hover("git-rollback", stage_ok, c, red_hover, red300)
                    .pressable_or_disabled(!stage_ok, Role::Button, "Rollback", c.accent)
                    .when(stage_ok, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.act(|p| p.run_stage(StageOp::Discard), cx);
                        }))
                    })
                    .aria_description("Discard local changes (rollback)")
                    .text_color(red300)
                    .tooltip(tooltip("Discard local changes (rollback)".into()))
                    .child(icon("Undo2", 12., red300))
                    .child(small("Rollback"))
                    .a11y_disabled(!stage_ok),
            )
            .child(
                // An icon button: named by its `title` (page.tsx:1779).
                header_button("git-refresh", refresh_ok, c)
                    .pressable_or_disabled(!refresh_ok, Role::Button, "Refresh", c.accent)
                    .when(refresh_ok, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.act(GitPage::refresh, cx)))
                    })
                    .w(px(24.))
                    .justify_center()
                    .tooltip(tooltip("Refresh".into()))
                    .child(spinning_when(
                        motion::spinners(p).status,
                        "RefreshCw",
                        14.,
                        muted,
                        "git-refresh-spinner",
                    ))
                    .a11y_disabled(!refresh_ok),
            );
        row.child(buttons).into_any_element()
    }

    fn branch_chip(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let current = p.branch_label();
        let enabled = p.busy.is_none() && current.is_some();
        let open = p.branches.open;
        let (panel_2, fg, muted) = (h(c.panel_2), h(c.foreground), h(c.muted));
        // Named by its text, described by its `title`; the TS button has no
        // `aria-expanded` (BranchSwitcher.tsx:448-453).
        let chip = header_button("branch-switcher-button", enabled, c)
            .pressable_or_disabled(
                !enabled && !open,
                Role::Button,
                branches::chip_label(current.as_deref()),
                c.accent,
            )
            .aria_description(branches::chip_title(current.as_deref()))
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
            })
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
            .a11y_disabled(!(enabled || open));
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
            .overflow_y_scroll()
            .scroll_focus_into_view(&self.branch_scroll);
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
                    .debug_selector(|| "branch-switcher-search-row".into())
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
                            // A bare `text-xs` line (BranchSwitcher.tsx:477, U21p13n).
                            .when_some(self.branch_filter.as_ref(), |d, f| {
                                d.child(TextBox::XS.bare(Input::new(f)))
                            }),
                    )
                    .child(
                        // An icon button named by its `title`
                        // (BranchSwitcher.tsx:480-484).
                        header_button("branch-switcher-refresh", !b.loading, c)
                            .pressable_or_disabled(b.loading, Role::Button, "Refresh", c.accent)
                            .when(!b.loading, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.act(GitPage::reload_branches, cx);
                                }))
                            })
                            .w(px(20.))
                            .h(px(20.))
                            .justify_center()
                            .tooltip(tooltip("Refresh".into()))
                            .child(spinning_when(
                                motion::spinners(p).branches,
                                "RefreshCw",
                                12.,
                                muted,
                                "branch-switcher-refresh-spinner",
                            ))
                            .a11y_disabled(b.loading),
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
                // BranchSwitcher.tsx:566-573, named by its text.
                hit("branch-switcher-new")
                    .pressable(Role::Button, "New branch…", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(
                            |p| p.branch_action(BranchAction::NewBranch { start_point: None }),
                            cx,
                        );
                    }))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .hover(move |d| d.bg(panel_2))
                    .child(icon("Plus", 14., h(c.foreground)))
                    .child("New branch…")
                    .a11y(),
            ),
        );
        let mut menu_el = None;
        if let Some(key) = &b.menu_for
            && let Some(br) = b.branch_for_key(key)
        {
            let items = branches::actions_for(br, current.as_deref());
            // `role="menu"`, unnamed as in the TS (BranchSwitcher.tsx:586).
            let mut menu = div()
                .id("branch-menu")
                .role(Role::Menu)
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
            let last_idx = items.len().saturating_sub(1);
            let menu_inner = inner_radius(px(8.), px(1.));
            for (i, item) in items.into_iter().enumerate() {
                let enabled = b.item_enabled(&item);
                let danger = item.danger;
                let red_hover = a(step("red-500"), 15.);
                let action = item.action.clone();
                // `role="menuitem"`, named by its text, `disabled` as the
                // TS (BranchSwitcher.tsx:595-599).
                menu = menu.child(
                    hit(format!("branch-menu-item-{i}"))
                        .pressable_or_disabled(
                            !enabled,
                            Role::MenuItem,
                            item.label.clone(),
                            c.accent,
                        )
                        .px(px(12.))
                        .py(px(6.))
                        .map(text_px(12., 16.))
                        .when(i == last_idx, |d| d.rounded_b(menu_inner))
                        .when(danger, |d| d.text_color(red300))
                        .when(!enabled, |d| d.opacity(0.4))
                        .when(enabled, |d| {
                            d.hover(move |d| d.bg(if danger { red_hover } else { panel_2 }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let action = action.clone();
                                    this.act(|p| p.branch_action(action), cx);
                                }))
                        })
                        .child(item.label)
                        .a11y_disabled(!enabled),
                );
            }
            menu_el = Some(menu.a11y());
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
        // Named by its text (the name, then the upstream it shows) and, when
        // that isn't the name alone, described by its `title`
        // (BranchSwitcher.tsx:665-689); `disabled` while it is busy.
        let upstream = br.upstream.clone().filter(|_| br.is_local());
        let pick_name = match &upstream {
            Some(up) => format!("{} {up}", br.name),
            None => br.name.clone(),
        };
        let pick = hit(format!("branch-row-{}-{}", br.kind, br.name))
            .pressable_or_disabled(busy, Role::Button, pick_name, c.accent)
            .when(upstream.is_some(), |d| d.aria_description(br.name.clone()))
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
            .when_some(upstream, |d, up| {
                d.child(
                    div()
                        .flex_none()
                        .font_family(fonts::MONO)
                        .map(text_px(10., 14.))
                        .text_color(muted)
                        .id("branch-upstream")
                        .debug_selector({
                            let name = br.name.clone();
                            move || format!("branch-upstream-{name}")
                        })
                        .tooltip(tooltip(format!("tracks {up}")))
                        .child(up),
                )
            })
            .a11y_disabled(busy);
        // Named by its `title`, with `aria-expanded`
        // (BranchSwitcher.tsx:692-709).
        let toggle_title = if menu_open {
            "Hide branch actions"
        } else {
            "Show branch actions"
        };
        let toggle = hit(format!("branch-actions-{}-{}", br.kind, br.name))
            .pressable(Role::Button, toggle_title, c.accent)
            .disclosure(menu_open)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(m) = this.mounted.as_mut() {
                    m.page.branches.toggle_menu(&key);
                    cx.notify();
                }
            }))
            .mr(px(4.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(4.))
            .hover(move |d| d.bg(panel).text_color(fg))
            .tooltip(tooltip(toggle_title.into()))
            .child(icon(
                "ChevronRight",
                12.,
                if menu_open { fg } else { muted },
            ))
            .a11y();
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

    /// The open merge or rebase, with Continue and Abort (not TS, GF729).
    fn operation_bar(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let op = p.open_operation()?;
        let ok = p.busy.is_none();
        let amber = step("amber-500");
        Some(
            div()
                .debug_selector(|| "git-operation".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(4.))
                .border_b_1()
                .border_color(a(amber, 30.))
                .bg(a(amber, 10.))
                .map(text_px(11., 14.))
                .text_color(h(c.foreground))
                .child(icon("AlertTriangle", 12., h(amber)))
                .child(div().flex_1().min_w_0().truncate().child(format!(
                    "A {op} is in progress. Resolve and commit its files, then continue."
                )))
                .child(
                    header_button("git-operation-continue", ok, c)
                        .pressable_or_disabled(!ok, Role::Button, "Continue", c.accent)
                        .child("Continue")
                        .when(ok, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.act(GitPage::continue_operation, cx);
                            }))
                        })
                        .a11y_disabled(!ok),
                )
                .child(
                    header_button("git-operation-abort", ok, c)
                        .pressable_or_disabled(!ok, Role::Button, "Abort", c.accent)
                        .child("Abort")
                        .when(ok, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.act(GitPage::abort_operation, cx);
                            }))
                        })
                        .a11y_disabled(!ok),
                )
                .into_any_element(),
        )
    }

    /// A commit waits for its signing program (not TS, GF998).
    fn signing_bar(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let program = p.data.as_ref()?.more.signing.as_deref()?;
        let amber = step("amber-500");
        Some(
            div()
                .debug_selector(|| "git-signing".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(4.))
                .border_b_1()
                .border_color(a(amber, 30.))
                .bg(a(amber, 10.))
                .map(text_px(11., 14.))
                .text_color(h(c.foreground))
                .child(icon("AlertTriangle", 12., h(amber)))
                .child(div().flex_1().min_w_0().truncate().child(format!(
                    "Waiting for your signing program ({program}). It may be asking for a passphrase."
                )))
                .child(
                    header_button("git-signing-cancel", true, c)
                        .pressable(Role::Button, "Cancel", c.accent)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.act(GitPage::cancel_signing, cx);
                        }))
                        .child("Cancel")
                        .a11y(),
                )
                .into_any_element(),
        )
    }

    fn banner(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = p.banner()?.to_owned();
        let red300 = h(step("red-300"));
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
                    // page.tsx:1794-1800, named by its text.
                    hit("git-banner-console")
                        .pressable(Role::Button, "View in console →", c.accent)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.mounted.as_mut() {
                                m.page.console.open = true;
                            }
                            cx.emit(GitEvent::ShowConsole);
                            this.persist(cx);
                            cx.notify();
                        }))
                        .flex_none()
                        .child("View in console →")
                        .a11y(),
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

    fn changes(
        &self,
        p: &GitPage,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(data) = &p.data else {
            return Self::empty("git-empty", "Loading…", c);
        };
        if !data.is_repo {
            return Self::empty("git-empty", "This workspace isn't a git repository.", c);
        }
        let mount = self.mounted.as_ref().map_or(0, |m| m.generation);
        let rows = self.changes_list.rows(p, mount);
        let n = rows.files;
        let all = rows.all_checked(&p.checked);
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
                // ChangesList.tsx:460-470: `aria-label`, indeterminate.
                checkbox("changes-select-all".into(), all, n > 0, c)
                    .pressable_or_disabled(n == 0, Role::CheckBox, "Select all changes", c.accent)
                    .toggle(checked(all))
                    .when(n > 0, |d| {
                        let next = all != Some(true);
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(m) = this.mounted.as_mut() {
                                m.page.toggle_all(next);
                                cx.notify();
                            }
                        }))
                    })
                    .a11y_disabled(n == 0),
            )
            .child("CHANGES")
            .child(div().ml_auto().child(format!("{n} file{}", plural(n))))
            .child(self.view_options(c, cx))
            .child(
                // ChangesList.tsx:482-487: `aria-label` and `title`.
                hit("changes-refresh")
                    .pressable_or_disabled(refreshing, Role::Button, "Refresh changes", c.accent)
                    .aria_description("Refresh — re-run git status")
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
                    .child(spinning_when(
                        motion::spinners(p).status,
                        "RefreshCw",
                        12.,
                        muted,
                        "changes-refresh-spinner",
                    ))
                    .a11y_disabled(refreshing),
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
        let line = a(c.border, 60.);
        let list =
            self.changes_list
                .list
                .draw(&rows.table, &self.changes_scroll, window, cx, |i, cx| {
                    let row = &rows.rows[i];
                    let el = match &row.what {
                        What::Group { key, title, count } => {
                            self.group_row(p, *key, title, *count, c, cx)
                        }
                        What::Dir {
                            name,
                            path,
                            files,
                            mode,
                            depth,
                        } => {
                            let state = rows.dir_checked(i, files, &p.checked);
                            self.dir_row(p, (name, path), files, state, *mode, *depth, c, cx)
                        }
                        What::File { file, mode, depth } => {
                            self.file_row(p, file, *mode, *depth, p.group_by_directory, c, cx)
                        }
                    };
                    if row.last {
                        // `border-b` of the group's box.
                        let boxed = div().border_b_1().border_color(line);
                        boxed.child(el).into_any_element()
                    } else {
                        el
                    }
                });
        div()
            .debug_selector(|| "changes-list".into())
            .map(text_px(12., 16.))
            .child(header)
            .child(list)
            .into_any_element()
    }

    fn group_row(
        &self,
        p: &GitPage,
        key: GroupKey,
        title: &'static str,
        count: usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = p.collapsed_groups.contains(&key);
        let (muted, panel_2) = (h(c.muted), h(c.panel_2));
        let fg80 = a(c.foreground, 80.);
        // The group's `<button>`: named by its text (the title, then
        // the count), with no `aria-expanded` (ChangesList.tsx:674-685).
        hit(format!("changes-group-{}", key.as_str()))
            .pressable(Role::Button, format!("{title} {count}"), c.accent)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(m) = this.mounted.as_mut() {
                    m.page.toggle_group(key);
                    cx.notify();
                }
            }))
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
            .child(div().ml(px(4.)).text_color(muted).child(count.to_string()))
            .a11y()
            .into_any_element()
    }

    fn view_options(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let open = self.view_options_open;
        let (panel_2, fg, muted) = (h(c.panel_2), h(c.foreground), h(c.muted));
        // ChangesList.tsx:571-577: `aria-label`, `aria-expanded`.
        let button = hit("changes-view-options")
            .pressable(Role::Button, "View options", c.accent)
            .disclosure(open)
            .on_click(cx.listener(|this, _, _, cx| {
                this.view_options_open = !this.view_options_open;
                cx.notify();
            }))
            .flex()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(4.))
            .when(open, |d| d.bg(panel_2))
            .hover(move |d| d.bg(panel_2).text_color(fg))
            .tooltip(tooltip("View options".into()))
            .child(icon("Eye", 12., if open { fg } else { muted }))
            .a11y();
        let by_dir = self.group_by_directory;
        div()
            .relative()
            .child(button)
            .when(open, |d| {
                d.child(
                    deferred(
                        // `role="menu" aria-label="View options"`
                        // (ChangesList.tsx:587-590).
                        div()
                            .id("changes-view-options-menu")
                            .role(Role::Menu)
                            .aria_label("View options")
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
                                // `role="menuitemcheckbox" aria-checked`
                                // (ChangesList.tsx:593-609).
                                hit("changes-group-by-directory")
                                    .pressable(Role::MenuItemCheckBox, "Directory", c.accent)
                                    .toggle(by_dir)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.view_options_open = false;
                                        if let Some(m) = this.mounted.as_mut() {
                                            m.page.group_by_directory = !by_dir;
                                        }
                                        this.persist(cx);
                                        cx.notify();
                                    }))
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
                                    .a11y(),
                            )
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.view_options_open = false;
                                cx.notify();
                            }))
                            .a11y(),
                    )
                    .with_priority(1),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn dir_row(
        &self,
        p: &GitPage,
        (name, path): (&str, &str),
        files: &Rc<Vec<String>>,
        state: Option<bool>,
        mode: DiffMode,
        depth: usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = changes::dir_key(mode, path);
        let collapsed = p.collapsed_dirs.contains(&key);
        let (panel_2, muted) = (h(c.panel_2), h(c.muted));
        let paths = files.clone();
        let next = state != Some(true);
        let k1 = key;
        // The folder's row is one click target here (the TS has the chevron
        // and the name as two buttons that both toggle it): it takes the
        // chevron's `aria-label` and `aria-expanded` and the name button's
        // `title` (ChangesList.tsx:748-775).
        hit(format!("changes-dir-{}-{}", mode.as_str(), path))
            .pressable(
                Role::Button,
                format!("{} {}", if collapsed { "Expand" } else { "Collapse" }, path),
                c.accent,
            )
            .disclosure(!collapsed)
            .aria_description(path.to_owned())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(m) = this.mounted.as_mut() {
                    m.page.toggle_dir_collapsed(&k1);
                    cx.notify();
                }
            }))
            .flex()
            .items_center()
            .gap(px(6.))
            .py(px(2.))
            .pr(px(12.))
            .pl(px(ROW_INSET_PX + depth as f32 * INDENT_STEP_PX))
            .hover(move |d| d.bg(panel_2))
            .tooltip(tooltip(path.to_owned()))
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
                // ChangesList.tsx:757-769: `aria-label`, indeterminate.
                checkbox(
                    format!("changes-dir-check-{}-{}", mode.as_str(), path),
                    state,
                    true,
                    c,
                )
                .pressable(
                    Role::CheckBox,
                    format!("Include all files in {} in commit", path),
                    c.accent,
                )
                .toggle(checked(state))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(m) = this.mounted.as_mut() {
                        m.page.toggle_dir(&paths, next);
                        cx.notify();
                    }
                }))
                .a11y(),
            )
            .child(icon("Folder", 12., muted))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .child(name.to_owned()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .child(files.len().to_string()),
            )
            .a11y()
            .into_any_element()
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
        // A row's action hides until the row is hovered or selected; it
        // also shows while the keyboard focuses it.
        let shown = shown_ring(c);
        let hover_action = |id: String, name: String, enabled: bool| {
            hit(id)
                .pressable_or_disabled(!enabled, Role::Button, name, c.accent)
                .when(enabled, |d| d.focus_visible(shown.clone()))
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
        let is_checked = p.checked.contains(&f.path);
        let selection = DiffSelection::new(&f.path, mode);
        let (s1, s2, s3, s4) = (
            selection.clone(),
            selection.clone(),
            selection.clone(),
            selection.clone(),
        );
        let shown_path = changes::display_path(f, mode, grouped);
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
                .child(shown_path.clone()),
        );
        if p.just_copied(&f.path) {
            // ChangesList.tsx:908-915.
            let selector = format!("change-copied-{}-{}", mode.as_str(), f.path);
            label = label.child(
                div()
                    .id(ElementId::Name(selector.clone().into()))
                    .debug_selector(sel(selector))
                    .flex_none()
                    .rounded(px(4.))
                    .bg(a(step("emerald-500"), 15.))
                    .px(px(4.))
                    .py(px(1.))
                    .map(text_px(10., 12.))
                    .text_color(h(step("emerald-300")))
                    .child("COPIED")
                    .a11y_message(Message::Status, Live::Polite, "Copied"),
            );
        }
        // A change is an option of the list (U22k): named by the path it
        // shows, described by its `title` (ChangesList.tsx:865-886, a
        // `<button>` there), `selected` when it is the open one. The arrows
        // walk the rows, so a row is no Tab stop; its checkbox and its
        // actions are.
        div()
            .id(ElementId::Name(
                format!("change-row-{}-{}", mode.as_str(), f.path).into(),
            ))
            .pressable(Role::ListBoxOption, shown_path, c.accent)
            .held_in_list(cx)
            .aria_selected(is_sel)
            .aria_description(changes::row_title(f, mode, true))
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
                // ChangesList.tsx:857-863: `aria-label`.
                checkbox(
                    format!("change-check-{}-{}", mode.as_str(), f.path),
                    Some(is_checked),
                    true,
                    c,
                )
                .pressable(
                    Role::CheckBox,
                    format!("Include {} in commit", f.path),
                    c.accent,
                )
                .toggle(is_checked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(m) = this.mounted.as_mut() {
                        m.page.toggle_check(&check_path, !is_checked);
                        cx.notify();
                    }
                }))
                .a11y(),
            )
            .child(label)
            .child(
                // ChangesList.tsx:918-926: `aria-label`, `title`.
                hover_action(
                    format!("changes-open-window-{}-{}", mode.as_str(), f.path),
                    format!("Open {} in new window", f.path),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_file_window(s1.clone(), cx);
                }))
                .aria_description("Open in new window")
                .hover(move |d| d.bg(panel).text_color(fg))
                .tooltip(tooltip("Open in new window".into()))
                .child(icon("ExternalLink", 12., muted)),
            )
            .when(!untracked_row, |d| {
                let path = path.clone();
                let amber = a(step("amber-500"), 15.);
                d.child(
                    // ChangesList.tsx:933-941: `aria-label` (its `title`).
                    hover_action(
                        format!("changes-revert-{}-{}", mode.as_str(), f.path),
                        "Revert change (restore to HEAD)".into(),
                        !deleting,
                    )
                    .when(!deleting, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let path = path.clone();
                            this.act(|p| p.revert_row(&path), cx);
                        }))
                    })
                    .when(!deleting, |d| d.hover(move |d| d.bg(amber)))
                    .tooltip(tooltip("Revert change (restore to HEAD)".into()))
                    .child(icon("Undo2", 12., muted))
                    .a11y_disabled(deleting),
                )
            })
            .child({
                let path = path.clone();
                let red = a(step("red-500"), 15.);
                // ChangesList.tsx:951-964: `aria-label`, and the `title`
                // where it says more.
                hover_action(
                    format!("changes-delete-{}-{}", mode.as_str(), f.path),
                    if untracked_row {
                        "Delete file from disk"
                    } else {
                        "Delete file (git rm)"
                    }
                    .into(),
                    !deleting,
                )
                .when(!deleting, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let path = path.clone();
                        this.act(|p| p.remove_single(&path), cx);
                    }))
                })
                .when(!untracked_row, |d| {
                    d.aria_description("Delete file (git rm — stages deletion)")
                })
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
                .a11y_disabled(deleting)
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, window, cx| {
                    this.open_row_menu(s3.clone(), ev.position, window, cx);
                }),
            )
            .on_show_menu({
                let view = cx.entity();
                move |at, window, cx| {
                    view.update(cx, |this, cx| {
                        this.open_row_menu(s4.clone(), at, window, cx);
                    });
                }
            })
            .a11y()
            .into_any_element()
    }

    fn open_row_menu(
        &mut self,
        s: DiffSelection,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let (x, y) = (
            f64::from(f32::from(position.x)),
            f64::from(f32::from(position.y)),
        );
        let (vw, vh) = (
            f64::from(f32::from(vp.width)),
            f64::from(f32::from(vp.height)),
        );
        self.act(
            |p| {
                let out = p.select_change(Some(s.clone()));
                if p.question.is_none() {
                    p.open_menu(&s.path, s.mode, x, y, vw, vh);
                }
                out
            },
            cx,
        );
        self.menu_focused = false;
        cx.emit(GitEvent::ContextMenu {
            path: s.path,
            mode: s.mode,
            position,
        });
    }

    fn commit_box(&self, p: &GitPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let cb = &p.commit_box;
        let n = p.checked.len();
        let busy = p.busy == Some(page::Busy::Commit);
        let can_commit = cb.can_commit(busy, n);
        let can_generate = cb.can_generate(busy, n);
        let combo_enabled = cb.combo_enabled(busy, n);
        let spin = motion::spinners(p);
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
        let drawn = self.commit_area.clone();
        let area = tab_leaves(div())
            .key_context(COMMIT_CONTEXT)
            .debug_selector(|| "commit-message".into())
            .border_y_1()
            .border_color(h(c.border))
            .bg(h(c.background))
            .font_family(fonts::MONO)
            .when(cb.generating, |d| d.opacity(0.6))
            .when_some(self.message.as_ref(), |d, m| {
                d.child(
                    // `aria-label="Commit message"` (CommitBox.tsx:376).
                    Textarea::new(m)
                        .aria_label("Commit message")
                        .appearance(false)
                        .disabled(cb.generating)
                        .text_size(px(12.))
                        .px(px(12.))
                        .py(px(8.))
                        // `style={{ height }}` on the border box
                        // (CommitBox.tsx:384): the border is this wrapper's.
                        .when_some(p.commit_box_height, |t, height| t.h(px(height as f32 - 2.))),
                )
            })
            .child(
                // The drawn height, for a drag that starts before the box
                // has one (`ta.getBoundingClientRect().height`): an absolute
                // child fills its parent's box inside the border, so the
                // border box is 2 px taller.
                canvas(
                    move |b, _, _| drawn.set(f32::from(b.size.height) + 2.),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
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
        // Named by its text, described by its `title`
        // (CommitBox.tsx:413-430).
        // CommitBox.tsx inherits Tailwind's 1.5 line height. Both button
        // rows contribute to the footer height at the default panel width.
        let generate = hit("commit-generate")
            .pressable_or_disabled(!can_generate, Role::Button, cb.generate_label(), c.accent)
            .aria_description(CommitBox::generate_title(n))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel_2))
            .px(px(10.))
            .py(px(4.))
            .map(text_px(11., 16.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .when(!can_generate, |d| d.opacity(0.4))
            .when(can_generate, |d| {
                d.hover(move |d| d.bg(panel))
                    .on_click(cx.listener(|this, _, _, cx| this.act(GitPage::generate, cx)))
            })
            .tooltip(tooltip(CommitBox::generate_title(n).into()))
            .child(pulsing_when(
                spin.generating,
                "Sparkles",
                12.,
                fg,
                "commit-generate-pulse",
            ))
            .child(cb.generate_label())
            .a11y_disabled(!can_generate);
        // Named by its text; no `title` (CommitBox.tsx:433-444).
        let commit = hit("commit-button")
            .pressable_or_disabled(
                !can_commit,
                Role::Button,
                CommitBox::commit_label(busy),
                c.accent,
            )
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .bg(h(c.accent))
            .px(px(12.))
            .py(px(4.))
            .map(text_px(11., 16.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(white)
            .when(!can_commit, |d| d.opacity(0.4))
            .when(can_commit, |d| {
                d.hover(|d| d.opacity(0.9))
                    .on_click(cx.listener(|this, _, _, cx| this.act(GitPage::submit, cx)))
            })
            .child(icon("GitCommit", 12., white))
            .child(CommitBox::commit_label(busy))
            .a11y_disabled(!can_commit);
        let in_flight = cb.combo_step.is_some();
        let combo_bg = if cb.cancelling {
            h(c.panel_2)
        } else if in_flight {
            h(step("red-600"))
        } else {
            h(c.accent)
        };
        let combo_fg = if cb.cancelling { muted } else { white };
        // Named by its text, described by its `title`
        // (CommitBox.tsx:453-475).
        let combo = hit("commit-and-push-button")
            .pressable_or_disabled(!combo_enabled, Role::Button, cb.combo_label(), c.accent)
            .aria_description(cb.combo_title(n))
            .flex()
            .items_center()
            .gap(px(6.))
            .whitespace_nowrap()
            .rounded(px(6.))
            .bg(combo_bg)
            .px(px(10.))
            .py(px(4.))
            .map(text_px(11., 16.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(combo_fg)
            .when(!combo_enabled, |d| d.opacity(0.4))
            .when(combo_enabled, |d| {
                d.hover(|d| d.opacity(0.9))
                    .on_click(cx.listener(|this, _, _, cx| this.act(GitPage::combo, cx)))
            })
            .tooltip(tooltip(cb.combo_title(n)))
            .map(|d| {
                if spin.cancelling {
                    d.child(spinning_icon(
                        "Loader2",
                        12.,
                        combo_fg,
                        "commit-and-push-spinner",
                    ))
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
            .child(cb.combo_label())
            .a11y_disabled(!combo_enabled);
        div()
            .debug_selector(|| "commit-box".into())
            .flex()
            .flex_none()
            .flex_col()
            .border_t_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .child(self.row_strip("commit-box-resizer", Strip::CommitBox, c, cx))
            .child(header)
            .child(area)
            .children(error)
            .child(
                div()
                    .debug_selector(|| "commit-footer".into())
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
                            .map(text_px(10., 15.))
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
        let toggle_inner = inner_radius(px(4.), px(1.));
        let mode_tab = |m: DiffMode, cx: &mut Context<Self>| {
            let on = selected.mode == m;
            // `role="tab" aria-selected` (GitFileView.tsx:141-167).
            hit(format!("diff-mode-{}", m.as_str()))
                .pressable(Role::Tab, m.label(), c.accent)
                .aria_selected(on)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.act(|p| p.set_diff_mode(m), cx);
                }))
                .px(px(8.))
                .py(px(2.))
                .when(m == DiffMode::Staged, |d| d.rounded_l(toggle_inner))
                .when(m == DiffMode::Worktree, |d| {
                    d.rounded_r(toggle_inner)
                        .border_l_1()
                        .border_color(h(c.border))
                })
                .when(on, |d| d.bg(accent20).text_color(fg))
                .when(!on, |d| d.text_color(muted).hover(move |d| d.bg(panel_2)))
                .child(m.label())
                .a11y()
        };
        let mode = if p.needs_mode_toggle() {
            // `role="tablist" aria-label="Diff view"` (GitFileView.tsx:135-138).
            div()
                .id("diff-mode-toggle")
                .role(Role::TabList)
                .aria_label("Diff view")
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
                .a11y()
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
        // `role="tab" aria-selected`, named by its text and described by
        // its `title` (GitFileView.tsx:188-222).
        let layout_tab = |id: &'static str,
                          label: &'static str,
                          title: &'static str,
                          on: bool,
                          enabled: bool,
                          to_split: bool,
                          cx: &mut Context<Self>| {
            hit(id)
                .pressable_or_disabled(!enabled, Role::Tab, label, c.accent)
                .aria_selected(on)
                .aria_description(title)
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.act(|p| p.set_split_mode(to_split), cx);
                    }))
                })
                .tooltip(tooltip(title.into()))
                .px(px(8.))
                .py(px(2.))
                .when(!to_split, |d| d.rounded_l(toggle_inner))
                .when(to_split, |d| d.rounded_r(toggle_inner))
                .when(on, |d| d.bg(accent20).text_color(fg))
                .when(!on, |d| d.text_color(muted))
                .when(!on && enabled, |d| d.hover(move |d| d.bg(panel_2)))
                .when(!enabled, |d| d.opacity(0.4))
                .child(label)
        };
        let split_title = if untracked {
            "Untracked files have no old version to compare"
        } else {
            "Side-by-side — old left, current right"
        };
        // `role="tablist" aria-label="Right-pane layout"`
        // (GitFileView.tsx:182-185).
        let layout = div()
            .id("diff-layout-toggle")
            .role(Role::TabList)
            .aria_label("Right-pane layout")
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
            .child(layout_tab(
                "diff-layout-unified",
                "Unified",
                "Unified — single editable panel with diff highlights",
                !split,
                true,
                false,
                cx,
            ))
            .child(
                layout_tab(
                    "diff-layout-split",
                    "Split",
                    split_title,
                    split,
                    !untracked,
                    true,
                    cx,
                )
                .border_l_1()
                .border_color(h(c.border))
                .a11y_disabled(untracked),
            )
            .a11y();
        let in_window = self.file_view;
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
                    // page.tsx:1890-1895: `aria-label` (its `title`).
                    hit("diff-open-window")
                        .pressable(Role::Button, "Open in new window", c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_file_window(s.clone(), cx);
                        }))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(20.))
                        .rounded(px(4.))
                        .hover(move |d| d.bg(panel_2).text_color(fg))
                        .tooltip(tooltip("Open in new window".into()))
                        .child(icon("ExternalLink", 12., muted))
                        .a11y(),
                )
            });
        if p.can_edit() || p.editor_left() {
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
        let binary = d.payload.as_ref().is_some_and(|p| p.binary);
        let lines = d.parsed.as_ref().map_or(&[][..], |p| &p.lines);
        let body = match diff_rows_view(lines, binary, d.loading, d.error.as_deref()) {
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
                .child(e.to_owned())
                .into_any_element(),
            DiffView::Rows(lines) => {
                let page = page_diff_rows(lines, d.row_limit);
                let table = DiffRows {
                    diff: d.parsed.clone().unwrap_or_default(),
                    shown: page.shown.len(),
                    theme: c.theme,
                }
                .into_any_element();
                if page.hidden == 0 {
                    table
                } else {
                    let total = page.total;
                    let footer = diff_footer(
                        &page,
                        c,
                        cx.listener(|this, _, _, cx| {
                            this.act(
                                |p| {
                                    p.diff_show_more();
                                    Vec::new()
                                },
                                cx,
                            );
                        }),
                        cx.listener(move |this, _, _, cx| {
                            this.act(
                                |p| {
                                    p.diff_show_all(total);
                                    Vec::new()
                                },
                                cx,
                            );
                        }),
                    );
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .child(table)
                        .child(footer)
                        .into_any_element()
                }
            }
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

    /// An answer to `shown`, the question a dialog drew: nothing once that
    /// one is answered or its page is gone.
    fn answer_shown(&mut self, shown: Option<(u64, u64)>, yes: bool, cx: &mut Context<Self>) {
        let (Some(m), Some((generation, id))) = (self.mounted.as_ref(), shown) else {
            return;
        };
        if m.generation != generation {
            return;
        }
        self.act(|p| p.answer_to(id, yes), cx);
    }

    /// The open `confirm()` / `prompt()` (`claudius-dialog`).
    fn dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        let shown = self.shown_question;
        Some(d.render(
            self.theme,
            cx,
            move |this: &mut Self, answer, _, cx| match answer {
                Answer::Prompt(text) => {
                    this.act(|p| p.answer_branch_prompt(text.as_deref()), cx);
                }
                answer => this.answer_shown(shown, answer.ok(), cx),
            },
        ))
    }
}

/// The page's pending `prompt()` (the main page only: the pop-out window
/// draws no switcher) or `confirm()`, as the shared dialog.
fn dialog_spec(p: &GitPage) -> Option<Spec> {
    if p.window.is_none()
        && let Some(prompt) = &p.branches.prompt
    {
        return Some(Spec::prompt(
            prompt.label(),
            prompt.default_value(),
            Ids::page("git", "prompt"),
        ));
    }
    let q = p.question.as_ref()?;
    Some(Spec::confirm(
        q.message.clone(),
        Ids::page("git", "question"),
    ))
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

/// A long diff's footer (`diff-truncated`, DiffViewer.tsx:117-152).
fn diff_footer(
    page: &DiffPage<'_>,
    c: &Colors,
    more: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    fn button(
        id: &'static str,
        label: String,
        c: &Colors,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let (border, fg, panel_2) = (h(c.border), h(c.foreground), h(c.panel_2));
        hit(id)
            .pressable(Role::Button, label.clone(), c.accent)
            .rounded(px(4.))
            .border_1()
            .border_color(border)
            .px(px(8.))
            .py(px(2.))
            .text_color(fg)
            .hover(move |s| s.bg(panel_2))
            .child(label)
            .on_click(click)
            .a11y()
    }
    let border = h(c.border);
    div()
        .debug_selector(|| "diff-truncated".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .border_t_1()
        .border_color(border)
        .bg(h(c.panel))
        .px(px(12.))
        .py(px(8.))
        .map(text_px(11., 14.))
        .text_color(h(c.muted))
        .child(page.summary_text())
        .when(page.show_more, |d| {
            d.child(button("diff-show-more", page.show_more_label(), c, more))
        })
        .child(button("diff-show-all", page.show_all_label(), c, all))
}

/// `<DiffViewer diff={diff} binary={binary} />` with no loading or error
/// (the `/diff` overlay's, U10b1): the binary notice, "No textual
/// changes.", or the table, its first 2,000 rows until the footer asks for
/// more. Draw it under an id of its file, so another one starts over.
pub fn diff_viewer(diff: impl Into<SharedString>, binary: bool, theme: ThemeName) -> AnyElement {
    DiffViewer {
        diff: diff.into(),
        binary,
        theme,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct DiffViewer {
    diff: SharedString,
    binary: bool,
    theme: ThemeName,
}

impl RenderOnce for DiffViewer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = Colors::of(self.theme);
        if self.binary {
            return centered("diff-binary", "Binary file — diff not shown.", &c);
        }
        // Parsed once for as long as the same diff is drawn.
        let kept = window.use_keyed_state("diff-viewer", cx, |_, _| {
            let parsed = Arc::new(ParsedDiff::new(&self.diff));
            (self.diff.clone(), parsed, DIFF_ROW_PAGE)
        });
        let (diff, limit) = kept.update(cx, |kept, _| {
            if kept.0 != self.diff {
                kept.1 = Arc::new(ParsedDiff::new(&self.diff));
                kept.0 = self.diff.clone();
            }
            (kept.1.clone(), kept.2)
        });
        if diff.lines.is_empty() {
            return centered("diff-empty", "No textual changes.", &c);
        }
        let page = page_diff_rows(&diff.lines, limit);
        let table = DiffRows {
            shown: page.shown.len(),
            diff: diff.clone(),
            theme: self.theme,
        };
        if page.hidden == 0 {
            return table.into_any_element();
        }
        let set = |limit: usize| {
            let kept = kept.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                kept.update(cx, |kept, cx| {
                    kept.2 = limit;
                    cx.notify();
                });
            }
        };
        let footer = diff_footer(&page, &c, set(limit + DIFF_ROW_PAGE), set(page.total));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(table)
            .child(footer)
            .into_any_element()
    }
}

/// `rowClass` (DiffViewer.tsx:116) in `theme`: a row's background (not yet
/// laid over the viewer's `--background`) and its text color; `None` is no
/// class, so the page shows through and the text inherits.
///
/// The `+` and `-` rows are `bg-emerald-500/10 text-emerald-100
/// light-theme:text-emerald-800` and `bg-red-500/10 text-red-100
/// light-theme:text-red-800`: the pale step on the dark themes, the 800
/// step on the three light ones (U12j1; `tests/u12j_diff_colors.rs` holds
/// the numbers).
pub fn diff_row_colors(line: &Line, theme: ThemeName) -> (Option<Rgba>, Option<Rgba>) {
    row_colors(line, &Colors::of(theme))
}

fn row_colors(line: &Line, c: &Colors) -> (Option<Rgba>, Option<Rgba>) {
    match line {
        Line::Add { .. } => (
            Some(color::with_opacity(step("emerald-500"), 10.)),
            Some(step(c.theme.light_theme("emerald-100", "emerald-800"))),
        ),
        Line::Del { .. } => (
            Some(color::with_opacity(step("red-500"), 10.)),
            Some(step(c.theme.light_theme("red-100", "red-800"))),
        ),
        Line::Hunk { .. } => (Some(color::with_opacity(c.panel_2, 60.)), Some(c.muted)),
        Line::Meta { .. } => (None, Some(c.muted)),
        Line::Ctx { .. } => (None, None),
    }
}

/// The `DiffViewer` table (DiffViewer.tsx:96): its first `shown` lines, of
/// which a long diff builds those near the view (GF941).
#[derive(IntoElement)]
struct DiffRows {
    diff: Arc<ParsedDiff>,
    shown: usize,
    theme: ThemeName,
}

/// What a [`DiffRows`] keeps while it draws the same lines.
struct DiffTable {
    diff: Arc<ParsedDiff>,
    shown: usize,
    rows: Rc<Rows>,
    /// The gutters' widths.
    left: Pixels,
    right: Pixels,
}

impl DiffTable {
    fn new(diff: Arc<ParsedDiff>, shown: usize) -> Self {
        let lines = &diff.lines[..shown];
        let width = |n: Option<usize>| px(16. + 7. * n.unwrap_or(1).max(1) as f32);
        let left = width(lines.iter().map(|l| l.gutter_left().len()).max());
        let right = width(lines.iter().map(|l| l.gutter_right().len()).max());
        // In a mono font the line of most columns is the widest.
        let columns = |l: &Line| {
            l.text().chars().fold(0, |at, ch| match ch {
                // `tab-size: 8`.
                '\t' => (at / 8 + 1) * 8,
                ch if ch.is_ascii() => at + 1,
                _ => at + 2,
            })
        };
        let widest = (0..shown).max_by_key(|i| columns(&lines[*i])).unwrap_or(0);
        let rows = Rows::new(lines.iter().map(|_| (SharedString::default(), px(20.))));
        DiffTable {
            rows: Rc::new(rows.always(widest)),
            diff,
            shown,
            left,
            right,
        }
    }
}

fn diff_row(i: usize, l: &Line, (left_w, right_w): (Pixels, Pixels), c: &Colors) -> AnyElement {
    let muted = h(c.muted);
    let gutter_border = a(c.border, 40.);
    let (bg, fg) = row_colors(l, c);
    let (bg, fg) = (bg.map(h), fg.map(h));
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
            // U12i: `whitespace-pre`, the row's only selectable cell
            // (the gutters and the prefix are `select-none`,
            // DiffViewer.tsx:100-106). U36c2q: its tabs at Chromium's
            // stops (`tab-size: 8`, from the cell's start), the line
            // kept whole by the `nowrap`.
            div()
                .debug_selector(sel(format!("diff-text-{i}")))
                .flex_none()
                .px(px(8.))
                .whitespace_nowrap()
                .child(
                    SelectableTabText::new(
                        ElementId::Name(format!("diff-text-{i}").into()),
                        l.text().to_owned(),
                    )
                    .document_order(DIFF_ORDER + i as u64),
                ),
        )
        .into_any_element()
}

impl RenderOnce for DiffRows {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = Colors::of(self.theme);
        let scroll = scroll::area_handle("diff-rows-scroll", window, cx);
        let list = window.use_keyed_state("diff-rows-list", cx, |_, _| LongList::default());
        let list = list.read(cx).clone();
        let table = window.use_keyed_state("diff-rows-table", cx, |_, _| {
            Rc::new(DiffTable::new(self.diff.clone(), self.shown))
        });
        let table = table.update(cx, |t, _| {
            if !Arc::ptr_eq(&t.diff, &self.diff) || t.shown != self.shown {
                *t = Rc::new(DiffTable::new(self.diff.clone(), self.shown));
            }
            t.clone()
        });
        let widths = (table.left, table.right);
        let rows = list.draw_texts(&table.rows, &scroll, window, cx, |i| {
            diff_row(i, &self.diff.lines[i], widths, &c)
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
            // As wide as its widest row, which the others fill.
            .flex()
            .flex_col()
            .items_start()
            .child(div().flex_none().min_w_full().child(rows))
            .scroll_focus_into_view(&scroll)
            .keyboard_scroll(c.accent)
    }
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
    // `<a href>`: named by its text, described by its `title`
    // (page.tsx:1636-1662). Without a URL the anchor is no link.
    let mut name = pr_badge::pr_badge_label(badge);
    if badge.state == "draft" {
        name.push_str(" draft");
    }
    if let Some(m) = pr_badge::pr_checks_mark(badge) {
        name.push(' ');
        name.push_str(m);
    }
    let title = pr_badge::pr_badge_title(badge);
    hit("pr-badge")
        .when_some(href, |d, url| {
            d.pressable(Role::Link, name, c.accent)
                .aria_description(title)
                .on_click(cx.listener(move |_, _, _, cx| {
                    // The forge's PR URL: where Settings > Link target says,
                    // and only an http(s) one (U18c4).
                    claudius_context_menu::click_link(&url, cx);
                }))
        })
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
        .a11y()
        .into_any_element()
}

/// What the app shows over a file window, as over its own windows (the quit
/// warning, GF538).
#[derive(Clone, Copy)]
pub struct WindowNotice(pub fn(ThemeName, &App) -> Option<AnyElement>);

impl gpui_kit::Global for WindowNotice {}

impl Render for GitScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_window_parts(window, cx);
        self.ensure_u12b_parts(window, cx);
        self.sync_inputs(window, cx);
        self.sync_u12b(window, cx);
        if self.page().is_some_and(|p| p.branches.open) {
            self.branch_scroll = scroll::area_handle("branch-switcher-scroll", window, cx);
        }
        let spec = self.mounted.as_ref().and_then(|m| dialog_spec(&m.page));
        claudius_dialog::sync(&mut self.dialog, spec, window, cx);
        // None behind a prompt, which is what the dialog shows then.
        self.shown_question = self
            .mounted
            .as_ref()
            .filter(|m| m.page.branches.prompt.is_none())
            .and_then(|m| Some((m.generation, m.page.question.as_ref()?.id)));
        let c = Colors::of(self.theme);
        let focus = self.focus.clone().expect("made above");
        if std::mem::take(&mut self.focus_arrival) {
            window.focus(&focus, cx);
        }
        let root = claudius_dialog::follow_keys(div(), window, cx)
            .id("git-screen")
            .debug_selector(|| "git-screen".into())
            // The pop-out window has none of the page's keys
            // (GitFileWindow.tsx mounts no key handler).
            .key_context(if self.file_view {
                WINDOW_CONTEXT
            } else {
                CONTEXT
            })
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
            // U12g: a held handle follows the pointer anywhere in the window
            // and ends wherever its last button comes up (`setPointerCapture`,
            // U12g2).
            .child(Self::strip_listeners(cx))
            .children(self.strip_shield(window, cx))
            .on_action(Self::page_key(cx, |this, _: &SelectNext, cx| {
                this.act(|p| p.step(true), cx);
                this.reveal_selected();
            }))
            .on_action(Self::page_key(cx, |this, _: &SelectPrev, cx| {
                this.act(|p| p.step(false), cx);
                this.reveal_selected();
            }))
            .on_action(Self::file_key(cx, |this, _: &DeleteSelected, cx| {
                this.act(GitPage::delete_key, cx);
            }))
            .on_action(Self::file_key(cx, |this, _: &JumpToSource, cx| {
                this.act(GitPage::jump_key, cx);
            }))
            .on_action(Self::file_key(cx, |this, _: &RollbackSelected, cx| {
                this.act(GitPage::rollback_key, cx);
            }))
            .on_action(cx.listener(|this, _: &CopySelectedPath, window, cx| {
                // Selected text is copied instead, by who has it.
                let text = TextSelection::selected_text(window, cx);
                if !text.trim().is_empty()
                    || !this.keys_free(window, cx)
                    || this.page().is_none_or(|p| p.selected.is_none())
                {
                    cx.propagate();
                    return;
                }
                this.act(GitPage::copy_key, cx);
            }))
            .on_show_menu({
                let view = cx.entity();
                move |at, window, cx| {
                    if claudius_context_menu::show_input_menu(at, window, cx) {
                        return;
                    }
                    view.update(cx, |this, cx| {
                        if this.keys_free(window, cx)
                            && let Some(s) = this.page().and_then(|p| p.selected.clone())
                        {
                            this.open_row_menu(s, at, window, cx);
                        }
                    });
                }
            })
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
                let asked = this
                    .page()
                    .is_some_and(|p| p.question.is_some() && p.branches.prompt.is_none());
                if asked {
                    this.answer_shown(this.shown_question, false, cx);
                } else if let Some(m) = this.mounted.as_mut()
                    && (m.page.branches.open || m.page.branches.prompt.is_some())
                {
                    m.page.branches.escape();
                }
                if this.mounted.is_some() {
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
            let dialog = self.dialog(cx);
            let notice = cx.try_global::<WindowNotice>().copied();
            let notice = notice.and_then(|WindowNotice(el)| el(self.theme, cx));
            return root.child(body).children(dialog).children(notice);
        }
        let header = self.header(p, &c, cx);
        let banner = self.banner(p, &c, cx);
        let operation = self.operation_bar(p, &c, cx);
        let signing = self.signing_bar(p, &c, cx);
        let changes = self.changes(p, &c, window, cx);
        let commit = self.commit_box(p, &c, cx);
        let diff = self.diff_pane(p, &c, cx);
        let dialog = self.dialog(cx);
        let console = self.console_panel(p, &c, cx);
        let menu = self.context_menu(p, &c, window, cx);
        let panel_width = p.panel_width as f32;
        let seam = self.panel_seam(panel_width, &c, cx);
        root.child(header)
            .children(banner)
            .children(operation)
            .children(signing)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        // `style={{ width: panelWidth }}` (page.tsx:1806).
                        div()
                            .debug_selector(|| "git-changes-panel".into())
                            .flex()
                            .flex_none()
                            .flex_col()
                            .w(px(panel_width))
                            .h_full()
                            .min_h_0()
                            .border_r_1()
                            .border_color(h(c.border))
                            .child(
                                // The status is read again every 4 s, and a
                                // row's revert asks nothing: the rows stay
                                // where they are, under the error line too
                                // (GF633).
                                div()
                                    .id("changes-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .scroll_focus_into_view(&self.changes_scroll)
                                    .hold_in_window()
                                    .child(changes),
                            )
                            .child(commit),
                    )
                    // The seam's `w-1` in the row (page.tsx:1870).
                    .child(div().flex_none().w(px(4.)))
                    .child(
                        div()
                            .debug_selector(|| "git-diff-pane".into())
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(diff),
                    )
                    .child(seam),
            )
            .child(console)
            .children(dialog)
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
    if lines.is_empty() {
        return Vec::new();
    }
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
        // `placeholder:text-[var(--muted)]/60` (GitConsole.tsx:438, U43a2).
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(git_console::PROMPT_PLACEHOLDER)
                .placeholder_color(claudius_gpui_theme::placeholder_muted(60.))
                // `spellCheck={false}` (GitConsole.tsx:434).
                .spellcheck(false)
        });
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
                // A new page's prompt is set even when equal: that drops
                // the last page's undo history.
                let new_page = self.console_shown.replace(rev).is_none();
                if new_page || input.read(cx).value().as_ref() != text {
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
        if self.console_scrolled != Some(console) {
            self.console_scrolled = Some(console);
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
        let parsed = m.page.diff.parsed.as_ref();
        let map = file_editor::LineMap::of(
            parsed.map_or(&[], |d| &d.lines),
            file_editor::count_lines(&left.text_for),
            right.state.read(cx).text().lines_len() as f64,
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
        let diff = p.diff.parsed.as_ref();
        let Some(e) = p
            .editor
            .as_ref()
            .filter(|e| !e.loading && e.binary_size.is_none())
        else {
            self.editor_view = None;
            self.old_view = None;
            return;
        };
        let (path, rev, dirty) = (e.path.as_str(), e.revision, e.dirty());
        let mode = p.selected.as_ref().map_or(DiffMode::Worktree, |s| s.mode);
        let split = shows_split(p.split_mode, mode);
        // ── the editable side
        let remake = self.editor_view.as_ref().is_none_or(|v| v.path != path);
        if remake {
            self.editor_view = Some(Self::code_view(path, rev, &e.draft, window, cx, true));
        } else if let Some(v) = self.editor_view.as_mut()
            && v.shown != rev
        {
            v.shown = rev;
            v.marks_for = None;
            v.state
                .update(cx, |s, cx| s.set_value(e.draft.clone(), window, cx));
        }
        if let Some(v) = self.editor_view.as_mut()
            && !v.marks_for.as_ref().is_some_and(|m| m.is(diff, dirty))
        {
            let text = v.state.read(cx).value();
            let added = diff.map_or(&[][..], |d| &d.added);
            let fill = a(step("emerald-500"), 15.);
            let mark = a(step("emerald-500"), 70.);
            let ranges = ranges_of(&text, added);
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
            v.markers = added
                .iter()
                .filter_map(|&n| (n >= 1.).then_some(n as usize))
                .collect();
            v.gutter_tooltips.clear();
            let mut tips: Vec<f64> = Vec::new();
            if let Some(diff) = diff.filter(|_| !dirty) {
                for (n, tip) in diff.tooltips().iter().filter(|(n, _)| *n >= 1.) {
                    tips.push(*n);
                    v.gutter_tooltips.insert(*n as usize, tip.clone().into());
                }
            }
            let amber = a(step("amber-400"), 80.);
            v.gutter.set(
                ranges_of(&text, &tips)
                    .into_iter()
                    .map(|r| GutterDecoration::new(r).with_color(amber))
                    .collect(),
                cx,
            );
            v.marks_for = Some(Marks {
                diff: diff.cloned(),
                dirty,
            });
        }
        // ── the old side (Split)
        match (split, e.old_content.as_deref()) {
            (true, Some(old)) => {
                let fresh = self
                    .old_view
                    .as_ref()
                    .is_none_or(|v| v.path != path || v.text_for != old);
                if fresh {
                    self.old_view = Some(Self::code_view(path, 0, old, window, cx, false));
                }
                // The marks follow the diff, which can answer after the old
                // side did.
                if let Some(v) = self.old_view.as_mut()
                    && !v.marks_for.as_ref().is_some_and(|m| m.is(diff, false))
                {
                    let removed = diff.map_or(&[][..], |d| &d.removed);
                    let ranges = ranges_of(old, removed);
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
                    v.markers = removed
                        .iter()
                        .filter_map(|&n| (n >= 1.).then_some(n as usize))
                        .collect();
                    v.gutter_tooltips.clear();
                    v.marks_for = Some(Marks {
                        diff: diff.cloned(),
                        dirty: false,
                    });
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
                // U12h: `code_panel` renders our own line-number gutter with
                // the `↤` mark and "Was here before" hover tooltips.
                .line_number(false)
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
        let obs = cx.observe(&state, |_, _, cx| cx.notify());
        CodeView {
            path: path.into(),
            shown,
            text_for: if editable { String::new() } else { text.into() },
            state,
            stripes,
            ruler,
            gutter,
            marks_for: None,
            markers: Vec::new(),
            gutter_tooltips: HashMap::new(),
            seen_top: 0.,
            echo: 0,
            _sub: sub,
            _obs: obs,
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

    /// The editable side's "Was here before" gutter tooltips, keyed by 1-based
    /// line number (tests).
    pub fn editor_gutter_tooltips(&self) -> Option<&HashMap<usize, SharedString>> {
        self.editor_view.as_ref().map(|v| &v.gutter_tooltips)
    }

    /// The editable side's 1-based minimap marker lines (tests).
    pub fn editor_minimap_markers(&self) -> Option<&[usize]> {
        self.editor_view.as_ref().map(|v| v.markers.as_slice())
    }

    /// The old side's 1-based minimap marker lines (tests).
    pub fn old_minimap_markers(&self) -> Option<&[usize]> {
        self.old_view.as_ref().map(|v| v.markers.as_slice())
    }

    /// The editable side's vertical scroll top in pixels (tests).
    pub fn editor_scroll_top(&self, cx: &App) -> Option<f32> {
        self.editor_view
            .as_ref()
            .map(|v| -f32::from(v.state.read(cx).scroll_offset().y))
    }

    /// Scroll the editable or old editor in response to clicking its minimap
    /// track or one of its markers (FileEditor.tsx:1068-1086).
    fn jump_editor_minimap(
        &mut self,
        editable: bool,
        line: Option<usize>,
        ev: &ClickEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = (if editable {
            self.editor_view.as_ref()
        } else {
            self.old_view.as_ref()
        }) else {
            return;
        };
        let state = v.state.read(cx);
        let line_count = state.text().lines_len();
        let line_h = state.line_height().map(f32::from).unwrap_or(18.);
        let bounds = state.input_bounds();
        let input_py = f32::from(Size::Medium.input_py());
        let track_top = f32::from(bounds.top()) - input_py;
        let track_height = f32::from(bounds.size.height) + input_py * 2.;
        let client_h = f32::from(bounds.size.height);
        let scroll_h = (line_count as f32) * line_h;
        let x = state.scroll_offset().x;
        let next = match (ev, line) {
            (ClickEvent::Keyboard(_), Some(line)) => {
                file_editor::minimap_jump_to_line(line, line_count, scroll_h, client_h)
            }
            _ => file_editor::minimap_jump_scroll_top(
                f32::from(ev.position().y),
                track_top,
                track_height,
                scroll_h,
                client_h,
            ),
        };
        v.state
            .update(cx, |s, cx| s.set_scroll_offset(point(x, px(-next)), cx));
        cx.notify();
    }

    /// The handler of a key of the page's own ([`bind`]'s, Escape apart):
    /// `f` runs only while [`Self::keys_free`]. Every such key goes through
    /// here, so one a text field passes on never acts on the selection.
    fn page_key<A: Action, F: Fn(&mut Self, &A, &mut Context<Self>) + 'static>(
        cx: &Context<Self>,
        f: F,
    ) -> impl Fn(&A, &mut Window, &mut App) + use<A, F> {
        let view = cx.entity().downgrade();
        move |a, window, cx| {
            let _ = view.update(cx, |this, cx| {
                if this.keys_free(window, cx) {
                    f(this, a, cx);
                }
            });
        }
    }

    /// [`Self::page_key`] for the keys that act on the selected file: a
    /// focused checkbox is an `<input>`, which page.tsx's two listeners
    /// leave alone, though ↑/↓ still walk the list from it
    /// (`arrowKeysBelongToTarget`; GF480).
    fn file_key<A: Action, F: Fn(&mut Self, &A, &mut Context<Self>) + 'static>(
        cx: &Context<Self>,
        f: F,
    ) -> impl Fn(&A, &mut Window, &mut App) + use<A, F> {
        let run = Self::page_key(cx, f);
        move |a, window, cx| {
            let stack = window.context_stack();
            if !stack.iter().any(|c| c.contains(CHECKBOX_CONTEXT)) {
                run(a, window, cx);
            }
        }
    }

    /// Whether the page's own keys apply (page.tsx:791-805 and :905-920,
    /// `arrowKeysBelongToTarget` in ChangesList.tsx): the focus is on the
    /// page or on one of its controls (Tab moves it there, U22k), not in a
    /// text field, and no question, prompt, menu or popover is open.
    fn keys_free(&self, window: &Window, cx: &App) -> bool {
        let Some(p) = self.page() else {
            return false;
        };
        let covered = p.question.is_some()
            || p.branches.prompt.is_some()
            || p.branches.open
            || p.menu.is_some()
            || self.view_options_open
            || self.dialog.is_some();
        // Every text field of the toolkit is in this context, a read-only
        // editor's too.
        let typing = || window.context_stack().iter().any(|c| c.contains("Input"));
        let ours = |f: &FocusHandle| f.contains_focused(window, cx);
        !covered && self.focus.as_ref().is_some_and(ours) && !typing()
    }

    /// The screen's own focus, where its keys are heard. None while it isn't
    /// shown.
    pub fn focus_handle(&self) -> Option<FocusHandle> {
        self.mounted.as_ref().and(self.focus.clone())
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
        let diff = p.diff.parsed.as_ref();
        let added = diff.map_or(0, |d| d.added.len());
        let removed = diff.map_or(0, |d| d.removed.len());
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
                d.child(
                    pill(
                        "git-file-editor-written",
                        a(step("emerald-500"), 20.),
                        h(step("emerald-200")),
                        "✓ written".into(),
                    )
                    .id("git-file-editor-written")
                    .a11y_message(Message::Status, Live::Polite, "✓ written"),
                )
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
                        // Named by its text, described by its `title`
                        // (FileEditor.tsx:735-744).
                        header_button("git-file-editor-discard", can_discard, c)
                            .pressable_or_disabled(
                                !can_discard,
                                Role::Button,
                                "Discard edits",
                                c.accent,
                            )
                            .aria_description("Revert in-editor changes (does not touch the file)")
                            .when(can_discard, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.act(GitPage::editor_discard, cx);
                                }))
                            })
                            .tooltip(tooltip(
                                "Revert in-editor changes (does not touch the file)".into(),
                            ))
                            .child(icon("RotateCcw", 12., muted))
                            .child(div().map(text_px(11., 14.)).child("Discard edits"))
                            .a11y_disabled(!can_discard),
                    )
                    .child(
                        // Named by its text, described by its `title`
                        // (FileEditor.tsx:746-759).
                        hit("git-file-editor-save")
                            .pressable_or_disabled(
                                !can_save,
                                Role::Button,
                                if e.saving { "Saving…" } else { "Save" },
                                c.accent,
                            )
                            .aria_description(file_editor::save_title(
                                e.binary_size.is_some(),
                                read_only,
                            ))
                            .when(can_save, |d| {
                                d.hover(|d| d.opacity(0.9)).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.act(GitPage::editor_save, cx)
                                    }),
                                )
                            })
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
                            .child(if motion::spinners(p).saving {
                                spinning_icon("Loader2", 12., fg, "git-file-editor-save-spinner")
                            } else {
                                icon("Save", 12., fg)
                            })
                            .child(div().map(text_px(11., 14.)).child(if e.saving {
                                "Saving…"
                            } else {
                                "Save"
                            }))
                            .a11y_disabled(!can_save),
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
        let left = p.editor_left().then(|| {
            (
                "git-file-editor-left",
                file_editor::LEFT_THE_LIST.to_owned(),
            )
        });
        let notice = e
            .read_only_reason
            .clone()
            .filter(|_| e.binary_size.is_none())
            .map(|r| ("git-file-editor-encoding-readonly", r))
            .or(left)
            .map(|(id, r)| {
                div()
                    .id(id)
                    .a11y_message(Message::Status, Live::Polite, r.clone())
                    .debug_selector(move || id.into())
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
            let caption = file_editor::binary_caption(&e.path, Some(size));
            let summary = format!(
                "Binary file — not shown as text — {caption}. This file isn't text (a spreadsheet, archive, database, media file or similar), so it can't be opened in the editor."
            );
            div()
                .id("git-file-editor-binary-placeholder")
                .a11y_message(Message::Status, Live::Polite, summary)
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
                        .child(caption),
                )
                .child(div().max_w(px(384.)).map(text_px(11., 14.)).child(
                    "This file isn't text (a spreadsheet, archive, database, media file or similar), so it can't be opened in the editor.",
                ))
                .into_any_element()
        } else if split {
            let pane_head = |id: &'static str, text: String, loading: bool| {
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
                    .when(loading, |d| {
                        d.child(div().ml_auto().child(spinning_icon(
                            "Loader2",
                            12.,
                            muted,
                            "git-file-editor-old-spinner",
                        )))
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
                            motion::spinners(p).old_side,
                        ))
                        .child(self.code_panel("git-file-editor-readonly", false, true, c, cx)),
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
                        .child(self.code_panel("git-file-editor-textarea", true, read_only, c, cx)),
                )
                .into_any_element()
        } else {
            self.code_panel("git-file-editor-textarea", true, read_only, c, cx)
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
            // U12i: Tab and Shift+Tab, taken before gpui-base's editor
            // indents or outdents (FileEditor.tsx:670-686).
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.editor_tab(false, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                this.editor_tab(true, window, cx);
                cx.stop_propagation();
            }))
            .child(bar)
            .children(error)
            .children(notice)
            .child(body)
            .into_any_element()
    }

    /// One side's code editor (`CodePanel`): line-number gutter with `↤`
    /// "Was here before" tooltips + editor + click-to-jump minimap with
    /// viewport box (FileEditor.tsx:909-1125).
    fn code_panel(
        &self,
        id: &'static str,
        editable: bool,
        read_only: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = if editable {
            self.editor_view.as_ref()
        } else {
            self.old_view.as_ref()
        };
        let Some(v) = view else {
            return div()
                .debug_selector(move || id.into())
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .bg(h(c.background))
                .into_any_element();
        };

        let state = v.state.read(cx);
        let line_count = state.text().lines_len();
        let scroll_top = (-f32::from(state.scroll_offset().y)).max(0.);
        let line_h = state.line_height().map(f32::from).unwrap_or(18.);
        let client_h = f32::from(state.input_bounds().size.height);
        let top_inset = f32::from(Size::Medium.input_py());
        let scroll_h = (line_count as f32) * line_h;

        // ── Line-number gutter (FileEditor.tsx:982-1025)
        let gutter_debug = if editable {
            "git-file-editor-gutter"
        } else {
            "git-file-editor-old-gutter"
        };
        let gutter_row_id = if editable {
            "git-editor-gutter-tip"
        } else {
            "git-editor-old-gutter-tip"
        };
        let amber = a(step("amber-400"), 80.);
        let muted = h(c.muted);
        let gutter_rows = file_editor::visible_gutter_lines(
            line_count, scroll_top, line_h, client_h,
        )
        .map(|line| {
            let y = top_inset + ((line - 1) as f32) * line_h - scroll_top;
            if let Some(tip) = v.gutter_tooltips.get(&line) {
                div()
                    .id((gutter_row_id, line))
                    .debug_selector(move || format!("{gutter_debug}-tip-{line}"))
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(y))
                    .h(px(line_h))
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px(8.))
                    .text_size(px(11.))
                    .text_color(amber)
                    .tooltip(tooltip(tip.to_string()))
                    .child(file_editor::gutter_label(line, true))
                    .into_any_element()
            } else {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(y))
                    .h(px(line_h))
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px(8.))
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(file_editor::gutter_label(line, false))
                    .into_any_element()
            }
        });
        let gutter = div()
            .debug_selector(move || gutter_debug.into())
            .w(px(56.))
            .flex_none()
            .h_full()
            .relative()
            .overflow_hidden()
            .border_r_1()
            .border_color(a(c.border, 60.))
            .bg(a(c.panel, 40.))
            .children(gutter_rows);

        // ── Editor body
        let editor = div().flex_1().min_w_0().h_full().child(
            Editor::new(&v.state)
                .readonly(read_only)
                .bordered(false)
                .h_full(),
        );

        // ── Minimap (FileEditor.tsx:1063-1122). Pointer-only, as the TS's
        // `<div role="presentation" onClick>` and its `<div title>` markers
        // (no `tabIndex`, no overflow: Chromium's Tab skips them, from the
        // old `<textarea readOnly>` straight to the editable one, U12i1).
        // `tab_stop(false)` keeps them pressable (a click, VoiceOver's
        // press), only out of the Tab order.
        let minimap_debug = if editable {
            "git-file-editor-minimap"
        } else {
            "git-file-editor-old-minimap"
        };
        let minimap_id = if editable {
            "git-editor-minimap"
        } else {
            "git-editor-old-minimap"
        };
        let marker_id = if editable {
            "git-editor-minimap-marker"
        } else {
            "git-editor-old-minimap-marker"
        };
        let marker_color = if editable {
            a(step("emerald-500"), 70.)
        } else {
            a(step("red-500"), 70.)
        };
        let viewport = file_editor::minimap_viewport(scroll_top, scroll_h, client_h).map(|vp| {
            div()
                .debug_selector(move || format!("{minimap_debug}-viewport"))
                .absolute()
                .left_0()
                .right_0()
                .top(relative(vp.top_frac))
                .h(relative(vp.height_frac))
                .bg(a(c.foreground, 15.))
        });
        // Cap rendered marker nodes on huge untracked files so frame time
        // stays bounded while normal diffs render every marker 1:1.
        let step_by = (v.markers.len() / 1000).max(1);
        let markers = v.markers.iter().step_by(step_by).map(|&line| {
            let m = file_editor::minimap_marker(line, line_count);
            let title = file_editor::minimap_marker_title(line);
            div()
                .id((marker_id, line))
                .debug_selector(move || format!("{minimap_debug}-line-{line}"))
                .absolute()
                .left(px(2.))
                .right(px(2.))
                .top(relative(m.top_frac))
                .h(relative(m.height_frac))
                .min_h(px(2.))
                .rounded(px(1.))
                .bg(marker_color)
                .pressable(Role::Button, title.clone(), c.accent)
                .tab_stop(false)
                .tooltip(tooltip(title))
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.jump_editor_minimap(editable, Some(line), ev, cx);
                }))
        });
        let minimap = div()
            .id(minimap_id)
            .debug_selector(move || minimap_debug.into())
            .w(px(14.))
            .flex_none()
            .h_full()
            .relative()
            .overflow_hidden()
            .border_l_1()
            .border_color(a(c.border, 40.))
            .bg(a(c.panel, 40.))
            .cursor_pointer()
            .pressable(Role::Button, "Diff marker minimap", c.accent)
            .tab_stop(false)
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                this.jump_editor_minimap(editable, None, ev, cx);
            }))
            .children(viewport)
            .children(markers);

        div()
            .debug_selector(move || id.into())
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(h(c.background))
            .font_family(fonts::MONO)
            .text_size(px(12.))
            .child(gutter)
            .child(editor)
            .child(minimap)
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
                    // Named by its text: "Console", the entries' count
                    // and the errors' pill (GitConsole.tsx:233-255).
                    hit("git-console-toggle")
                        .pressable(Role::Button, git_console::toggle_name(n, errors), c.accent)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.mounted.as_mut() {
                                m.page.console.open = true;
                            }
                            this.persist(cx);
                            cx.notify();
                        }))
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
                        .a11y(),
                )
                .into_any_element();
        }
        // The header's icon buttons, named by their `title`
        // (GitConsole.tsx:316-345).
        let small_button =
            |id: &'static str, name: &'static str, title: &'static str, enabled: bool| {
                hit(id)
                    .pressable_or_disabled(!enabled, Role::Button, title, c.accent)
                    .tooltip(tooltip(title.into()))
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
                        // `aria-label`, and the `title` that counts them
                        // (GitConsole.tsx:294-304).
                        hit("git-console-copy-errors")
                            .pressable_or_disabled(
                                errors == 0,
                                Role::Button,
                                "Copy all errors to clipboard",
                                c.accent,
                            )
                            .aria_description(git_console::copy_errors_title(errors))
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
                            })
                            .a11y_disabled(errors == 0),
                    )
                    .child(
                        small_button(
                            "git-console-scroll-bottom",
                            "ArrowDownToLine",
                            "Scroll to bottom",
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.console_scroll.scroll_to_bottom();
                            cx.notify();
                        })),
                    )
                    .child(
                        small_button("git-console-clear", "Trash2", "Clear console", n > 0)
                            .when(n > 0, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.mounted.as_mut() {
                                        m.page.console.clear();
                                    }
                                    cx.notify();
                                }))
                            })
                            .a11y_disabled(n == 0),
                    )
                    .child(
                        small_button("git-console-hide", "ChevronDown", "Hide console", true)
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
                // U12i: the line's parts and the `<pre>` are selectable, one
                // window-selection run each (a newline apart when copied,
                // as the browser's blocks and flex items are).
                let id = |part: &str| ElementId::Name(format!("git-console-{part}-{i}").into());
                let order = |part: u64| CONSOLE_ORDER + i as u64 * 4 + part;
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
                            .child(selectable(
                                id("time"),
                                order(0),
                                format!("{}:", git_console::format_time(e.timestamp)),
                            ))
                            .when_some(e.cwd.clone(), |d, cwd| {
                                d.child(selectable(id("cwd"), order(1), format!("[{cwd}]")))
                            })
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tone)
                                    .child(selectable(id("command"), order(2), e.command.clone())),
                            ),
                    )
                    .when(!e.output.is_empty(), |d| {
                        // U36c2aa: `<pre className="mt-0.5 whitespace-pre-wrap break-words text-[11px]">`
                        // (GitConsole.tsx:378-380) at Chromium's 8-column tab stops, Blink's
                        // breaks with `break-words`, and no extra line after a trailing `\n`,
                        // keeping U12i's text selection.
                        d.child(
                            div()
                                .debug_selector(sel(format!("git-console-output-{i}")))
                                .mt(px(2.))
                                .whitespace_normal()
                                .map(text_px(11., 15.))
                                .text_color(if e.status == ConsoleStatus::Error {
                                    red300
                                } else {
                                    fg
                                })
                                .child(
                                    SelectableTabText::new(id("output"), e.output.clone())
                                        .document_order(order(3))
                                        .break_words(),
                                ),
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
            // `font-mono text-[11px]` on the page's 1.5 (GitConsole.tsx:408):
            // the `$` is a 16.5 px line, as the input beside it (U21p13n3).
            .map(text_px(11., 16.5))
            .child(
                div()
                    .id("git-console-dollar")
                    .debug_selector(|| "git-console-dollar".into())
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
                    // A bare line in the form's `font-mono text-[11px]`, on
                    // the page's 1.5 (GitConsole.tsx:408, :438, U21p13n).
                    .when_some(self.console_input.as_ref(), |d, i| {
                        d.child(TextBox::PX11.mono().bare(Input::new(i)))
                    }),
            )
            .child(
                // `aria-label` and `title` (GitConsole.tsx:440-445).
                hit("git-console-prompt-submit")
                    .pressable_or_disabled(!can_submit, Role::Button, "Run command", c.accent)
                    .aria_description("Run (Enter) — ↑/↓ recall history")
                    .when(can_submit, |d| {
                        d.hover(move |d| d.bg(h(c.panel)).text_color(fg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(GitPage::console_submit, cx);
                            }))
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(4.))
                    .when(!can_submit, |d| d.opacity(0.4))
                    .tooltip(tooltip("Run (Enter) — ↑/↓ recall history".into()))
                    .child(if motion::spinners(p).prompt {
                        spinning_icon("Loader2", 12., muted, "git-console-prompt-spinner")
                    } else {
                        icon("CornerDownLeft", 12., muted)
                    })
                    .a11y_disabled(!can_submit),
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
            .child(self.row_strip("git-console-resizer", Strip::Console, c, cx))
            .child(header)
            .child(
                div()
                    .id("git-console-body")
                    .debug_selector(|| "git-console-body".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .font_family(fonts::MONO)
                    .map(text_px(11., 15.))
                    .child(body)
                    .scroll_focus_into_view(&self.console_scroll)
                    .keyboard_scroll(c.accent),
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
                    // `role="menuitem"`, named by its label, `disabled`
                    // (ChangeContextMenu.tsx:527-534).
                    hit(e.test_id)
                        .pressable_or_disabled(e.disabled, Role::MenuItem, e.label, c.accent)
                        .held_in_menu(cx)
                        .when_some(e.title, |d, t| d.aria_description(t))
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
                        .a11y_disabled(e.disabled)
                        .into_any_element()
                }
                MenuItem::Submenu {
                    label,
                    icon: name,
                    test_id,
                    ..
                } => {
                    let on = focus == Some(i) || sub_open;
                    // `role="menuitem" aria-haspopup="menu" aria-expanded`
                    // (ChangeContextMenu.tsx:480-486).
                    hit(*test_id)
                        .pressable(Role::MenuItem, *label, c.accent)
                        .held_in_menu(cx)
                        .disclosure(sub_open)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.mounted.as_mut() {
                                m.page.menu_open_sub();
                            }
                            cx.notify();
                        }))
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
                        .a11y()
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
        // `role="menu" aria-label="Actions for <path>"`
        // (ChangeContextMenu.tsx:393-396); the submenu is an unnamed menu
        // (:587).
        let main = panel(rows)
            .id("change-context-menu")
            .role(Role::Menu)
            .aria_label(format!("Actions for {}", m.file.path))
            .debug_selector(|| "change-context-menu".into())
            .a11y();
        let vp = window.viewport_size();
        let sub_el = submenu_rect(p, vp.width, vp.height).map(|(x, y, _, _)| {
            let rows = self.menu_rows(&sub_items, m.sub_focus, true, c, cx);
            (
                x,
                y,
                panel(rows)
                    .id("change-context-submenu")
                    .role(Role::Menu)
                    .debug_selector(|| "change-context-submenu".into())
                    .a11y(),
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
        // No status without a path (`useGitStatus(null)`): no branch, no root.
        let branch = page::branch_label(p.window_data());
        let root = p.window_data().and_then(|d| d.repo_root.clone());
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
                // `aria-label` and `title` (GitFileWindow.tsx:61-66).
                header_button("git-window-refresh", refresh_ok, c)
                    .pressable_or_disabled(!refresh_ok, Role::Button, "Refresh", c.accent)
                    .aria_description("Refresh — re-run git status")
                    .when(refresh_ok, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.act(GitPage::refresh, cx)))
                    })
                    .ml_auto()
                    .w(px(24.))
                    .justify_center()
                    .tooltip(tooltip("Refresh — re-run git status".into()))
                    .child(spinning_when(
                        motion::spinners(p).status,
                        "RefreshCw",
                        14.,
                        muted,
                        "git-window-refresh-spinner",
                    ))
                    .a11y_disabled(!refresh_ok),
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
        // Each notice's text is named for the tests (U31).
        let says = |id: &'static str, text: &'static str| {
            div()
                .debug_selector(move || id.into())
                .child(text)
                .into_any_element()
        };
        let body = if path.is_empty() {
            notice(says("git-window-no-path", "No file specified."))
        } else if p.data.is_none() {
            notice(says("git-window-loading", "Loading…"))
        } else if !p.is_repo() {
            notice(says(
                "git-window-not-repo",
                "This workspace isn't a git repository.",
            ))
        } else if (p.window_target().is_none() || p.selected.is_none()) && !p.editor_left() {
            notice(
                div()
                    .debug_selector(|| "git-window-no-changes".into())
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
