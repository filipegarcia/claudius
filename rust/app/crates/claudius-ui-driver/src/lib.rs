//! The native UI's headless test driver (U21b), dev-only: one set of verbs
//! over GPUI's `VisualTestContext` in place of the per-file `click` /
//! `settle` / `drawn` helpers.
//!
//! ```ignore
//! use claudius_ui_driver::{Drive as _, app, open};
//!
//! let mut app = app();
//! let (shell, cx) = open(&mut app, size(px(1440.), px(900.)), |w, cx| Shell::new(…, w, cx));
//! cx.click("prompt-input"); // the React id: `composer-input`
//! cx.type_in("composer-input", "hello");
//! cx.fill("ws-form-root", "/Users/you/projects/claudius"); // one input event
//! cx.press("enter");
//! cx.wait_until("the reply", Duration::from_secs(2), |cx| cx.drawn("assistant-0"));
//! ```
//!
//! - **Selectors** are `debug_selector`s ([`select`]): exact (`"tab-2"`), a
//!   family of per-index ones (`"tab-{n}"`), or a React test id the native
//!   UI renamed ([`alias`]: `"prompt-send"` → `composer-send`,
//!   `"session-tab"` → `tab-{n}`).
//! - **A missing selector panics**, naming it and listing what is drawn:
//!   the selectors the sources define ([`registry`]) that this frame drew.
//!   GPUI keeps the frame's own selector map private.
//! - **An ambiguous one panics too:** a family with more than one element
//!   drawn, listing them; ask for [`Drive::members`] instead. GPUI's map
//!   keeps one bounds per selector (the last drawn), so two elements with
//!   the same exact selector can't be told apart from a test.
//! - **Every action settles** ([`Drive::settle`]): the tasks run, then the
//!   window draws three times (the views that measure, then fit).
//! - **Text**: [`Drive::type_in`] types a character at a time (a change per
//!   character, as a person typing); [`Drive::fill`] is Playwright's
//!   `locator.fill`, the whole value in one input event; [`Drive::drawn_text`]
//!   / [`Drive::drawn_texts`] / [`Drive::contains_text`] read the visible
//!   text painted inside an element (from `gpui-kit` text components and
//!   [`kit::TestTextExt::test_text`], not from models); [`Drive::field_value`]
//!   reads an observed text field's current value.
//! - **Waits**: [`Drive::wait_until`] on the test clock, for views over
//!   fixtures; [`Drive::wait_until_real`] on the wall clock, for the live
//!   tests whose engine runs on its own threads.
//! - **Role and name queries** (U21l): [`Drive::click_role`],
//!   [`Drive::has_role`], [`Drive::role_bounds`], [`Drive::wait_role`],
//!   [`Drive::fill_label`], [`Drive::click_label`], [`Drive::has_label`], etc.
//!   match Playwright's `getByRole(role, { name })` and `getByLabel(name)`
//!   over gpui-kit's test observation (which sees gpui-kit controls and every
//!   `claudius-a11y` `A11yExtra`-wrapped `Stateful<Div>` when
//!   `claudius-a11y/test-support` is active). [`kit`] re-exports gpui-kit's
//!   lower-level test API; `claudius_a11y::probe` reads full AccessKit nodes.

pub mod a11y;
pub mod alias;
mod field;
pub mod kit;
pub mod registry;
pub mod select;
mod text;

use std::time::{Duration, Instant};

pub use gpui::Role;
use gpui::{
    Bounds, Context, Entity, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point, Render, Size, TestAppContext, TestDispatcher, VisualTestContext, Window, point,
};

pub use crate::a11y::Name;
use crate::field::{Field, LabelField, field_by_label, fields_in};

use crate::registry::Registry;
use crate::select::{Resolved, Target, intern, resolve};

/// A headless app on GPUI's test platform, with CoreText's glyph widths on
/// macOS (as the pages' view tests), on a deterministic dispatcher.
pub fn app() -> TestAppContext {
    #[cfg(target_os = "macos")]
    {
        TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            std::sync::Arc::new(gpui_apple::AppleTextSystem::new()),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        TestAppContext::build(TestDispatcher::new(0), None)
    }
}

