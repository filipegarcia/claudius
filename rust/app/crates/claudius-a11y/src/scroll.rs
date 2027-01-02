//! A control focused from the keyboard is scrolled into view (U22k2).
//!
//! A browser scrolls a control into its scroll container when Tab focuses
//! it; GPUI doesn't. Its `div` keeps an untracked scroll offset private to
//! the element, gives a focused element no way to ask for its bounds, and
//! only `List` honours `Window::request_autoscroll` (gpui-pre `window.rs`
//! ~4512, `elements/list.rs` ~1281-1310; `div.rs` never takes it). So the
//! toolkit does it, from two sides:
//!
//! - The scroll area names its `ScrollHandle`:
//!   [`FocusScroll::scroll_focus_into_view`] on the scrolling element
//!   (it also tracks the handle). While it paints its children it is the
//!   innermost entry of this thread's stack of scroll areas.
//! - Every [`crate::A11yExtra`] painted inside one keeps its bounds and
//!   the areas around it in a key listener on its own dispatch node, and
//!   every [`crate::Pressable::pressable`] says "the keyboard focus
//!   reached me" when Tab's release arrives on it.
//!
//! **Only Tab.** Tab and Shift-Tab (not Control-, Command- or Option-Tab,
//! which are shortcuts) move the focus on the key's press, so
//! the release is dispatched along the new focus path (GPUI redraws a
//! dirty window before it dispatches a key, `window.rs` ~6294). In the
//! capture phase each pressable on that path arms the reveal with its own
//! id, outermost first, so the innermost one — the focused control, or
//! the control the focused element is in — wins. In the bubble phase the
//! wrapper with that id, innermost first, scrolls its bounds into every
//! area around it and disarms. A mouse click, a focus the page sets
//! itself (`Window::focus`, a page that takes the focus as it mounts) and
//! a shortcut that moves the focus send no Tab release, so they scroll
//! nothing; neither does a Tab release that follows a mouse press
//! (`Window::last_input_was_keyboard`).
//!
//! **Text fields** (U22k2c). A gpui-component `Input` / `Textarea` is no
//! pressable and no [`crate::A11yExtra`], so nothing above sees it. What
//! the field does itself when it gains the focus is ask the window for an
//! autoscroll (gpui-base `input/base/element.rs` ~2512-2554,
//! `request_reveal`: `window.request_autoscroll(..)`, on any focus, not
//! only Tab's), and only GPUI's `List` takes such a request (gpui-pre
//! `elements/list.rs` ~1299-1310; `window.rs` ~3679 drops it at the next
//! frame): in a `div` that scrolls, nothing moves. So a page wraps the
//! field (or the frame it draws around it) in [`field`]: the wrapper arms
//! the reveal in the capture phase like a pressable, after the pressables
//! around it and before the ones inside it, and scrolls its own bounds in
//! the bubble phase. The same rule holds: only Tab's release, never a
//! click or a focus the page sets.
//!
//! What it does not do:
//! - a pressable whose chain doesn't end in an [`crate::A11yExtra`]
//!   (`.a11y()`, `.a11y_disabled(..)`, …) has no bounds here and is not
//!   scrolled; neither is a text field that isn't wrapped in [`field`];
//! - a scroll area without [`FocusScroll::scroll_focus_into_view`] is not
//!   scrolled (its offset is private to GPUI);
//! - while Tab is held down, the focus moves on each repeat but the view
//!   only follows on the release.
//!
//! The scroll is the least that shows the control ("nearest"): nothing
//! when it is already inside the area, its near edge to the area's edge
//! otherwise, its start when it is larger than the area. It never moves
//! the area a way it doesn't scroll. A page that scrolls on its own (a list
//! that sticks to its bottom) hears of a reveal through
//! [`crate::A11yExtra::on_focus_scroll`], and what it then does with its
//! handle wins: the toolkit only writes the offset once, on the key.
//!
//! Each area also keeps what [`crate::scroller`]'s keys need across frames
//! (`AreaState`): the motion of a keyboard scroll in it (U22k2d1m13; a
//! reveal or any other write to the handle ends it), and, as the last area
//! a mouse press was in, where the keys nothing takes go (U22k2d1m11).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use claudius_gpui_theme::thin_scroll::consumed_scroll;
use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, KeyUpEvent, LayoutId, Overflow, Pixels, Point, ScrollHandle,
    StatefulInteractiveElement, Window, point, px,
};

