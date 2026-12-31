//! Chromium's keyboard-focusable scrollers (U22k2d1b).
//!
//! Chromium (since 130; the desktop TS runs in Electron 42's) makes a
//! scroll container that overflows and holds nothing keyboard-focusable a
//! Tab stop, whose keys scroll it. No GPUI scroller is one, so a page opts
//! in with [`crate::A11yExtra::keyboard_scroll`] on the scrolling element:
//!
//! ```ignore
//! div().id("raw").overflow_y_scroll().a11y().keyboard_scroll(ring)
//! div().id("pane").overflow_y_scroll().scroll_focus_into_view(&h).keyboard_scroll(ring)
//! ```
//!
//! Measured in Chromium 147 (`rust/scripts/keyboard-scrollers-golden.mjs`,
//! replayed by `tests/scroller.rs`):
//!
//! - **A stop** when a way it scrolls (`overflow: auto` / `scroll` on that
//!   axis; never `hidden`) overflows, by any amount (0.02 px does), and
//!   nothing inside it is a stop: no
//!   control, no field, no scroller that is one itself. A `disabled` button
//!   or a `tabindex="-1"` child leaves it one. It stops being one as soon as
//!   it fits or gains a control (the focus then leaves it, to the body);
//!   both ways count, so a box that only overflows sideways is one too.
//! - **Its keys** (on each press, held repeats too), from wherever it is:
//!   ArrowDown / ArrowUp and ArrowRight / ArrowLeft 40 px; PageDown /
//!   PageUp, Space / Shift-Space and Option-ArrowDown / Option-ArrowUp a
//!   page, [`page_step`]; Home / End and Command-ArrowUp / Command-ArrowDown
//!   to the start / the end; vertically only, so a box that only scrolls
//!   sideways moves on the arrows across alone. Any other modifier (Shift
//!   with an arrow, Page or Home / End, Control, Option or Command with the
//!   others) and Enter scroll nothing. A key on a box that can't move that
//!   way goes on to the scroller around it ([`crate::FocusScroll`]'s areas
//!   here), which moves by its own page; a box that moves less than the
//!   step stops there.
//! - **The motion** (U22k2d1m13): the scroll eases there in 150 ms
//!   whatever the distance (Chromium's ease-in-out, cubic-bezier(0.42, 0,
//!   0.58, 1), from the next frame); a key while it moves aims from where the
//!   scroll is going, so keys pressed at once add up, up to the box's end,
//!   and a key the box's destination can't take goes on to the scroller
//!   around it.
//! - **The ring**: `:focus-visible`'s default outline (`auto 1px`), here
//!   the toolkit's [`crate::Ring`], as for a button with no ring of its
//!   own ([`crate::press`]).
//! - **The node**: role `generic` (AXGroup on macOS), named while it holds
//!   the focus by the text inside it (below its fold too, as it is now;
//!   white space collapsed; the first 100 accessibility nodes), unless it
//!   has a label (U22k2d1m10).
//! - **A click** (U22k2d1m11) doesn't focus it, nor keep the focus on it
//!   when it had it: the body takes the focus, the keys then scroll the box
//!   the press was in (and the scrollers around it) until another press,
//!   while no element has the focus, and Tab goes on from just after the
//!   box, Shift-Tab to it. A press between boxes sends the keys to the
//!   scroller it was in, one outside every scroller to none; either
//!   button, also a press dragged out of the box.
//!
//! What GPUI does instead:
//! - a press in it (any button) goes on to the focusable element around it
//!   (the box doesn't take the press's focus: vendored gpui-pre's
//!   `focus_on_mouse_down(false)`), the page's root in the app, which plays
//!   the body; the box sets GPUI's Tab start just after itself
//!   (`Window::set_focus_start`, on T07b2d6b's place). The keys nothing
//!   takes while no Tab stop has the focus go to the last area pressed: a
//!   keystroke observer, so after every element's own keys and the
//!   window's bindings, as Chromium's default action. The press is the
//!   innermost toolkit scroll area's (a [`crate::FocusScroll`] area or a
//!   keyboard scroller), as long as a frame draws it. A press between boxes
//!   leaves GPUI's Tab start where it was (the page's root after its
//!   focus), not at the place pressed: GPUI knows no place in the Tab order
//!   for a point outside every stop;
//! - the node is a [`gpui_kit::Role::Group`] (AXGroup too: GPUI drops a
//!   `GenericContainer`, `div.rs` ~1955); its name is the text laid out
//!   inside it (`Window::collect_text`: GPUI's text elements and the
//!   theme's own), the first [`NAME_PIECES`] pieces, each piece apart (two
//!   inline runs with nothing between them are joined in Chromium); text
//!   a virtual list doesn't lay out isn't in it; GPUI has no `aria-hidden`;
//! - a box's page is its height (Chromium's client height leaves out a
//!   border and a classic scrollbar), as GPUI lays it out on the device's
//!   pixels: a box 263.4 px tall is 263.5 at 2x, a page of 231 px where
//!   Chromium's 263 px client height pages 230, and a box that overflows by
//!   less than half a device pixel (0.02 px) doesn't;
//! - when it stops being a stop while it holds the focus, GPUI drops the
//!   focus (the element no longer tracks it): the window's focus-lost
//!   fallback takes it, the shell's root in the app, as Chromium's body;
//! - GPUI registers Tab stops during paint. Each box checks the stops
//!   painted inside it, excluding itself and any that isn't a Tab stop
//!   (`tab_stop(false)`, Chromium's negative `tabindex`), including bare
//!   controls and cached paint (U22k2d1m9, vendored gpui-pre's
//!   `Window::has_tab_stop_since`). Nested boxes settle from the inside
//!   out as each change requests another frame;
//! - the chain goes on only through the scroll areas the toolkit knows
//!   ([`crate::FocusScroll::scroll_focus_into_view`] and other keyboard
//!   scrollers).
//!
//! Whether it is a stop is decided as the element is built, from the last
//! frame; a frame that finds otherwise asks for another one at once, so
//! the window draws it before the next key reaches it (gpui-pre
//! `window.rs` ~6294).