/// A test window of `size` around the view `build` makes, settled.
pub fn open<V, F>(
    app: &mut TestAppContext,
    size: Size<Pixels>,
    build: F,
) -> (Entity<V>, &mut VisualTestContext)
where
    V: 'static + Render,
    F: FnOnce(&mut Window, &mut Context<V>) -> V,
{
    let (view, cx) = window(app, size, build);
    cx.settle();
    (view, cx)
}

/// [`open`] without the settle, for a test that wires the view first.
pub fn window<V, F>(
    app: &mut TestAppContext,
    size: Size<Pixels>,
    build: F,
) -> (Entity<V>, &mut VisualTestContext)
where
    V: 'static + Render,
    F: FnOnce(&mut Window, &mut Context<V>) -> V,
{
    let (view, cx) = app.add_window_view(build);
    cx.simulate_resize(size);
    (view, cx)
}

/// Where a pointer verb acts: an element's centre, or a window point.
#[derive(Debug, Clone, Copy)]
pub enum Spot<'a> {
    Sel(&'a str),
    At(Point<Pixels>),
}

impl<'a> From<&'a str> for Spot<'a> {
    fn from(s: &'a str) -> Self {
        Spot::Sel(s)
    }
}

impl<'a> From<&'a String> for Spot<'a> {
    fn from(s: &'a String) -> Self {
        Spot::Sel(s)
    }
}

impl From<Point<Pixels>> for Spot<'_> {
    fn from(p: Point<Pixels>) -> Self {
        Spot::At(p)
    }
}

/// What a wait's predicate answers: `bool`, or `Option<T>` (the wait
/// returns the `T`).
pub trait Outcome {
    type Value;
    fn ready(self) -> Option<Self::Value>;
}

impl Outcome for bool {
    type Value = ();
    fn ready(self) -> Option<()> {
        self.then_some(())
    }
}

impl<T> Outcome for Option<T> {
    type Value = T;
    fn ready(self) -> Option<T> {
        self
    }
}

/// The test clock's step between a wait's checks (a 60 Hz frame).
pub const WAIT_STEP: Duration = Duration::from_millis(16);
/// The wall clock's step between a live wait's checks.
pub const REAL_WAIT_STEP: Duration = Duration::from_millis(20);

/// The driver's verbs on a test window. Every action settles after it.
pub trait Drive {
    /// Runs the pending tasks, then draws the window three times (a view
    /// that measures, then fits, needs two), refreshed so cached views
    /// render again, then runs the tasks again. It is the settle the
    /// view tests defined per file.
    fn settle(&mut self);
    /// Moves the test clock on by `by`, then settles.
    fn advance(&mut self, by: Duration);

    /// The element's bounds. Panics when it isn't drawn (listing what is)
    /// or when a family matches more than one.
    fn bounds(&mut self, selector: &str) -> Bounds<Pixels>;
    /// The element's bounds, `None` when it isn't drawn. Panics when a
    /// family matches more than one.
    fn try_bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>>;
    /// Whether the element is drawn (panics as [`Drive::try_bounds`]).
    fn drawn(&mut self, selector: &str) -> bool;
    /// Whether the element isn't drawn (panics as [`Drive::try_bounds`]).
    fn hidden(&mut self, selector: &str) -> bool;
    /// The drawn selectors a selector names, in index order: a family's
    /// drawn members, or the one selector if it is drawn.
    fn members(&mut self, selector: &str) -> Vec<String>;
    /// How many elements a selector names ([`Drive::members`]).
    fn count(&mut self, selector: &str) -> usize;