use crate::extra::A11yExtra;
use crate::hold::Hold;
use crate::list_rows::ListPlace;
use crate::scroller::{self, Glide};

/// What [`crate::A11yExtra::on_focus_scroll`]'s listener gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusScrolled {
    /// How far the area's content moved: `y > 0` is down (the area
    /// scrolled towards its start), `y < 0` up (towards its end).
    pub delta: Point<Pixels>,
}

pub(crate) type Listener = Rc<dyn Fn(&FocusScrolled, &mut Window, &mut App)>;

/// The ways a scroll area scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Axes {
    pub x: bool,
    pub y: bool,
}

/// One scroll area being painted, and the one around it.
pub(crate) struct Area {
    handle: ScrollHandle,
    axes: Axes,
    top_inset: Pixels,
    listener: Option<Listener>,
    /// Its keyboard scrolling in progress ([`crate::scroller`], U22k2d1m13).
    glide: Rc<Glide>,
    /// Set for a virtual list's row: the list scrolls, not `handle`.
    list: Option<ListPlace>,
    parent: Option<Rc<Area>>,
}

/// What a scroll area (a [`FocusScroll`] area or a keyboard scroller)
/// keeps from frame to frame, in its element's state: its keyboard
/// scrolling in progress, where its rows were (GF633, [`crate::hold`]) and
/// the area its last frame painted, for the keys a click inside it sends
/// there (U22k2d1m11, [`crate::scroller`]). It lives as long as frames draw the element.
#[derive(Default)]
pub(crate) struct AreaState {
    glide: Rc<Glide>,
    hold: Hold,
    current: RefCell<Option<Rc<Area>>>,
}

impl AreaState {
    /// The state of the element `id`, made on its first frame; a fresh one
    /// for an element with no id.
    pub(crate) fn of(id: Option<&GlobalElementId>, window: &mut Window) -> Rc<AreaState> {
        let Some(id) = id else {
            return Rc::default();
        };
        window.with_element_state(id, |state: Option<Rc<AreaState>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        })
    }

    pub(crate) fn glide(&self) -> &Rc<Glide> {
        &self.glide
    }

    /// Where its rows were in the last frame ([`crate::hold`]).
    pub(crate) fn hold(&self) -> &Hold {
        &self.hold
    }

    /// The area this frame painted: [`enter`]'s.
    pub(crate) fn painted(&self, area: Option<Rc<Area>>) {
        *self.current.borrow_mut() = area;
    }

    /// The area the last frame painted.
    pub(crate) fn area(&self) -> Option<Rc<Area>> {
        self.current.borrow().clone()
    }
}

/// Where a scroll area's mouse-down listener, made with the element, finds
/// the area's [`AreaState`] once the element is drawn.
pub(crate) type PressSlot = Rc<RefCell<Weak<AreaState>>>;

/// Makes a press inside `element` (any button, in the capture phase, so the
/// innermost area wins) the place the keys go while nothing takes them
/// (U22k2d1m11).
pub(crate) fn on_press<E: InteractiveElement>(element: E, slot: &PressSlot) -> E {
    let slot = slot.clone();
    element.capture_any_mouse_down(move |_, window, cx| {
        let state = slot.borrow().upgrade();
        if let Some(state) = state {
            scroller::pressed(&state, window, cx);
        }
    })
}