use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gpui_kit::{
    App, ElementId, FocusHandle, Global, KeyDownEvent, KeyUpEvent, Keystroke, KeystrokeEvent,
    Pixels, ScrollHandle, Subscription, Window, WindowId, point, px,
};

use crate::scroll::{Area, AreaState, Axes};

/// The arrows' step, in px (Blink's `kPixelsPerLineStep`).
pub const LINE: f32 = 40.;

/// The least share of the box a page scrolls (Blink's
/// `kMinFractionToStepWhenPaging`).
const PAGE_FRACTION: f32 = 0.875;

/// The most of the box a page keeps in view (`ScrollbarThemeMac`'s
/// `MaxOverlapBetweenPages`).
const PAGE_OVERLAP: f32 = 40.;

/// A page in a box `length` px long, Chromium's `ScrollableArea::PageStep`
/// on macOS: 87.5% of it, or all but 40 px when that is more (a box over
/// 320 px), at least 1 px; `length` rounded to the whole pixel, as the
/// client height is.
pub fn page_step(length: Pixels) -> Pixels {
    let length = f32::from(length).round();
    px((length * PAGE_FRACTION)
        .trunc()
        .max(length - PAGE_OVERLAP)
        .max(1.))
}

/// Whether a box whose scroll reaches `max` px overflows: by any amount,
/// as in Chromium (0.02 px makes a stop), past a float's noise. GPUI lays
/// a box out on the device's pixels, so the least it overflows by is one
/// of them.
pub(crate) fn overflows(max: Pixels) -> bool {
    max > px(0.01)
}

/// The most text pieces a keyboard scroller's name takes from its
/// contents: Chromium stops computing a name from contents after 100
/// accessibility nodes, and a line of text in a block of its own is two
/// (measured: 50 of 2,000 `<div>` lines).
pub const NAME_PIECES: usize = 50;

/// A focused keyboard scroller's name from the text laid out inside it
/// (`Window::collect_text`), as Chromium's: the first [`NAME_PIECES`]
/// pieces apart, each run of white space one space, none at the ends;
/// `None` for no text.
pub fn name_from_contents(text: &[gpui_kit::SharedString]) -> Option<String> {
    let name = text
        .iter()
        .take(NAME_PIECES)
        .flat_map(|t| t.split_whitespace())
        .collect::<Vec<_>>()
        .join(" ");
    (!name.is_empty()).then_some(name)
}