    /// The visible text chunks painted inside `selector` in the last frame,
    /// in paint order (from `gpui-kit` text components — `Label`, `TextView`,
    /// `Kbd` — and elements opted in with [`kit::TestTextExt::test_text`]).
    /// Excludes clipped/offscreen text and `<img alt>` alternative text.
    /// Panics when `selector` isn't drawn or is ambiguous (as [`Drive::bounds`]).
    fn drawn_texts(&mut self, selector: &str) -> Vec<String>;
    /// The visible text painted inside `selector` in the last frame
    /// ([`Drive::drawn_texts`] joined with `"\n"`). Panics when `selector`
    /// isn't drawn or is ambiguous (as [`Drive::bounds`]).
    fn drawn_text(&mut self, selector: &str) -> String;
    /// Whether `selector`'s drawn text contains `needle`
    /// (`self.drawn_text(selector).contains(needle)`). Panics when `selector`
    /// isn't drawn or is ambiguous (as [`Drive::bounds`]).
    fn contains_text(&mut self, selector: &str, needle: &str) -> bool;
    /// The current value of the text field `selector` names (a gpui-kit
    /// `Input`, `Textarea`, `Editor`, or `OtpInput` when `gpui_kit::base::Root`
    /// is mounted), or `None` when the field exposes no value (a password or
    /// masked `OtpInput`). Panics when `selector` isn't drawn, is ambiguous,
    /// or names zero or multiple text fields.
    fn field_value(&mut self, selector: &str) -> Option<String>;

