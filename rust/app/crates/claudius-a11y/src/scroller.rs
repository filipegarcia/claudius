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
//! - **The ring**: `:focus-visible`'s default outline (`auto 1px`), here
//!   the toolkit's [`crate::Ring`], as for a button with no ring of its
//!   own ([`crate::press`]).
//! - **The node**: role `generic` (AXGroup on macOS), its name its text
//!   while it holds the focus.
//! - **A click** doesn't focus it in Chromium (the body takes the focus),
//!   though the keys then scroll it.
//!
//! What GPUI does instead:
//! - a click focuses it, as any focusable GPUI element (gpui-pre `div.rs`
//!   ~2826), without the ring (`focus_visible` is the keyboard's): the keys
//!   then scroll it and Tab goes on from it, as in Chromium;
//! - the node is a [`gpui_kit::Role::Group`] (AXGroup too: GPUI drops a
//!   `GenericContainer`, `div.rs` ~1955), with no name;
//! - the scroll jumps (Chromium animates it);
//! - a box's page is its height (Chromium's client height leaves out a
//!   border and a classic scrollbar), as GPUI lays it out on the device's
//!   pixels: a box 263.4 px tall is 263.5 at 2x, a page of 231 px where
//!   Chromium's 263 px client height pages 230, and a box that overflows by
//!   less than half a device pixel (0.02 px) doesn't;
//! - when it stops being a stop while it holds the focus, GPUI drops the
//!   focus (the element no longer tracks it): the window's focus-lost
//!   fallback takes it, the shell's root in the app, as Chromium's body;
//! - what is focusable inside is what the toolkit sees while it lays the
//!   box out ([`found`]): a wrapped element ([`crate::A11yExtra`]) that is
//!   focusable (one that is `a11y_disabled` too, as an `aria-disabled`
//!   button is; a disabled control a page leaves unfocusable, as
//!   `<button disabled>`, isn't; and a `tab_stop(false)` one counts, where
//!   `tabindex="-1"` doesn't: GPUI keeps that flag to itself), a
//!   [`crate::scroll::field`], or another keyboard scroller that is a stop.
//!   A focusable element outside those (a bare `pressable` chain, a
//!   gpui-base control, an unwrapped field) is not seen, so the box stays a
//!   stop beside it;
//! - the chain goes on only through the scroll areas the toolkit knows
//!   ([`crate::FocusScroll::scroll_focus_into_view`] and other keyboard
//!   scrollers).
//!
//! Whether it is a stop is decided as the element is built, from the last
//! frame; a frame that finds otherwise asks for another one at once, so
//! the window draws it before the next key reaches it (gpui-pre
//! `window.rs` ~6294).

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gpui_kit::{
    App, ElementId, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Pixels, ScrollHandle, Window,
    point, px,
};

use crate::scroll::{Area, Axes};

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

/// Moves `handle`'s area (scrolling the ways `axes` says) by `key`: `true`
/// when it moved.
fn move_by(key: KeyScroll, handle: &ScrollHandle, axes: Axes) -> bool {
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
    let step = match key.step {
        Step::Line => px(LINE),
        Step::Page => page_step(length),
        Step::Edge => max,
    };
    let to = if key.forward { at + step } else { at - step }.clamp(px(0.), max);
    if to == at {
        return false;
    }
    handle.set_offset(match key.axis {
        Axis::X => point(-to, offset.y),
        Axis::Y => point(offset.x, -to),
    });
    true
}

/// Scrolls the focused box by `key`, or the first area around it that can
/// move that way (Chromium's scroll chain): `true` when something moved.
pub(crate) fn scroll(
    key: KeyScroll,
    handle: &ScrollHandle,
    axes: Axes,
    around: Option<&Rc<Area>>,
) -> bool {
    if move_by(key, handle, axes) {
        return true;
    }
    let mut next = around;
    while let Some(area) = next {
        if move_by(key, area.handle(), area.axes()) {
            return true;
        }
        next = area.parent();
    }
    false
}

/// The keys of a keyboard scroller that is a stop, focused through
/// `focus`, scrolling through `handle` the ways `axes` says, inside the
/// areas `around`; and Tab's reveal of it in them (it arms the reveal as a
/// pressable does, [`crate::scroll`]). Call it from its paint, before its
/// children paint (its dispatch node is the active one).
pub(crate) fn listen(
    focus: FocusHandle,
    handle: ScrollHandle,
    axes: Axes,
    around: Option<Rc<Area>>,
    id: Option<ElementId>,
    window: &mut Window,
) {
    let held = focus.clone();
    window.on_key_event(move |event: &KeyDownEvent, phase, window, cx| {
        if !phase.bubble() || !held.is_focused(window) {
            return;
        }
        if let Some(key) = key_scroll(&event.keystroke)
            && scroll(key, &handle, axes, around.as_ref())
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

thread_local! {
    /// One entry per keyboard scroller being laid out, outermost first:
    /// whether something inside it takes Tab.
    static COUNT: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
}

/// A keyboard scroller's count of what takes Tab inside it, while its
/// children are laid out (prepaint); popped when dropped, also when the
/// layout unwinds.
pub(crate) struct Counting(());

impl Counting {
    pub(crate) fn begin() -> Counting {
        COUNT.with(|c| c.borrow_mut().push(false));
        Counting(())
    }

    /// Whether something inside took Tab.
    pub(crate) fn end(self) -> bool {
        COUNT.with(|c| c.borrow().last().copied().unwrap_or(false))
    }
}

impl Drop for Counting {
    fn drop(&mut self) {
        COUNT.with(|c| c.borrow_mut().pop());
    }
}

/// Whether a keyboard scroller is being laid out around the caller.
pub(crate) fn counting() -> bool {
    COUNT.with(|c| !c.borrow().is_empty())
}

/// Something that takes Tab is laid out here: every keyboard scroller
/// around it holds it.
pub(crate) fn found() {
    COUNT.with(|c| c.borrow_mut().iter_mut().for_each(|f| *f = true));
}