/// The way a key scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

/// How far a key scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// [`LINE`].
    Line,
    /// [`page_step`].
    Page,
    /// To the start or the end.
    Edge,
}

/// What a key does to a focused keyboard scroller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyScroll {
    pub axis: Axis,
    /// Down or right; up or left when `false`.
    pub forward: bool,
    pub step: Step,
}

/// What `keystroke` does to a focused keyboard scroller, as Chromium's
/// macOS keys (see the [module docs](self)); `None` for a key it leaves.
/// The `fn` flag macOS sets on the arrows and the Page / Home / End keys
/// is ignored.
pub fn key_scroll(keystroke: &Keystroke) -> Option<KeyScroll> {
    let m = &keystroke.modifiers;
    let (shift, alt, cmd) = (m.shift, m.alt, m.platform);
    if m.control || u8::from(shift) + u8::from(alt) + u8::from(cmd) > 1 {
        return None;
    }
    let by = |axis, forward, step| {
        Some(KeyScroll {
            axis,
            forward,
            step,
        })
    };
    match (keystroke.key.as_str(), shift, alt, cmd) {
        ("down", false, false, false) => by(Axis::Y, true, Step::Line),
        ("up", false, false, false) => by(Axis::Y, false, Step::Line),
        ("right", false, false, false) => by(Axis::X, true, Step::Line),
        ("left", false, false, false) => by(Axis::X, false, Step::Line),
        ("pagedown", false, false, false) | ("space", false, false, false) => {
            by(Axis::Y, true, Step::Page)
        }
        ("pageup", false, false, false) | ("space", true, false, false) => {
            by(Axis::Y, false, Step::Page)
        }
        ("down", false, true, false) => by(Axis::Y, true, Step::Page),
        ("up", false, true, false) => by(Axis::Y, false, Step::Page),
        ("end", false, false, false) | ("down", false, false, true) => {
            by(Axis::Y, true, Step::Edge)
        }
        ("home", false, false, false) | ("up", false, false, true) => {
            by(Axis::Y, false, Step::Edge)
        }
        _ => None,
    }
}

/// How long a keyboard scroll takes, however far it goes (cc's
/// `ScrollOffsetAnimationCurve` with `DurationBehavior::kConstant`: 9
/// frames at 60 Hz), measured.
pub const GLIDE: Duration = Duration::from_millis(150);

/// The x of the ease-in-out's control points (cc's
/// `kEaseInOutControlPoint1X` / `kEaseInOutControlPoint2X`; their y are 0
/// and 1), measured.
pub const EASE_X1: f32 = 0.42;
pub const EASE_X2: f32 = 0.58;

/// A cubic Bezier's coordinate at `u`, from its inner control points.
fn bezier(u: f32, p1: f32, p2: f32) -> f32 {
    let v = 1. - u;
    3. * v * v * u * p1 + 3. * v * u * u * p2 + u * u * u
}

/// Its derivative.
fn bezier_slope(u: f32, p1: f32, p2: f32) -> f32 {
    let v = 1. - u;
    3. * v * v * p1 + 6. * v * u * (p2 - p1) + 3. * u * u * (1. - p2)
}

/// The curve's parameter where its x is `t`.
fn solve(t: f32) -> f32 {
    let (mut lo, mut hi) = (0f32, 1f32);
    let mut u = t;
    for _ in 0..12 {
        let x = bezier(u, EASE_X1, EASE_X2) - t;
        if x.abs() < 1e-6 {
            return u;
        }
        if x > 0. {
            hi = u;
        } else {
            lo = u;
        }
        let d = bezier_slope(u, EASE_X1, EASE_X2);
        let next = u - x / d;
        u = if d.abs() > 1e-6 && next > lo && next < hi {
            next
        } else {
            (lo + hi) / 2.
        };
    }
    u
}

/// How far along a keyboard scroll is at `t` (0 to 1 of [`GLIDE`]): cc's
/// ease-in-out, whose first control point is raised to `slope` (the curve's
/// slope at its start, `EaseInOutWithInitialSlope`) when a key retargets a
/// scroll that is moving.
pub fn ease(t: f32, slope: f32) -> f32 {
    if t <= 0. {
        return 0.;
    }
    if t >= 1. {
        return 1.;
    }
    bezier(solve(t), EASE_X1 * slope, 1.)
}