/// A wheel turn that `element`, which scrolls through `handle`, had room to
/// take stays in it, as a browser's does; at its end it goes on to the area
/// around it (GF615). GPUI moves both: its own listener never stops the
/// event. Call it after the element's `overflow_*_scroll()`.
pub(crate) fn keep_wheel<E: InteractiveElement>(mut element: E, handle: &ScrollHandle) -> E {
    let overflow = &element.interactivity().base_style.overflow;
    let (x, y) = (
        overflow.x == Some(Overflow::Scroll),
        overflow.y == Some(Overflow::Scroll),
    );
    let one_way = element.interactivity().base_style.restrict_scroll_to_axis == Some(true);
    let handle = handle.clone();
    element.on_scroll(move |event, window, cx| {
        // As GPUI's own listener reads it: a turn along the other axis
        // scrolls an area that goes one way only, unless it is held to it.
        let mut delta = event.delta.pixel_delta(window.line_height());
        if x && !y {
            if delta.x == px(0.) && !one_way {
                delta.x = delta.y;
            }
            delta.y = px(0.);
        } else if one_way && !x {
            delta.x = px(0.);
        }
        if consumed_scroll(handle.offset(), handle.max_offset(), delta, x) {
            cx.stop_propagation();
        }
    })
}

/// Who Tab's release reached last on its way in.
#[derive(Clone, Debug, PartialEq)]
enum Armed {
    /// A pressable, by its element id.
    Control(ElementId),
    /// A [`field`] wrapper, by the number its paint took.
    Field(u64),
}

thread_local! {
    /// The innermost scroll area whose children are being painted.
    static CURRENT: RefCell<Option<Rc<Area>>> = const { RefCell::new(None) };
    /// The innermost pressable or [`field`] Tab's release reached.
    static ARMED: RefCell<Option<Armed>> = const { RefCell::new(None) };
    /// The number the next [`field`] painted inside a scroll area takes.
    static NEXT_FIELD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Area {
    pub(crate) fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    pub(crate) fn axes(&self) -> Axes {
        self.axes
    }

    pub(crate) fn glide(&self) -> &Glide {
        &self.glide
    }

    /// The area around this one.
    pub(crate) fn parent(&self) -> Option<&Rc<Area>> {
        self.parent.as_ref()
    }
}

/// Pops the area [`enter`] pushed, also when the paint unwinds.
pub(crate) struct Entered(Option<Rc<Area>>);

impl Drop for Entered {
    fn drop(&mut self) {
        let parent = self.0.take();
        CURRENT.with(|c| *c.borrow_mut() = parent);
    }
}

/// `handle`'s area is the innermost one until the result is dropped.
pub(crate) fn enter(
    handle: &ScrollHandle,
    axes: Axes,
    top_inset: Pixels,
    listener: Option<&Listener>,
    glide: &Rc<Glide>,
) -> Entered {
    push(Area {
        handle: handle.clone(),
        axes,
        top_inset,
        listener: listener.cloned(),
        glide: glide.clone(),
        list: None,
        parent: None,
    })
}

/// A virtual list's row is the innermost area until the result is dropped
/// ([`crate::list_rows`]).
pub(crate) fn enter_list(place: ListPlace) -> Entered {
    push(Area {
        handle: ScrollHandle::new(),
        axes: Axes { x: false, y: false },
        top_inset: px(0.),
        listener: None,
        glide: Rc::default(),
        list: Some(place),
        parent: None,
    })
}

fn push(area: Area) -> Entered {
    CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        let parent = c.take();
        *c = Some(Rc::new(Area {
            parent: parent.clone(),
            ..area
        }));
        Entered(parent)
    })
}

/// The innermost scroll area being painted.
pub(crate) fn current() -> Option<Rc<Area>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Whether `event` is the release of the key that moves the focus: Tab,
/// alone or with Shift. With Control, Command or Option still held it is
/// a shortcut's key (next tab, the app switcher), which moves no focus in
/// a browser either.
fn is_tab(event: &KeyUpEvent) -> bool {
    let held = &event.keystroke.modifiers;
    event.keystroke.key == "tab" && !(held.control || held.platform || held.alt)
}

/// A pressable's capture-phase key-up: Tab's release reached `id`.
pub(crate) fn arm(id: &Option<ElementId>, event: &KeyUpEvent, window: &Window, cx: &mut App) {
    let Some(id) = id else { return };
    arm_with(Armed::Control(id.clone()), event, window, cx);
}