    /// A left click.
    fn click<'a>(&mut self, at: impl Into<Spot<'a>>);
    /// A right click (button down and up).
    fn right_click<'a>(&mut self, at: impl Into<Spot<'a>>);
    /// Two left clicks, the second with `click_count` 2.
    fn double_click<'a>(&mut self, at: impl Into<Spot<'a>>);
    /// The pointer moves there with no button held.
    fn hover<'a>(&mut self, at: impl Into<Spot<'a>>);
    /// Clicks the element (focusing it), then types `text` into the focus.
    fn type_in<'a>(&mut self, at: impl Into<Spot<'a>>, text: &str);
    /// Playwright's `locator.fill`: sets the whole value of the text field
    /// `selector` names (a gpui-kit `Input`, `Textarea`, `Editor`, or
    /// `OtpInput` drawn in that element). For editor-backed fields it clicks
    /// the field, presses select-all, then hands `text` to the focused field's
    /// input handler in one call, so the field reports one change, with the
    /// final value. For `OtpInput`, it clicks a cell to focus, clears any
    /// existing digits via `backspace`, and enters each digit via keystrokes.
    /// `""` clears the field (no event when it is empty already and observable).
    /// Nothing is written behind the view: a view that ignores its field sees
    /// nothing.
    ///
    /// Panics when the selector isn't drawn (as every verb), when it names
    /// no text field or more than one, and when the field can't be edited,
    /// each with its own message: disabled (before any click, as
    /// Playwright's "element is not enabled"), under something else (the
    /// click doesn't focus it), read-only (its value stays), or, for an
    /// `OtpInput`, disabled (it refuses keystrokes) or given invalid input
    /// (non-digits or longer than its length). A field that exposes no value
    /// (a password) can't be checked for read-only, nor known to be empty.
    fn fill(&mut self, selector: &str, text: &str);
    /// Keystrokes, GPUI's syntax: `"cmd-alt-g"`, `"tab space"`.
    fn press(&mut self, keystrokes: &str);
    /// A left-button drag: down at `from`, four moves to `to` (past any
    /// drag threshold), up at `to`.
    fn drag<'a, 'b>(&mut self, from: impl Into<Spot<'a>>, to: impl Into<Spot<'b>>);
    /// The left button goes down there (a drag's first step).
    fn pointer_down<'a>(&mut self, at: impl Into<Spot<'a>>);
    /// The pointer moves there with the left button held.
    fn pointer_move<'a>(&mut self, at: impl Into<Spot<'a>>);
    /// The left button comes up there.
    fn pointer_up<'a>(&mut self, at: impl Into<Spot<'a>>);

    /// Settles and checks `pred` until it answers, moving the test clock on
    /// by [`WAIT_STEP`] between checks; panics with `what` once `limit` of
    /// test time passed.
    fn wait_until<R: Outcome>(
        &mut self,
        what: &str,
        limit: Duration,
        pred: impl FnMut(&mut Self) -> R,
    ) -> R::Value;
    /// [`Drive::wait_until`] on the wall clock, sleeping [`REAL_WAIT_STEP`]
    /// between checks: for live tests, whose engine works on its own
    /// threads.
    fn wait_until_real<R: Outcome>(
        &mut self,
        what: &str,
        limit: Duration,
        pred: impl FnMut(&mut Self) -> R,
    ) -> R::Value;

    /// The bounds of the unique element drawn with AccessKit `role` and
    /// accessible name matching `name` (Playwright's `getByRole`). Panics
    /// when none or more than one matches.
    fn role_bounds<'a>(&mut self, role: Role, name: impl Into<Name<'a>>) -> Bounds<Pixels>;
    /// [`Drive::role_bounds`], returning `None` when none is drawn (still
    /// panicking on ambiguity).
    fn try_role_bounds<'a>(
        &mut self,
        role: Role,
        name: impl Into<Name<'a>>,
    ) -> Option<Bounds<Pixels>>;
    /// Whether an element with `role` and accessible `name` is drawn.
    fn has_role<'a>(&mut self, role: Role, name: impl Into<Name<'a>>) -> bool;
    /// How many drawn elements match `(role, name)`.
    fn role_count<'a>(&mut self, role: Role, name: impl Into<Name<'a>>) -> usize;
    /// Left-clicks the element with `role` and accessible `name`.
    fn click_role<'a>(&mut self, role: Role, name: impl Into<Name<'a>>);
    /// [`Drive::role_bounds`] scoped inside `within` (Playwright's
    /// `locator.getByRole(role, { name })`).
    fn role_bounds_in<'a>(
        &mut self,
        within: &str,
        role: Role,
        name: impl Into<Name<'a>>,
    ) -> Bounds<Pixels>;
    /// [`Drive::try_role_bounds`] scoped inside `within`.
    fn try_role_bounds_in<'a>(
        &mut self,
        within: &str,
        role: Role,
        name: impl Into<Name<'a>>,
    ) -> Option<Bounds<Pixels>>;
    /// Whether an element with `role` and accessible `name` is drawn inside
    /// `within`.
    fn has_role_in<'a>(&mut self, within: &str, role: Role, name: impl Into<Name<'a>>) -> bool;
    /// Left-clicks the element with `role` and accessible `name` inside
    /// `within`.
    fn click_role_in<'a>(&mut self, within: &str, role: Role, name: impl Into<Name<'a>>);
    /// Waits on the wall clock until an element with `role` and `name` is
    /// drawn.
    fn wait_role<'a>(&mut self, role: Role, name: impl Into<Name<'a>>, limit: Duration);

    /// The bounds of the unique element drawn with accessible label matching
    /// `name` (Playwright's `getByLabel`). Panics when none or more than one
    /// matches.
    fn label_bounds<'a>(&mut self, name: impl Into<Name<'a>>) -> Bounds<Pixels>;
    /// [`Drive::label_bounds`], returning `None` when none is drawn (still
    /// panicking on ambiguity).
    fn try_label_bounds<'a>(&mut self, name: impl Into<Name<'a>>) -> Option<Bounds<Pixels>>;
    /// Whether an element with accessible label matching `name` is drawn.
    fn has_label<'a>(&mut self, name: impl Into<Name<'a>>) -> bool;
    /// Left-clicks the element with accessible label matching `name`.
    fn click_label<'a>(&mut self, name: impl Into<Name<'a>>);
    /// Playwright's `getByLabel(name).fill(text)`: fills the unique drawn
    /// text field (`Input` / `Textarea` / `Editor`, or an `OtpInput` inside a
    /// uniquely labeled container) whose accessible label matches `name`, with
    /// the same focus and read-only checks as [`Drive::fill`].
    fn fill_label<'a>(&mut self, name: impl Into<Name<'a>>, text: &str);
    /// The current value of the text field whose accessible label matches
    /// `name`.
    fn field_value_by_label<'a>(&mut self, name: impl Into<Name<'a>>) -> Option<String>;
    /// Waits on the wall clock until an element labeled `name` is drawn.
    fn wait_label<'a>(&mut self, name: impl Into<Name<'a>>, limit: Duration);
}