/// The curve's slope at `t` (progress per share of [`GLIDE`]).
fn ease_slope(t: f32, slope: f32) -> f32 {
    if !(0. ..1.).contains(&t) {
        return 0.;
    }
    let u = solve(t);
    let dx = bezier_slope(u, EASE_X1, EASE_X2);
    if dx.abs() < 1e-6 {
        return 0.;
    }
    bezier_slope(u, EASE_X1 * slope, 1.) / dx
}

/// A keyboard scroll in progress on one axis.
#[derive(Clone, Copy, Debug)]
struct Motion {
    from: f32,
    to: f32,
    start: Instant,
    slope: f32,
    /// The offset it last set: one that differs was moved by something
    /// else (the wheel, Tab's reveal, the page), which ends it.
    wrote: f32,
}

impl Motion {
    fn progress(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.start).as_secs_f32() / GLIDE.as_secs_f32()
    }

    /// Its speed at `now`, in px per [`GLIDE`].
    fn speed(&self, now: Instant) -> f32 {
        (self.to - self.from) * ease_slope(self.progress(now), self.slope)
    }
}

/// A scroll area's keyboard scrolling in progress (U22k2d1m13), as
/// Chromium animates it (measured in Chromium 147 by
/// `rust/scripts/keyboard-scrollers-golden.mjs`): a key aims at its
/// destination from where the last key aimed (so repeated keys add up),
/// clamped to the area's range, and the area eases there in [`GLIDE`],
/// from the next frame on. A key while it moves starts a new ease from
/// where it is, at the speed it has. Something else moving the area (the
/// wheel, Tab's reveal) ends it.
#[derive(Debug, Default)]
pub(crate) struct Glide {
    x: Cell<Option<Motion>>,
    y: Cell<Option<Motion>>,
}

impl Glide {
    fn cell(&self, axis: Axis) -> &Cell<Option<Motion>> {
        match axis {
            Axis::X => &self.x,
            Axis::Y => &self.y,
        }
    }

    /// The scroll in progress on `axis`, which is at `at`.
    fn motion(&self, axis: Axis, at: f32) -> Option<Motion> {
        self.cell(axis)
            .get()
            .filter(|m| (at - m.wrote).abs() < 0.01)
    }

    /// Where the scroll on `axis` (at `at`) is going: `at` when none is.
    fn destination(&self, axis: Axis, at: f32) -> f32 {
        self.motion(axis, at).map_or(at, |m| m.to)
    }

    /// Whether a scroll is in progress.
    pub(crate) fn moving(&self) -> bool {
        self.x.get().is_some() || self.y.get().is_some()
    }

    /// Starts the scroll on `axis` from `at` to `to` at `now`.
    fn aim(&self, axis: Axis, at: f32, to: f32, now: Instant) {
        let distance = to - at;
        let slope = match self.motion(axis, at) {
            Some(m) if distance.abs() > 0.01 => {
                // Keep its speed; never back away from `to`, never past it
                // (a first control point above 1 overshoots).
                (m.speed(now) / distance).clamp(0., 1. / EASE_X1)
            }
            _ => 0.,
        };
        self.cell(axis).set(Some(Motion {
            from: at,
            to,
            start: now,
            slope,
            wrote: at,
        }));
    }

    /// The area's content grew by `by` px above what it shows, and its
    /// offset was moved as much (GF633): the scroll in progress goes on
    /// from there, to where it was going.
    pub(crate) fn shift_down(&self, by: f32) {
        if let Some(m) = self.y.get() {
            self.y.set(Some(Motion {
                from: m.from + by,
                to: m.to + by,
                wrote: m.wrote + by,
                ..m
            }));
        }
    }

