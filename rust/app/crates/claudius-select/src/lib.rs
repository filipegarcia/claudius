//! One in-window `<select>` for the native pages (U37), as U35's
//! `claudius-dialog` is for `alert()` / `confirm()` / `prompt()`. The React
//! pages use the browser's drop-down; the native pages each drew their own
//! (a button with a list, a row of chips) with the mouse only. This one has
//! Chromium's keys on macOS, after the HTML Standard's `select` element (a
//! drop-down box whose options the user picks from) and Blink's
//! `MenuListSelectType` / `TypeAhead` ([`keys`], [`type_ahead`]):
//!
//! - a press on the trigger, **Space**, **Up** / **Down**, **Alt+Up** /
//!   **Alt+Down** or **F4** opens the list; **Enter** on the closed select
//!   submits its form, as on macOS (`PopsMenuByReturnKey() == false`);
//! - in the list, **Up** / **Down** move, **Home** / **End** jump to the ends,
//!   **PageUp** / **PageDown** move a page (the options the list shows, less
//!   one; U37c), typing finds an option by its text, **Enter** (or Space, or a click)
//!   picks, **Escape** or a press outside closes without picking, Tab closes
//!   and moves on; the mouse over an option makes it the active one;
//! - typing on the closed select picks what type-ahead finds;
//! - focus stays on (or goes back to) the trigger; the list scrolls to keep
//!   the active option in view; the trigger shows the selected option.
//!
//! A page keeps its value (and, if it has one, its open state) in its own
//! model. Its view holds an `Option<PageSelect>` per select, calls [`sync`]
//! with a [`Spec`] (the options, the selected one, whether the list is open)
//! at the top of `render`, draws [`PageSelect::render`] and maps each
//! [`Answer`] onto its model: [`Answer::Open`] / [`Answer::Close`] onto its
//! open state, [`Answer::Pick`] onto its `onChange` (which closes the list),
//! [`Answer::Submit`] onto its form's submit.
//!
//! The look is the Hooks page's from before (U13e): `rounded-md border
//! bg-panel-2 px-2 py-1.5 text-xs` with a chevron, the list under it on
//! `panel` with a shadow, the selected option in the accent, the active one
//! on `panel-2`. The TS selects say `focus:outline-none`, so a focused
//! trigger draws no ring.
//!
//! Where the list goes is Chromium's popup's rule ([`place`], U37c): under
//! the trigger when it fits, above it when it doesn't and there is more
//! room above, no taller than the room on its side (it scrolls), inside the
//! window.
//!
//! U37a, for the remaining pages' selects (MCP, Usage, Schedule, Settings,
//! the workspace form): [`Spec::keys`] names the options' selectors by
//! their values rather than their text (`mcp-form-scope-user` for "user
//! (settings.json)"), and [`Look`] has the variants those pages use:
//! `text_size` (`text-[11px]`), `on_panel` (`bg-[var(--panel)]`),
//! `focus_accent` (`focus:border-[var(--accent)]`) and `fit` (a select
//! without `w-full`, as wide as its widest option, as the browser sizes
//! it).
//!
//! U37c3: [`Spec::line_height`] sets the trigger's text line. Chromium
//! draws a `<select>`'s line `normal` whatever its `line-height` says (16
//! px for Geist at 12 px), where GPUI's own line is 1.618 times the text;
//! without it the trigger keeps GPUI's line, as before. It is on the
//! [`Spec`], not the [`Look`]: pages build their `Look` as a full struct
//! literal (claudius-plugins' `MARKET_SELECT` and `OPTION_SELECT`
//! `const`s), which a new field would break. The trigger's text is
//! `<trigger>-text` to the tests.
//!
//! U37c4: [`Spec::text_inset`] adds an extra left inset on the trigger's
//! text only (not the chevron, not the list's options). Chromium draws a
//! `<select>`'s text 4 px further in than an `<input>`'s with the same
//! padding (13 px against 9 px at `px-2`); default `0.0` keeps existing
//! selects at `pad_x`. On [`Spec`] for the same reason as `line_height`.
//! The chevron is `<trigger>-chevron` and an option's text `<option>-text`
//! to the tests.
//!
//! Accessibility (U22h, U22h3): the trigger is a `ComboBox` (Chromium's
//! `<select>` role), named by [`Spec::label`] (the page's `<label>`), its
//! value the selected option's text, `expanded` while the list is open; the
//! list is a `ListBox` with the same name, each option a `ListBoxOption`
//! named by its text, with its position and the set's size, the active one
//! selected (Chromium marks the highlighted option selected in the popup).
//! Options are not tab stops. No focus ring is added: the TS selects say
//! `focus:outline-none`.
//!
//! Active descendant (U22h3): GPUI honours `.aria_active_descendant()` only
//! when the focused node is an ancestor of the claiming node on the a11y
//! stack (gpui-pre `window/a11y.rs`, `focus_is_ancestor_of_current`), and
//! `deferred(...)` prepaints after the trigger's node has popped. While the
//! list is open, focus therefore moves to the `ListBox` (`list_focus`, not a
//! tab stop), which is the direct ancestor of every `ListBoxOption` inside
//! `deferred(...)`. The active option claims `.aria_active_descendant()`
//! only when `list_focus.is_focused(window)`, so VoiceOver focusing an
//! option directly can never trip GPUI's debug assertion
//! (`set_active_descendant called on the focused node`). Closing, picking,
//! or pressing Tab returns focus to the trigger's `ComboBox` (`focus`, in
//! the page's tab order).

