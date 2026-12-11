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
//! - **Waits**: [`Drive::wait_until`] on the test clock, for views over
//!   fixtures; [`Drive::wait_until_real`] on the wall clock, for the live
//!   tests whose engine runs on its own threads.
//! - **Role and name queries**: [`kit`] re-exports gpui-kit's test API for
//!   elements registered with `.test_support()`; `claudius_a11y::probe`
//!   reads the others' AccessKit nodes.

pub mod alias;
pub mod kit;
pub mod registry;
pub mod select;

use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    Render, Size, TestAppContext, TestDispatcher, VisualTestContext, Window, point,
};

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
}

fn spot(cx: &mut VisualTestContext, at: Spot<'_>) -> Point<Pixels> {
    match at {
        Spot::Sel(s) => cx.bounds(s).center(),
        Spot::At(p) => p,
    }
}