    /// Moves `handle` as far as its scrolls have come at `now`: whether one
    /// is still in progress. Call it before the area lays its content out
    /// for the frame (its prepaint).
    pub(crate) fn step(&self, handle: &ScrollHandle, now: Instant) -> bool {
        if !self.moving() {
            return false;
        }
        let offset = handle.offset();
        let max = handle.max_offset();
        let mut at = [-f32::from(offset.x), -f32::from(offset.y)];
        let mut going = false;
        for (i, (axis, max)) in [(Axis::X, max.x), (Axis::Y, max.y)].into_iter().enumerate() {
            let cell = self.cell(axis);
            let Some(mut m) = cell.get() else { continue };
            if (at[i] - m.wrote).abs() >= 0.01 {
                cell.set(None);
                continue;
            }
            let t = m.progress(now);
            let to = m.from + (m.to - m.from) * ease(t, m.slope);
            at[i] = to.clamp(0., f32::from(max).max(0.));
            m.wrote = at[i];
            if t >= 1. {
                cell.set(None);
            } else {
                cell.set(Some(m));
                going = true;
            }
        }
        let to = point(px(-at[0]), px(-at[1]));
        if to != offset {
            handle.set_offset(to);
        }
        going
    }
}

/// Aims `handle`'s area (scrolling the ways `axes` says) by `key`, from
/// where its scroll in progress is going: `true` when that moved.
fn move_by(key: KeyScroll, handle: &ScrollHandle, axes: Axes, glide: &Glide, now: Instant) -> bool {
    let max = handle.max_offset();
    let offset = handle.offset();
    let view = handle.bounds().size;
    let (on, max, at, length) = match key.axis {
        Axis::X => (axes.x, max.x, -offset.x, view.width),
        Axis::Y => (axes.y, max.y, -offset.y, view.height),
    };
    if !on || max <= px(0.) {
        return false;
    }
    let (at, max) = (f32::from(at), f32::from(max));
    let base = glide.destination(key.axis, at);
    let step = match key.step {
        Step::Line => LINE,
        Step::Page => f32::from(page_step(length)),
        Step::Edge => max,
    };
    let to = if key.forward {
        base + step
    } else {
        base - step
    }
    .clamp(0., max);
    if to == base {
        return false;
    }
    glide.aim(key.axis, at, to, now);
    true
}

/// Scrolls the box of `handle` up or down by a scroll key pressed on a
/// control in or beside it: `true` when that moved it. Chromium's keys
/// scroll the box around a focused button, which is no keyboard scroller
/// itself ([`crate::A11yExtra::keyboard_scroll`]), so a page whose box holds
/// controls calls this from a key listener around them. Space is left to
/// the control. It moves at once, without a keyboard scroller's easing.
pub fn scroll_by_key(handle: &ScrollHandle, keystroke: &Keystroke, window: &mut Window) -> bool {
    let Some(key) = key_scroll(keystroke).filter(|k| k.axis == Axis::Y) else {
        return false;
    };
    let max = handle.max_offset().y;
    if keystroke.key == "space" || max <= px(0.) {
        return false;
    }
    let mut offset = handle.offset();
    let step = match key.step {
        Step::Line => px(LINE),
        Step::Page => page_step(handle.bounds().size.height),
        Step::Edge => max,
    };
    let to = if key.forward {
        offset.y - step
    } else {
        offset.y + step
    }
    .clamp(-max, px(0.));
    if to == offset.y {
        return false;
    }
    offset.y = to;
    handle.set_offset(offset);
    window.refresh();
    true
}

/// Scrolls `area` by `key`, or the first area around it that can move
/// that way (Chromium's scroll chain): `true` when something moved.
pub(crate) fn scroll(key: KeyScroll, area: Option<&Rc<Area>>, now: Instant) -> bool {
    let mut next = area;
    while let Some(area) = next {
        if move_by(key, area.handle(), area.axes(), area.glide(), now) {
            return true;
        }
        next = area.parent();
    }
    false
}

/// The keys of a keyboard scroller that is a stop, focused through
/// `focus`, scrolling through its own `area` and the areas around it; and
/// Tab's reveal of it in them (it arms the reveal as a pressable does,
/// [`crate::scroll`]). Call it from its paint, before its children paint
/// (its dispatch node is the active one).
pub(crate) fn listen(
    focus: FocusHandle,
    area: Rc<Area>,
    id: Option<ElementId>,
    window: &mut Window,
) {
    let held = focus.clone();
    window.on_key_event(move |event: &KeyDownEvent, phase, window, cx| {
        if !phase.bubble() || !held.is_focused(window) {
            return;
        }
        if let Some(key) = key_scroll(&event.keystroke)
            && scroll(key, Some(&area), cx.background_executor().now())
        {
            window.refresh();
            cx.stop_propagation();
        }
    });
    window.on_key_event(move |event: &KeyUpEvent, phase, window, cx| {
        if phase.capture() && focus.is_focused(window) {
            crate::scroll::arm(&id, event, window, cx);
        }
    });
}