pub mod keys;
pub mod place;
pub mod type_ahead;

use std::cell::RefCell;
use std::rc::Rc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::{ThemeName, clipped_fill, fonts, hsla, icons, inner_radius};
use claudius_theme::{Rgba, Theme as Tokens};
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, FocusHandle, Global, Hsla, InteractiveElement as _,
    IntoElement, KeyBinding, KeyDownEvent, MouseButton, ParentElement as _, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled, Window, canvas, deferred, div,
    px,
};

pub use keys::{Answer, Core, Key, Outcome};

gpui_kit::actions!(
    page_select,
    [
        Up, Down, AltUp, AltDown, F4, Home, End, PageUp, PageDown, Enter, Space, Escape, Tab
    ]
);

/// The trigger's key context.
pub const CONTEXT: &str = "PageSelect";

/// The space between the trigger and its list (the list's `mt-1` before
/// U37c), above or below.
pub const LIST_GAP: f32 = 4.;

/// The list's vertical padding (`py-1`) and border (`border_1`), around
/// its options.
const LIST_PAD_Y: f32 = 4.;
const LIST_BORDER: f32 = 1.;

/// Whether [`bind`] ran in this app.
struct Bound;

impl Global for Bound {}

/// The select's keys. [`sync`] calls it when a select first shows, so
/// neither the app nor a page has to; binding twice is a no-op.
pub fn bind(cx: &mut App) {
    if cx.has_global::<Bound>() {
        return;
    }
    cx.set_global(Bound);
    let ctx = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("alt-up", AltUp, ctx),
        KeyBinding::new("alt-down", AltDown, ctx),
        KeyBinding::new("f4", F4, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("pageup", PageUp, ctx),
        KeyBinding::new("pagedown", PageDown, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("space", Space, ctx),
        KeyBinding::new("escape", Escape, ctx),
        KeyBinding::new("tab", Tab, ctx),
        KeyBinding::new("shift-tab", Tab, ctx),
    ]);
}

/// The test selectors (and element ids) of a select's parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ids {
    /// The trigger (the closed select).
    pub trigger: SharedString,
    /// The open list.
    pub list: SharedString,
    /// An option is `<option>-<its text>`.
    pub option: SharedString,
}