/// Tab's release reached `who` on its way in: the last one to say so is
/// the one that is shown.
fn arm_with(who: Armed, event: &KeyUpEvent, window: &Window, cx: &mut App) {
    if !is_tab(event) || !window.last_input_was_keyboard() {
        return;
    }
    let first = ARMED.with(|a| a.borrow_mut().replace(who).is_none());
    if first {
        // Nothing stays armed past this key: a pressable outside every
        // scroll area, or one without a wrapper, has no one to disarm it.
        cx.defer(|_| ARMED.with(|a| *a.borrow_mut() = None));
    }
}

/// Whether `who` is the one armed; it no longer is afterwards.
fn disarm(who: &Armed) -> bool {
    ARMED.with(|a| {
        let mut a = a.borrow_mut();
        let mine = a.as_ref() == Some(who);
        if mine {
            *a = None;
        }
        mine
    })
}

/// The key listener of a wrapper with the id `id`, painted at `bounds`
/// inside `area`: call it in the paint phase, before the element paints
/// (its own dispatch node is the active one only until a child paints).
pub(crate) fn listen(id: ElementId, bounds: Bounds<Pixels>, area: Rc<Area>, window: &mut Window) {
    let who = Armed::Control(id);
    window.on_key_event(move |event: &KeyUpEvent, phase, window, cx| {
        if !phase.bubble() || !is_tab(event) {
            return;
        }
        if disarm(&who) {
            reveal(bounds, &area, window, cx);
        }
    });
}

/// How far to move something spanning `lo..hi` so it shows in `view_lo..
/// view_hi`, by the least: zero when it is inside (or covers the view).
pub(crate) fn nearest(lo: Pixels, hi: Pixels, view_lo: Pixels, view_hi: Pixels) -> Pixels {
    if lo < view_lo && hi > view_hi {
        px(0.)
    } else if lo < view_lo {
        view_lo - lo
    } else if hi > view_hi {
        // Its end to the view's end, but never its start past the view's.
        (view_hi - hi).max(view_lo - lo)
    } else {
        px(0.)
    }
}

/// Scrolls `target` (window coordinates, as painted) into `area` and the
/// areas around it, innermost first.
fn reveal(mut target: Bounds<Pixels>, area: &Rc<Area>, window: &mut Window, cx: &mut App) {
    let mut next = Some(area);
    while let Some(area) = next {
        target = reveal_in(target, area, window, cx);
        next = area.parent.as_ref();
    }
}

/// Scrolls `target` into `area` alone. Returns what the area around this one
/// has to show: the part of the target this area shows now.
pub(crate) fn reveal_in(
    target: Bounds<Pixels>,
    area: &Area,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    if let Some(list) = &area.list {
        return list.reveal(target, window);
    }
    let view = area.handle.bounds();
    let max = area.handle.max_offset();
    let offset = area.handle.offset();
    let mut to = offset;
    if area.axes.x && max.x > px(0.) {
        let dx = nearest(target.left(), target.right(), view.left(), view.right());
        to.x = (offset.x + dx).clamp(-max.x, px(0.));
    }
    if area.axes.y && max.y > px(0.) {
        let view_top = (view.top() + area.top_inset.max(px(0.))).min(view.bottom());
        let dy = nearest(target.top(), target.bottom(), view_top, view.bottom());
        to.y = (offset.y + dy).clamp(-max.y, px(0.));
    }
    let delta = point(to.x - offset.x, to.y - offset.y);
    if delta != Point::default() {
        area.handle.set_offset(to);
        if let Some(listener) = &area.listener {
            listener(&FocusScrolled { delta }, window, cx);
        }
        window.refresh();
    }
    Bounds::new(
        point(target.left() + delta.x, target.top() + delta.y),
        target.size,
    )
    .intersect(&view)
}