/// What a lookup found.
enum Found {
    None,
    One(Bounds<Pixels>),
    Many(Vec<String>),
}

fn find(cx: &mut VisualTestContext, r: &Resolved) -> Found {
    let mut hits: Vec<(String, Bounds<Pixels>)> = Vec::new();
    for s in r.target.probes() {
        if let Some(b) = cx.debug_bounds(intern(&s)) {
            hits.push((s, b));
        }
    }
    match hits.len() {
        0 => Found::None,
        1 => Found::One(hits[0].1),
        _ => Found::Many(hits.into_iter().map(|(s, _)| s).collect()),
    }
}

/// The selectors the sources define that this frame drew.
pub fn drawn_now(cx: &mut VisualTestContext) -> Vec<String> {
    Registry::global()
        .candidates(select::FAMILY_MAX)
        .into_iter()
        .filter(|s| cx.debug_bounds(intern(s)).is_some())
        .collect()
}

fn ambiguous(r: &Resolved, hits: &[String]) -> ! {
    panic!(
        "{r} is ambiguous: {} elements drawn ({}). Name one, or ask for members()",
        hits.len(),
        hits.join(", ")
    )
}

fn missing(cx: &mut VisualTestContext, r: &Resolved) -> ! {
    let drawn = drawn_now(cx);
    let what = match &r.target {
        Target::One(_) => "isn't drawn",
        Target::Family(_) => "has no member drawn",
    };
    panic!(
        "{r} {what}. Drawn now ({}): {}",
        drawn.len(),
        drawn.join(", ")
    )
}

impl Drive for VisualTestContext {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.run_until_parked();
            self.update(|window, cx| {
                text::begin_frame(window);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.run_until_parked();
    }

    fn advance(&mut self, by: Duration) {
        self.executor().advance_clock(by);
        self.settle();
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let r = resolve(selector);
        match find(self, &r) {
            Found::One(b) => b,
            Found::Many(hits) => ambiguous(&r, &hits),
            Found::None => missing(self, &r),
        }
    }

    fn try_bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        let r = resolve(selector);
        match find(self, &r) {
            Found::One(b) => Some(b),
            Found::Many(hits) => ambiguous(&r, &hits),
            Found::None => None,
        }
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.try_bounds(selector).is_some()
    }

    fn hidden(&mut self, selector: &str) -> bool {
        self.try_bounds(selector).is_none()
    }

    fn members(&mut self, selector: &str) -> Vec<String> {
        resolve(selector)
            .target
            .probes()
            .into_iter()
            .filter(|s| self.debug_bounds(intern(s)).is_some())
            .collect()
    }

    fn count(&mut self, selector: &str) -> usize {
        self.members(selector).len()
    }

    fn drawn_texts(&mut self, selector: &str) -> Vec<String> {
        let within = self.bounds(selector);
        text::texts_in(self, within)
    }

    fn drawn_text(&mut self, selector: &str) -> String {
        self.drawn_texts(selector).join("\n")
    }

    fn contains_text(&mut self, selector: &str, needle: &str) -> bool {
        self.drawn_text(selector).contains(needle)
    }

    fn field_value(&mut self, selector: &str) -> Option<String> {
        let r = resolve(selector);
        let within = match find(self, &r) {
            Found::One(b) => b,
            Found::Many(hits) => ambiguous(&r, &hits),
            Found::None => missing(self, &r),
        };
        let mut fields = fields_in(self, within);
        match fields.len() {
            1 => fields.remove(0).value,
            0 => match field::try_read_otp(self, within) {
                Some(val) => val,
                None => panic!("{r} can't be read: no text field is drawn in it"),
            },
            n => panic!("{r} can't be read: {n} text fields are drawn in it. Name one"),
        }
    }