impl Ids {
    /// `<trigger>`, `<trigger>-list`, `<trigger>-option-<text>`: the Hooks
    /// page's ids from before (`hook-form-event-option-Stop`).
    pub fn new(trigger: impl Into<SharedString>) -> Ids {
        let trigger = trigger.into();
        Ids {
            list: format!("{trigger}-list").into(),
            option: format!("{trigger}-option").into(),
            trigger,
        }
    }

    /// Options as `<prefix>-<text>` (the Memory page's chips' ids, kept:
    /// `auto-create-type-feedback`).
    pub fn options(mut self, prefix: impl Into<SharedString>) -> Ids {
        self.option = prefix.into();
        self
    }

    /// An option's selector.
    pub fn option(&self, label: &str) -> String {
        format!("{}-{label}", self.option)
    }
}

/// Default `deferred` priority for an open select's popup list (U21c2w1).
///
/// Over `TITLE_BAR_PRIORITY` (99) and under `QUIT_HUD_PRIORITY` (200), matching
/// the other stand-ins for what Chromium draws over the page (`POPUP_PRIORITY`
/// for context menus, `SHIELD_PRIORITY` for pointer capture): a native
/// `<select>` popup is its own window over the page and its `TitleBar`. It also
/// keeps paint order consistent with hit-testing when a select is opened inside
/// a deferred layer (such as a `claudius-dialog` at priority 2): GPUI prepaints
/// round-2 deferred draws after every round-1 draw (including priority 99), so
/// a priority below 99 would paint under the title bar while still taking clicks
/// in `y < 32`.
pub const DEFAULT_PRIORITY: usize = 100;

/// The few ways the pages' selects look different.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The trigger's and the list's text in the mono font.
    pub mono: bool,
    /// The trigger's padding (`px-2 py-1.5`); the options' text lines up
    /// with the trigger's.
    pub pad_x: f32,
    pub pad_y: f32,
    /// The trigger's height (`None`: its padding and text's), to line up
    /// with a page's own fields.
    pub height: Option<f32>,
    /// The list's least width (it is the trigger's at least).
    pub list_min_width: f32,
    /// The list's height before it scrolls.
    pub list_max_height: f32,
    /// The list is drawn `deferred` at this priority (default
    /// [`DEFAULT_PRIORITY`]).
    pub priority: usize,
    /// The trigger's and the options' text size (`text-xs`: 12;
    /// `text-[11px]`: 11).
    pub text_size: f32,
    /// The trigger on `panel` rather than `panel-2` (`bg-[var(--panel)]`).
    pub on_panel: bool,
    /// The trigger's border in the accent while it has focus
    /// (`focus:border-[var(--accent)]`).
    pub focus_accent: bool,
    /// As wide as its widest option, as a select without `w-full` is
    /// (the browser sizes it to its options), rather than its parent's
    /// width.
    pub fit: bool,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            mono: false,
            pad_x: 8.,
            pad_y: 6.,
            height: None,
            list_min_width: 160.,
            list_max_height: 280.,
            priority: DEFAULT_PRIORITY,
            text_size: 12.,
            on_panel: false,
            focus_accent: false,
            fit: false,
        }
    }
}

/// A select to show: the page's value in this crate's terms. [`sync`]
/// keeps the select's own state (its focus, the active option, type-ahead)
/// across frames.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub ids: Ids,
    /// The options' text, in order.
    pub options: Vec<SharedString>,
    /// The selected option (`None`: none, the trigger is empty).
    pub selected: Option<usize>,
    /// Whether the list is open (the page's state).
    pub open: bool,
    pub look: Look,
    /// The options' keys in their selectors (`<option>-<key>`), in
    /// order; empty: their text is (see [`Spec::keys`]).
    pub keys: Vec<SharedString>,
    /// The accessible name: the page's `<label>` for the select
    /// ([`Spec::label`]).
    pub label: Option<SharedString>,
    /// The trigger's text line, in px (U37c3, [`Spec::line_height`]);
    /// `None`: GPUI's line, as before.
    pub line_height: Option<f32>,
    /// Extra left inset on the trigger's text only, in px (U37c4,
    /// [`Spec::text_inset`]); `0.0`: the text starts at `pad_x`, as before.
    pub text_inset: f32,
}