/// The scroll area each window's last mouse press was in, and the listener
/// that sends it the keys nothing took (U22k2d1m11).
struct Presses {
    by_window: HashMap<WindowId, Weak<AreaState>>,
    _keys: Subscription,
}

impl Global for Presses {}

thread_local! {
    /// Whether the mouse press being dispatched was seen ([`press_began`]).
    static PRESS_SEEN: Cell<bool> = const { Cell::new(false) };
}

/// A mouse press began, wherever it is: it is no longer the last press of
/// an area unless one says so ([`pressed`]). Every scroll area's paint
/// listens for it (window-wide, in the capture phase); the first one heard
/// forgets the window's last press, before any area's own press listener
/// runs (a page paints an area before what is inside it).
pub(crate) fn press_began(window: &Window, cx: &mut App) {
    if PRESS_SEEN.with(|seen| seen.replace(true)) {
        return;
    }
    cx.defer(|_| PRESS_SEEN.with(|seen| seen.set(false)));
    let id = window.window_handle().window_id();
    if let Some(presses) = cx.try_global::<Presses>()
        && presses.by_window.contains_key(&id)
    {
        cx.global_mut::<Presses>().by_window.remove(&id);
    }
}

/// A mouse press inside the area of `state` (the innermost one): while no
/// Tab stop holds the focus, the scroll keys nothing else takes scroll it
/// (and the areas around it), as Chromium scrolls from the node a click
/// left its mark on while the body has the focus.
pub(crate) fn pressed(state: &Rc<AreaState>, window: &Window, cx: &mut App) {
    if !cx.has_global::<Presses>() {
        let keys = cx.observe_keystrokes(body_key);
        cx.set_global(Presses {
            by_window: HashMap::new(),
            _keys: keys,
        });
    }
    let id = window.window_handle().window_id();
    cx.global_mut::<Presses>()
        .by_window
        .insert(id, Rc::downgrade(state));
}

/// A key no element took, no action matched, and no Tab stop has the focus
/// for (the body's, in Chromium's terms): it scrolls the area the last
/// press was in, while a frame still draws it.
fn body_key(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    if event.action.is_some() || window.focused(cx).is_some_and(|f| f.tab_stop) {
        return;
    }
    let Some(key) = key_scroll(&event.keystroke) else {
        return;
    };
    let id = window.window_handle().window_id();
    let Some(area) = cx
        .try_global::<Presses>()
        .and_then(|p| p.by_window.get(&id))
        .and_then(Weak::upgrade)
        .and_then(|state| state.area())
    else {
        return;
    };
    if scroll(key, Some(&area), cx.background_executor().now()) {
        window.refresh();
    }
}

/// What a keyboard scroller keeps from frame to frame (in its element's
/// state: it lives as long as frames draw the element).
#[derive(Default)]
pub(crate) struct State {
    focus: OnceCell<FocusHandle>,
    /// The box's own handle, when the page gave it none.
    handle: ScrollHandle,
    /// Whether the last frame found it a stop.
    stop: Cell<bool>,
}

impl State {
    /// The state of the element `id`, made on its first frame.
    pub(crate) fn of(id: &gpui_kit::GlobalElementId, window: &mut Window) -> Rc<State> {
        window.with_element_state(id, |state: Option<Rc<State>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        })
    }

    /// Its focus: a tab stop.
    pub(crate) fn focus(&self, cx: &mut App) -> FocusHandle {
        self.focus
            .get_or_init(|| cx.focus_handle())
            .clone()
            .tab_stop(true)
    }

    pub(crate) fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    pub(crate) fn stop(&self) -> bool {
        self.stop.get()
    }

    /// What this frame found; another frame is asked for when it differs
    /// from what the element was built with.
    pub(crate) fn found(&self, stop: bool, window: &mut Window, cx: &mut App) {
        if self.stop.replace(stop) != stop {
            window.defer(cx, |window, _| window.refresh());
        }
    }
}