    fn click<'a>(&mut self, at: impl Into<Spot<'a>>) {
        let p = spot(self, at.into());
        self.simulate_click(p, Modifiers::none());
        self.settle();
    }

    fn right_click<'a>(&mut self, at: impl Into<Spot<'a>>) {
        let p = spot(self, at.into());
        self.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
        self.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
        self.settle();
    }

    fn double_click<'a>(&mut self, at: impl Into<Spot<'a>>) {
        let p = spot(self, at.into());
        for click_count in [1, 2] {
            self.simulate_event(MouseDownEvent {
                position: p,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count,
                first_mouse: false,
            });
            self.simulate_event(MouseUpEvent {
                position: p,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count,
            });
        }
        self.settle();
    }

    fn hover<'a>(&mut self, at: impl Into<Spot<'a>>) {
        let p = spot(self, at.into());
        self.simulate_mouse_move(p, None, Modifiers::none());
        self.settle();
    }

    fn type_in<'a>(&mut self, at: impl Into<Spot<'a>>, text: &str) {
        self.click(at);
        self.simulate_input(text);
        self.settle();
    }

    fn fill(&mut self, selector: &str, text: &str) {
        let r = resolve(selector);
        let desc = r.to_string();
        let within = match find(self, &r) {
            Found::One(b) => b,
            Found::Many(hits) => ambiguous(&r, &hits),
            Found::None => missing(self, &r),
        };
        let fields = fields_in(self, within);
        match fields.len() {
            1 => fill_inner(self, &desc, |cx| field_of(cx, &r, "can't be filled"), text),
            0 => {
                if !field::try_fill_otp(self, within, &desc, text) {
                    panic!("{r} can't be filled: no text field is drawn in it");
                }
            }
            n => panic!("{r} can't be filled: {n} text fields are drawn in it. Name one"),
        }
    }

    fn press(&mut self, keystrokes: &str) {
        self.simulate_keystrokes(keystrokes);
        self.settle();
    }

    fn drag<'a, 'b>(&mut self, from: impl Into<Spot<'a>>, to: impl Into<Spot<'b>>) {
        let a = spot(self, from.into());
        let b = spot(self, to.into());
        self.pointer_down(a);
        for k in [0.25, 0.5, 0.75, 1.0] {
            self.pointer_move(point(a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k));
        }
        self.pointer_up(b);
    }

    fn pointer_down<'a>(&mut self, at: impl Into<Spot<'a>>) {
        let p = spot(self, at.into());
        self.simulate_mouse_down(p, MouseButton::Left, Modifiers::none());
        self.settle();
    }

    fn pointer_move<'a>(&mut self, at: impl Into<Spot<'a>>) {
        let p = spot(self, at.into());
        self.simulate_mouse_move(p, Some(MouseButton::Left), Modifiers::none());
        self.settle();
    }

    fn pointer_up<'a>(&mut self, at: impl Into<Spot<'a>>) {
        let p = spot(self, at.into());
        self.simulate_mouse_up(p, MouseButton::Left, Modifiers::none());
        self.settle();
    }

    fn wait_until<R: Outcome>(
        &mut self,
        what: &str,
        limit: Duration,
        mut pred: impl FnMut(&mut Self) -> R,
    ) -> R::Value {
        let mut waited = Duration::ZERO;
        loop {
            self.settle();
            if let Some(v) = pred(self).ready() {
                return v;
            }
            assert!(
                waited < limit,
                "timed out after {limit:?} (test clock) waiting for {what}"
            );
            self.executor().advance_clock(WAIT_STEP);
            waited += WAIT_STEP;
        }
    }

    fn wait_until_real<R: Outcome>(
        &mut self,
        what: &str,
        limit: Duration,
        mut pred: impl FnMut(&mut Self) -> R,
    ) -> R::Value {
        let t0 = Instant::now();
        loop {
            self.settle();
            if let Some(v) = pred(self).ready() {
                return v;
            }
            assert!(
                t0.elapsed() < limit,
                "timed out after {limit:?} waiting for {what}"
            );
            std::thread::sleep(REAL_WAIT_STEP);
        }
    }

    fn role_bounds<'a>(&mut self, role: Role, name: impl Into<Name<'a>>) -> Bounds<Pixels> {
        a11y::role_bounds(self, role, name.into())
    }

    fn try_role_bounds<'a>(
        &mut self,
        role: Role,
        name: impl Into<Name<'a>>,
    ) -> Option<Bounds<Pixels>> {
        a11y::try_role_bounds(self, role, name.into())
    }

    fn has_role<'a>(&mut self, role: Role, name: impl Into<Name<'a>>) -> bool {
        a11y::try_role_bounds(self, role, name.into()).is_some()
    }

    fn role_count<'a>(&mut self, role: Role, name: impl Into<Name<'a>>) -> usize {
        a11y::find_role(self, role, name.into()).len()
    }

    fn click_role<'a>(&mut self, role: Role, name: impl Into<Name<'a>>) {
        let p = a11y::role_bounds(self, role, name.into()).center();
        self.click(p);
    }

    fn role_bounds_in<'a>(
        &mut self,
        within: &str,
        role: Role,
        name: impl Into<Name<'a>>,
    ) -> Bounds<Pixels> {
        let b = self.bounds(within);
        a11y::role_bounds_within(self, Some((within, b)), role, name.into())
    }

    fn try_role_bounds_in<'a>(
        &mut self,
        within: &str,
        role: Role,
        name: impl Into<Name<'a>>,
    ) -> Option<Bounds<Pixels>> {
        let b = self.bounds(within);
        a11y::try_role_bounds_within(self, Some((within, b)), role, name.into())
    }

    fn has_role_in<'a>(&mut self, within: &str, role: Role, name: impl Into<Name<'a>>) -> bool {
        self.try_role_bounds_in(within, role, name).is_some()
    }

    fn click_role_in<'a>(&mut self, within: &str, role: Role, name: impl Into<Name<'a>>) {
        let p = self.role_bounds_in(within, role, name).center();
        self.click(p);
    }

    fn wait_role<'a>(&mut self, role: Role, name: impl Into<Name<'a>>, limit: Duration) {
        let name = name.into();
        let what = format!("Role::{role:?} named {name}");
        self.wait_until_real(&what, limit, |cx| cx.has_role(role, name));
    }

    fn label_bounds<'a>(&mut self, name: impl Into<Name<'a>>) -> Bounds<Pixels> {
        a11y::label_bounds(self, name.into())
    }

    fn try_label_bounds<'a>(&mut self, name: impl Into<Name<'a>>) -> Option<Bounds<Pixels>> {
        a11y::try_label_bounds(self, name.into())
    }

    fn has_label<'a>(&mut self, name: impl Into<Name<'a>>) -> bool {
        a11y::try_label_bounds(self, name.into()).is_some()
    }

    fn click_label<'a>(&mut self, name: impl Into<Name<'a>>) {
        let p = a11y::label_bounds(self, name.into()).center();
        self.click(p);
    }

    fn fill_label<'a>(&mut self, name: impl Into<Name<'a>>, text: &str) {
        let name = name.into();
        let desc = format!("text field labeled {name}");
        match field::lookup_label(self, name, "can't be filled") {
            LabelField::Editor(_) => {
                fill_inner(
                    self,
                    &desc,
                    |cx| field_by_label(cx, name, "can't be filled"),
                    text,
                );
            }
            LabelField::Container { bounds, all_labels } => {
                if !field::try_fill_otp(self, bounds, &desc, text) {
                    panic!(
                        "text field labeled {name} can't be filled: no matching text field is drawn. \
                         Drawn text fields ({}): {}",
                        all_labels.len(),
                        all_labels.join(", ")
                    );
                }
            }
        }
    }

    fn field_value_by_label<'a>(&mut self, name: impl Into<Name<'a>>) -> Option<String> {
        let name = name.into();
        match field::lookup_label(self, name, "can't be read") {
            LabelField::Editor(f) => f.value,
            LabelField::Container { bounds, all_labels } => {
                match field::try_read_otp(self, bounds) {
                    Some(val) => val,
                    None => panic!(
                        "text field labeled {name} can't be read: no matching text field is drawn. \
                         Drawn text fields ({}): {}",
                        all_labels.len(),
                        all_labels.join(", ")
                    ),
                }
            }
        }
    }

    fn wait_label<'a>(&mut self, name: impl Into<Name<'a>>, limit: Duration) {
        let name = name.into();
        let what = format!("element labeled {name}");
        self.wait_until_real(&what, limit, |cx| cx.has_label(name));
    }
}