impl Spec {
    pub fn new(
        ids: Ids,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: Option<usize>,
    ) -> Spec {
        Spec {
            ids,
            options: options.into_iter().map(Into::into).collect(),
            selected,
            open: false,
            look: Look::default(),
            keys: Vec::new(),
            label: None,
            line_height: None,
            text_inset: 0.,
        }
    }

    /// The trigger's text on a `line` px line (U37c3), as Chromium draws
    /// a `<select>`'s (`normal`: 16 px for Geist at 12 px). In a trigger
    /// taller than its padding and the line ([`Look::height`]) the line is
    /// centered. The open list keeps its own line.
    pub fn line_height(mut self, line: f32) -> Spec {
        self.line_height = Some(line);
        self
    }

    /// Extra left inset on the trigger's text only, in px (U37c4). Chromium
    /// draws a `<select>`'s text 4 px further in than an `<input>`'s with
    /// the same padding. The chevron and the open list's options do not
    /// move.
    pub fn text_inset(mut self, inset: f32) -> Spec {
        self.text_inset = inset;
        self
    }

    /// The select's accessible name (its `<label>`'s text).
    pub fn label(mut self, label: impl Into<SharedString>) -> Spec {
        self.label = Some(label.into());
        self
    }

    /// Name the options' selectors by these keys (an `<option>`'s
    /// `value`, say) rather than by their text: `<option>-<key>`. A page
    /// whose option text is long or blank keeps short ids this way
    /// (`mcp-form-scope-user` for "user (settings.json)").
    pub fn keys(mut self, keys: impl IntoIterator<Item = impl Into<SharedString>>) -> Spec {
        self.keys = keys.into_iter().map(Into::into).collect();
        self
    }

    /// The `i`th option's selector: by its key if the spec has keys, else
    /// by its text.
    pub fn option_id(&self, i: usize) -> String {
        let key = self
            .keys
            .get(i)
            .or_else(|| self.options.get(i))
            .map(SharedString::as_ref)
            .unwrap_or("");
        self.ids.option(key)
    }

    pub fn open(mut self, open: bool) -> Spec {
        self.open = open;
        self
    }

    pub fn look(mut self, look: Look) -> Spec {
        self.look = look;
        self
    }

    /// The selected option's text.
    pub fn text(&self) -> SharedString {
        self.selected
            .and_then(|i| self.options.get(i))
            .cloned()
            .unwrap_or_default()
    }
}

/// What the listeners share: the spec as last synced, the active option,
/// the type-ahead session.
#[derive(Default)]
struct State {
    core: Core,
    open: bool,
    selected: Option<usize>,
    labels: Vec<SharedString>,
    /// A press outside just closed the list: the same press on the trigger
    /// must not open it again. Cleared by the next [`sync`].
    pressed_out: bool,
    /// The option the list last scrolled to.
    scrolled_to: Option<usize>,
}

impl State {
    fn key(&mut self, key: Key, now: std::time::Instant) -> Outcome {
        self.core
            .key(key, now, self.open, self.selected, &self.labels)
    }
}

/// A select on a page: the view's half of the page's value.
pub struct PageSelect {
    spec: Spec,
    focus: FocusHandle,
    list_focus: FocusHandle,
    scroll: ScrollHandle,
    state: Rc<RefCell<State>>,
}

impl PageSelect {
    fn new(cx: &mut App) -> PageSelect {
        bind(cx);
        PageSelect {
            spec: Spec::new(Ids::new(""), Vec::<SharedString>::new(), None),
            focus: cx.focus_handle().tab_stop(true),
            list_focus: cx.focus_handle().tab_stop(false),
            scroll: ScrollHandle::new(),
            state: Rc::default(),
        }
    }