/// Marks a scrolling element as a scroll area that follows the keyboard
/// focus: see the [module docs](self).
pub trait FocusScroll: StatefulInteractiveElement + Element + Sized {
    /// The element scrolls through `handle` (this tracks it, as
    /// `track_scroll`), and a control inside it that Tab focuses is
    /// scrolled into view.
    ///
    /// Call it after the element's `overflow_scroll()` /
    /// `overflow_x_scroll()` / `overflow_y_scroll()`: only the ways the
    /// element scrolls then are moved (GPUI keeps an offset for the other
    /// way too, and would draw it). An element that scrolls neither way
    /// yet is taken to scroll both. A single-axis scroll area also restricts
    /// wheel events to its axis (`restrict_scroll_to_axis`) unless the caller
    /// set it explicitly, so a vertical wheel never scrolls a horizontal-only
    /// box sideways and a horizontal wheel never scrolls a vertical-only box
    /// vertically (U36c2z).
    fn scroll_focus_into_view(mut self, handle: &ScrollHandle) -> A11yExtra<Self> {
        let overflow = &self.interactivity().base_style.overflow;
        let (x, y) = (
            overflow.x == Some(Overflow::Scroll),
            overflow.y == Some(Overflow::Scroll),
        );
        let axes = if x || y {
            Axes { x, y }
        } else {
            Axes { x: true, y: true }
        };
        if x != y {
            self.interactivity()
                .base_style
                .restrict_scroll_to_axis
                .get_or_insert(true);
        }
        let press = PressSlot::default();
        A11yExtra::new(on_press(
            keep_wheel(self.track_scroll(handle), handle),
            &press,
        ))
        .scroll_area(handle, axes, press)
    }
}

impl<E: StatefulInteractiveElement + Element> FocusScroll for E {}

/// A text field (or anything else Tab focuses that is no pressable) that is
/// scrolled into the scroll areas around it when Tab focuses it: see the
/// [module docs](self). Made by [`field`].
///
/// It adds no layout node and no accessibility node: it is laid out and
/// drawn as its child. Outside a scroll area that follows the keyboard it
/// does nothing.
pub struct FocusField {
    child: AnyElement,
    shown: bool,
}

/// Wraps a gpui-component `Input` / `Textarea`, or the frame a page draws
/// around one, so that Tab's focus scrolls it into view:
///
/// ```ignore
/// scroll::field(Input::new(&self.name).aria_label("Name"))
/// ```
///
/// What is shown is the wrapped element's whole box. A pressable inside
/// it that takes the focus (a clear button) is shown instead, by itself;
/// a pressable around it leaves the reveal to the field.
pub fn field(child: impl IntoElement) -> FocusField {
    FocusField {
        child: child.into_any_element(),
        shown: false,
    }
}

impl FocusField {
    /// Scrolls it into view once it is drawn: for the one draw after the page
    /// itself moved the focus here, as a browser's `focus()` does (GF629).
    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }
}

impl IntoElement for FocusField {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for FocusField {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // Before the child paints, while this element's dispatch node is
        // the active one: the node is on the focus path of whatever takes
        // the focus inside it.
        if let Some(area) = current() {
            if self.shown {
                // After the draw: a redraw asked for in it is lost.
                let area = area.clone();
                window.defer(cx, move |window, cx| reveal(bounds, &area, window, cx));
            }
            let who = Armed::Field(NEXT_FIELD.with(|n| n.replace(n.get().wrapping_add(1))));
            window.on_key_event(move |event: &KeyUpEvent, phase, window, cx| {
                if phase.capture() {
                    arm_with(who.clone(), event, window, cx);
                } else if is_tab(event) && disarm(&who) {
                    reveal(bounds, &area, window, cx);
                }
            });
        }
        self.child.paint(window, cx);
    }
}

/// A `ScrollHandle` for a scroll area that comes and goes (a popover, a
/// drawer, an overlay), to give to
/// [`FocusScroll::scroll_focus_into_view`]: it lives exactly as long as
/// the offset GPUI keeps for an untracked `div` does, that is while it is
/// asked for in every frame, so the area opens at its start again the
/// next time, as it did before it was marked. A handle kept in the view
/// would remember where the area was scrolled the last time it was open.
///
/// Call it while the view is drawn (from `render`), with a key that is
/// unique in the view.
pub fn area_handle(key: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> ScrollHandle {
    window
        .use_keyed_state(key, cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone()
}