fn fill_inner(
    cx: &mut VisualTestContext,
    desc: &str,
    mut lookup: impl FnMut(&mut VisualTestContext) -> Field,
    text: &str,
) {
    let field = lookup(cx);
    // A disabled field is refused untouched, as Playwright's `fill` waits
    // for an enabled one: no click, so the focus stays where it was.
    assert!(
        !field.disabled,
        "{desc} can't be filled: the field is disabled"
    );
    cx.click(field.bounds.center());
    let field = lookup(cx);
    assert!(
        field.focused,
        "{desc} can't be filled: the click didn't focus the field \
         (is something drawn over it?)"
    );
    let before = field.value;
    if text.is_empty() && before.as_deref() == Some("") {
        // Nothing to clear: no input event, as in a browser.
        return;
    }
    // Select-all through the keymap, as the person's own chord.
    let (modifiers, chord) = if cfg!(target_os = "macos") {
        (Modifiers::command(), "cmd-a")
    } else {
        (Modifiers::control(), "ctrl-a")
    };
    let select_all = Keystroke {
        modifiers,
        key: "a".into(),
        key_char: None,
    };
    let selected = cx.update(|window, cx| window.dispatch_keystroke(select_all, cx));
    assert!(
        selected,
        "{desc} can't be filled: the field didn't take select-all ({chord}). \
         Was `gpui_kit::init` run?"
    );
    // One text insertion over the selection: no key (nothing for the
    // keymap to match), the whole text for the field's input handler,
    // which is what a paste or an input method's commit hands it.
    let insert = Keystroke {
        modifiers: Modifiers::none(),
        key: String::new(),
        key_char: Some(text.to_owned()),
    };
    let taken = cx.update(|window, cx| window.dispatch_keystroke(insert, cx));
    assert!(
        taken,
        "{desc} can't be filled: no input handler took the text"
    );
    cx.settle();
    let after = lookup(cx).value;
    if let (Some(before), Some(after)) = (before, after) {
        assert!(
            after != before || after == text,
            "{desc} can't be filled: the field is read-only (its value is still {before:?})"
        );
    }
}

/// The one text field `r` names: drawn in its element. Panics when the
/// selector isn't drawn (as [`Drive::bounds`]), or names none or several.
fn field_of(cx: &mut VisualTestContext, r: &Resolved, why: &str) -> Field {
    let within = match find(cx, r) {
        Found::One(b) => b,
        Found::Many(hits) => ambiguous(r, &hits),
        Found::None => missing(cx, r),
    };
    let mut fields = fields_in(cx, within);
    match fields.len() {
        1 => fields.remove(0),
        0 => panic!("{r} {why}: no text field is drawn in it"),
        n => panic!("{r} {why}: {n} text fields are drawn in it. Name one"),
    }
}

fn spot(cx: &mut VisualTestContext, at: Spot<'_>) -> Point<Pixels> {
    match at {
        Spot::Sel(s) => cx.bounds(s).center(),
        Spot::At(p) => p,
    }
}