    fn update(&mut self, spec: Spec) {
        let mut s = self.state.borrow_mut();
        if spec.open && !s.open {
            s.core.opened(spec.selected);
            s.scrolled_to = None;
        }
        s.open = spec.open;
        s.selected = spec.selected;
        s.labels = spec.options.clone();
        s.core.active = s.core.active.min(spec.options.len().saturating_sub(1));
        s.pressed_out = false;
        drop(s);
        self.spec = spec;
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    /// The trigger's focus handle.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The open list's focus handle (`Role::ListBox`, the focused ancestor of
    /// its options for `aria_active_descendant`).
    pub fn list_focus_handle(&self) -> &FocusHandle {
        &self.list_focus
    }

    /// Whether the select (its trigger while closed, or its open list) has
    /// focus.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window) || self.list_focus.is_focused(window)
    }

    /// Focus the trigger (a page's Tab order, the tests).
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// The active option of the open list.
    pub fn active(&self) -> usize {
        self.state.borrow().core.active
    }

    /// The scroll handle of the open list (where it scrolled to).
    pub fn scroll_handle(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// The trigger and, while open, its list. `on_answer` gets every
    /// [`Answer`]: the mouse's and the keys'.
    pub fn render<V: 'static>(
        &self,
        theme: ThemeName,
        cx: &mut Context<V>,
        on_answer: impl Fn(&mut V, Answer, &mut Window, &mut Context<V>) + 'static,
    ) -> AnyElement {
        let on_answer: OnAnswer<V> = Rc::new(on_answer);
        let c = Colors::of(theme);
        let Spec {
            ids,
            options,
            selected,
            open,
            look,
            keys: _,
            label,
            line_height: line,
            text_inset,
        } = &self.spec;
        let (open, selected, look, line, text_inset) =
            (*open, *selected, *look, *line, *text_inset);
        let key = |k: Key| {
            let state = self.state.clone();
            let scroll = self.scroll.clone();
            let on_answer = on_answer.clone();
            let focus = self.focus.clone();
            let list_focus = self.list_focus.clone();
            move |view: &mut V, window: &mut Window, cx: &mut Context<V>| {
                let now = cx.background_executor().now();
                let out = {
                    let mut s = state.borrow_mut();
                    s.core.page = page_of(&scroll);
                    s.key(k, now)
                };
                match out.answer {
                    Some(Answer::Open) => window.focus(&list_focus, cx),
                    Some(Answer::Close | Answer::Pick(_)) => window.focus(&focus, cx),
                    _ => {}
                }
                if out.propagate {
                    cx.propagate();
                } else {
                    cx.stop_propagation();
                }
                if let Some(a) = out.answer {
                    on_answer(view, a, window, cx);
                }
                cx.notify();
            }
        };
        macro_rules! action {
            ($el:expr, $action:ty, $key:expr) => {{
                let f = key($key);
                $el.on_action(cx.listener(move |view, _: &$action, window, cx| f(view, window, cx)))
            }};
        }
        let typed = {
            let state = self.state.clone();
            let on_answer = on_answer.clone();
            move |view: &mut V, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<V>| {
                let Some(ch) = printable(e) else {
                    return;
                };
                let now = cx.background_executor().now();
                let out = state.borrow_mut().key(Key::Char(ch), now);
                cx.stop_propagation();
                if let Some(a) = out.answer {
                    on_answer(view, a, window, cx);
                }
                cx.notify();
            }
        };
        let press = {
            let state = self.state.clone();
            let on_answer = on_answer.clone();
            let focus = self.focus.clone();
            let list_focus = self.list_focus.clone();
            move |view: &mut V, window: &mut Window, cx: &mut Context<V>| {
                let answer = {
                    let mut s = state.borrow_mut();
                    if std::mem::take(&mut s.pressed_out) {
                        None
                    } else if s.open {
                        Some(Answer::Close)
                    } else {
                        Some(Answer::Open)
                    }
                };
                if matches!(answer, Some(Answer::Open)) {
                    window.focus(&list_focus, cx);
                } else {
                    window.focus(&focus, cx);
                }
                if let Some(a) = answer {
                    on_answer(view, a, window, cx);
                }
            }
        };
        let muted = h(c.muted);
        let accent = h(c.accent);
        let text_id = format!("{}-text", ids.trigger);
        let chevron_id = format!("{}-chevron", ids.trigger);
        let text = if look.fit {
            // The widest option sets the width: each option's text in a
            // row of no height under the selected one's.
            let mut col = div()
                .flex()
                .flex_col()
                .whitespace_nowrap()
                .child(div().child(self.spec.text()));
            for label in options {
                col = col.child(div().h(px(0.)).overflow_hidden().child(label.clone()));
            }
            col
        } else {
            div().min_w_0().truncate().child(self.spec.text())
        }
        // U37c4: opt-in left inset on the trigger's text only.
        .when(text_inset != 0., |d| d.ml(px(text_inset)))
        .debug_selector(move || text_id);
        let chevron = div()
            .size(px(12.))
            .flex_shrink_0()
            .debug_selector(move || chevron_id)
            .child(icon("ChevronDown", 12., muted));
        let trigger = hit(&ids.trigger)
            .role(Role::ComboBox)
            .when_some(label.clone(), |d, l| d.aria_label(l))
            .aria_value(self.spec.text())
            .aria_expanded(open)
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(4.))
            .when(!look.fit, |d| d.w_full())
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .when(look.focus_accent, |d| {
                d.focus(move |s| s.border_color(accent))
                    .when(open, |d| d.border_color(accent))
            })
            .bg(h(if look.on_panel { c.panel } else { c.panel_2 }))
            .px(px(look.pad_x))
            .py(px(look.pad_y))
            .when_some(look.height, |d, hh| d.h(px(hh)))
            .text_size(px(look.text_size))
            // U37c3: the trigger's line; the list is the root's child, not
            // the trigger's, so its options keep theirs.
            .when_some(line, |d, l| d.line_height(px(l)))
            .when(look.mono, |d| d.font_family(fonts::MONO))
            .cursor_pointer()
            .child(text)
            .child(chevron)
            .on_a11y_action(gpui_kit::accesskit::Action::Click, {
                let (press, view) = (press.clone(), cx.weak_entity());
                move |_, window, cx| {
                    view.update(cx, |view, cx| press(view, window, cx)).ok();
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, window, cx| {
                    press(view, window, cx);
                    // `press` moved the focus. GPUI's own mouse-down focus
                    // for `track_focus` runs after this listener: without
                    // this it took the focus back to the trigger, the list's
                    // prepaint moved it to the list again, and with an
                    // assistive technology connected both reported focus in
                    // one frame (a debug panic; U22n's tree test).
                    window.prevent_default();
                }),
            );
        let mut root = div()
            .relative()
            .when(!look.fit, |d| d.w_full())
            .key_context(CONTEXT)
            .on_key_down(
                cx.listener(move |view, e: &KeyDownEvent, window, cx| typed(view, e, window, cx)),
            );
        root = action!(root, Up, Key::Up);
        root = action!(root, Down, Key::Down);
        root = action!(root, AltUp, Key::AltUp);
        root = action!(root, AltDown, Key::AltDown);
        root = action!(root, F4, Key::F4);
        root = action!(root, Home, Key::Home);
        root = action!(root, End, Key::End);
        root = action!(root, PageUp, Key::PageUp);
        root = action!(root, PageDown, Key::PageDown);
        root = action!(root, Enter, Key::Enter);
        root = action!(root, Space, Key::Space);
        root = action!(root, Escape, Key::Escape);
        root = action!(root, Tab, Key::Tab);
        if open {
            // An open list holds the focus. Opened while the trigger had it
            // (the page's state, not a key or a press, which move it
            // themselves), it moves here, before the trigger prepaints:
            // moved in the list's prepaint, after the trigger reported the
            // focus, an assistive technology connected saw two focus
            // reports in one frame (a debug panic; U22n's tree test).
            let (trigger_focus, list_focus) = (self.focus.clone(), self.list_focus.clone());
            root = root.child(
                canvas(
                    move |_, window, cx| {
                        if trigger_focus.is_focused(window) {
                            window.focus(&list_focus, cx);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0(),
            );
        }
        root = root.child(trigger.a11y());
        if open {
            root = root.child(self.list(ids, options, selected, look, &c, &on_answer, cx));
        }
        root.into_any_element()
    }

    /// The open list, over the page, under or above the trigger
    /// ([`place::placed`] gives it its width, height and place).
    #[allow(clippy::too_many_arguments)]
    fn list<V: 'static>(
        &self,
        ids: &Ids,
        options: &[SharedString],
        selected: Option<usize>,
        look: Look,
        c: &Colors,
        on_answer: &OnAnswer<V>,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let (active, again) = {
            let mut s = self.state.borrow_mut();
            let active = s.core.active;
            let mut again = false;
            if s.scrolled_to != Some(active) {
                self.scroll.scroll_to_item(active);
                // gpui-pre's `ScrollHandle::scroll_to_active_item` (div.rs
                // 4404-4447) drops the request while the handle doesn't know
                // yet that its element scrolls, which it learns in the list's
                // first prepaint (div.rs:2506-2508): a list opened for the
                // first time stayed at its top (U37c). Until the handle has
                // drawn the list, ask again on the next frame.
                if self.scroll.children_count() > 0 {
                    s.scrolled_to = Some(active);
                } else {
                    again = !options.is_empty();
                }
            }
            (active, again)
        };
        let panel_2 = h(c.panel_2);
        let c = *c;
        let list_id = ids.list.clone();
        let list_label = self.spec.label.clone();
        let options: Vec<(SharedString, SharedString)> = options
            .iter()
            .enumerate()
            .map(|(i, label)| (SharedString::from(self.spec.option_id(i)), label.clone()))
            .collect();
        let scroll = self.scroll.clone();
        let trigger_focus = self.focus.clone();
        let list_focus = self.list_focus.clone();
        let state = self.state.clone();
        let on_answer = on_answer.clone();
        let entity = cx.entity().downgrade();
        deferred(
            place::placed_with(
                move |window, cx| {
                    if trigger_focus.is_focused(window) {
                        window.focus(&list_focus, cx);
                    }
                    let list_focused = list_focus.is_focused(window);
                    let sel = list_id.to_string();
                    let mut list = div()
                        .id(ElementId::Name(list_id))
                        .debug_selector(move || sel.clone())
                        .role(Role::ListBox)
                        .when_some(list_label, |d, l| d.aria_label(l))
                        .track_focus(&list_focus)
                        .track_scroll(&scroll)
                        .occlude()
                        .min_w(px(look.list_min_width))
                        .overflow_y_scroll()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel))
                        .shadow_2xl()
                        .py(px(LIST_PAD_Y))
                        .text_size(px(look.text_size))
                        .when(look.mono, |d| d.font_family(fonts::MONO));
                    let count = options.len();
                    for (i, (opt_id, label)) in options.into_iter().enumerate() {
                        let hover = state.clone();
                        let hover_entity = entity.clone();
                        let click = (
                            state.clone(),
                            on_answer.clone(),
                            trigger_focus.clone(),
                            entity.clone(),
                        );
                        let opt_text_id = format!("{opt_id}-text");
                        let opt_text = div()
                            .debug_selector(move || opt_text_id)
                            .child(label.clone());
                        list = list.child(
                            hit(&opt_id)
                                // An option of the popup, never a tab stop; the open
                                // list holds focus as its ancestor for
                                // `aria_active_descendant`.
                                .pressable(Role::ListBoxOption, label, c.accent)
                                .tab_stop(false)
                                .aria_selected(i == active)
                                .aria_position_in_set(i + 1)
                                .aria_size_of_set(count)
                                .when(i == active && list_focused, |d| d.aria_active_descendant())
                                .on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.prevent_default()
                                })
                                .relative()
                                .px(px(look.pad_x))
                                .py(px(4.))
                                .cursor_pointer()
                                .when(i == active, |d| {
                                    d.child(clipped_fill(panel_2, inner_radius(px(6.), px(1.))))
                                })
                                .when(Some(i) == selected, |d| d.text_color(h(c.accent)))
                                .child(opt_text)
                                .on_mouse_move(move |_, _, cx| {
                                    let mut s = hover.borrow_mut();
                                    if s.core.active != i {
                                        s.core.active = i;
                                        // The mouse moved it: no scrolling to it.
                                        s.scrolled_to = Some(i);
                                        drop(s);
                                        hover_entity.update(cx, |_, cx| cx.notify()).ok();
                                    }
                                })
                                .on_click(move |_, window, cx| {
                                    let (state, on_answer, focus, entity) = &click;
                                    let answer = {
                                        let s = state.borrow();
                                        s.core.pick(i, s.selected, &s.labels)
                                    };
                                    window.focus(focus, cx);
                                    entity
                                        .update(cx, |view, cx| on_answer(view, answer, window, cx))
                                        .ok();
                                })
                                .a11y(),
                        );
                    }
                    let out = (state, on_answer, entity);
                    list.on_mouse_down_out(move |_, window, cx| {
                        let (state, on_answer, entity) = &out;
                        {
                            let mut s = state.borrow_mut();
                            if !s.open {
                                return;
                            }
                            s.pressed_out = true;
                        }
                        entity
                            .update(cx, |view, cx| on_answer(view, Answer::Close, window, cx))
                            .ok();
                    })
                    .a11y()
                },
                px(look.list_max_height),
                px(LIST_GAP),
            )
            .next_frame(again),
        )
        .with_priority(look.priority)
        .into_any_element()
    }
}

/// How far PageUp / PageDown move in the list as last drawn: [`keys::page`]
/// of its height inside its border and padding, by its first option's.
fn page_of(scroll: &ScrollHandle) -> usize {
    let Some(row) = scroll.bounds_for_item(0) else {
        return 1;
    };
    let view = scroll.bounds().size.height.as_f32() - 2. * (LIST_BORDER + LIST_PAD_Y);
    keys::page(view, row.size.height.as_f32())
}

/// The page's answer handler, shared by every listener.
type OnAnswer<V> = Rc<dyn Fn(&mut V, Answer, &mut Window, &mut Context<V>)>;

/// Show, update or drop `slot`'s select to match `want`. A page calls it
/// at the top of `render` (or wherever it syncs its fields), once per
/// select; `None` drops it (its form closed).
pub fn sync(slot: &mut Option<PageSelect>, want: Option<Spec>, cx: &mut App) {
    let Some(want) = want else {
        *slot = None;
        return;
    };
    slot.get_or_insert_with(|| PageSelect::new(cx)).update(want);
}

/// A typed character type-ahead takes: printable, without Control, Alt
/// (Option) or Command (Blink's `TypeAhead::ShouldHandleKeyboardEvent`).
fn printable(e: &KeyDownEvent) -> Option<char> {
    let m = &e.keystroke.modifiers;
    if m.control || m.alt || m.platform || m.function {
        return None;
    }
    let text = e.keystroke.key_char.as_deref()?;
    let mut chars = text.chars();
    let ch = chars.next()?;
    (chars.next().is_none() && !ch.is_control()).then_some(ch)
}

/// The palette colours the select uses.
#[derive(Clone, Copy)]
struct Colors {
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

fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

fn hit(id: &SharedString) -> Stateful<Div> {
    let sel = id.to_string();
    div()
        .id(ElementId::Name(id.clone()))
        .debug_selector(move || sel.clone())
}
