//! The AccessKit properties GPUI's builder API lacks.
//!
//! GPUI's `AriaProperties` (gpui-pre `div.rs` ~2156) has no live region,
//! modal, disabled, busy, invalid or required. [`A11yExtra`] wraps an element
//! without adding a layout node, a focus stop or an accessibility node (as
//! gpui-base's `a11y_disabled.rs`), and writes them onto the node the
//! element writes. It forwards GPUI's builder traits (`Styled`,
//! `InteractiveElement`, `StatefulInteractiveElement`, `ParentElement`), so a
//! chain goes on after it:
//!
//! ```ignore
//! div()
//!     .id("send")
//!     .pressable(Role::Button, "Send", theme)
//!     .a11y_disabled(busy)
//!     .on_click(cx.listener(Self::send))
//! ```
//!
//! While [`crate::probe::enable`] is on (tests), each one drawn also records
//! its node for [`crate::probe::find`].
//!
//! It is also where the toolkit meets the element as it is drawn:
//! - inside a scroll area ([`crate::FocusScroll`]) it is what Tab's focus
//!   scrolls into view ([`crate::scroll`], U22k2);
//! - [`A11yExtra::keyboard_scroll`] makes a scroll area Chromium's
//!   keyboard-focusable scroller ([`crate::scroller`], U22k2d1b), and a
//!   Tab stop painted inside one keeps it from being a stop;
//! - a scroll area with [`crate::held_row`]s keeps the ones on screen in
//!   place while its content changes above them ([`crate::hold`], GF633);
//! - with the crate's `test-support` feature (test builds only), a wrapped
//!   `Stateful<Div>` is also registered with gpui-base's test observation,
//!   so gpui-kit's `find_by_label` / `find_all_by_role` see it (U21b1): see
//!   [`A11yExtra`]'s own docs.

use std::rc::Rc;

use claudius_gpui_theme::thin_scroll;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, Interactivity, IntoElement, LayoutId, MouseDownEvent,
    Overflow, ParentElement, Pixels, Role, ScrollHandle, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, Window,
    accesskit::{self, Invalid, Live},
    point, px,
};

use crate::{Ring, hold, probe, scroll, scroller};

/// The extra properties, each written only when set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    /// `aria-live`: `Polite` or `Assertive` (`Off` is written too).
    /// [`Messages`] sets it with the text that is announced.
    pub live: Option<Live>,
    /// `aria-modal`.
    pub modal: bool,
    /// `aria-disabled` / a disabled control.
    pub disabled: bool,
    /// `aria-busy`.
    pub busy: bool,
    /// `aria-invalid`.
    pub invalid: Option<Invalid>,
    /// `aria-required`.
    pub required: bool,
    /// No AccessKit Focus action, though GPUI may focus it: a disabled
    /// control that keeps its place in the Tab order without being a stop
    /// ([`crate::Pressable::pressable_or_disabled`]). A `<button disabled>`
    /// isn't focusable to assistive technology.
    pub focus_hidden: bool,
}

impl Extra {
    /// Writes the set properties onto `node`.
    pub fn write(&self, node: &mut accesskit::Node) {
        if let Some(live) = self.live {
            node.set_live(live);
        }
        if self.modal {
            node.set_modal();
        }
        if self.disabled {
            node.set_disabled();
        }
        if self.busy {
            node.set_busy();
        }
        if let Some(invalid) = self.invalid {
            node.set_invalid(invalid);
        }
        if self.required {
            node.set_required();
        }
        if self.focus_hidden {
            node.remove_action(accesskit::Action::Focus);
        }
    }
}

/// A `Stateful<Div>` under gpui-base's test observation (`.test_support()`).
#[cfg(feature = "test-support")]
type Seen = gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>>;

/// The wrapped element.
// `Seen` only exists in test builds, where the element lives for one
// frame: not worth an allocation per element to even the variants out.
#[cfg_attr(feature = "test-support", allow(clippy::large_enum_variant))]
enum Inner<E> {
    Plain(E),
    /// The same element once it is a `Stateful<Div>` about to be drawn in a
    /// test build: see [`A11yExtra::observe`].
    #[cfg(feature = "test-support")]
    Seen(Seen),
    /// Only while the element is moved: [`A11yExtra::observe`], or a
    /// keyboard scroller made one for the frame (`map_inner`).
    Taken,
}

/// `$body` on the wrapped element, whichever form it is in.
macro_rules! inner {
    ($inner:expr, $e:ident => $body:expr) => {
        match $inner {
            Inner::Plain($e) => $body,
            #[cfg(feature = "test-support")]
            Inner::Seen($e) => $body,
            Inner::Taken => unreachable!("the element is being moved"),
        }
    };
}

/// What [`A11yExtra`] keeps between prepaint and paint: the wrapped
/// element's own state.
#[cfg(not(feature = "test-support"))]
#[doc(hidden)]
pub type Prepainted<E> = <E as Element>::PrepaintState;

/// What [`A11yExtra`] keeps between prepaint and paint: the wrapped
/// element's own state, or the observed element's.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub enum Prepainted<E: Element> {
    Plain(E::PrepaintState),
    Seen(<Seen as Element>::PrepaintState),
}

/// `a` as the type it is: `E`'s associated types when `E` is the
/// `Stateful<Div>` that [`Inner::Seen`] holds.
#[cfg(feature = "test-support")]
fn same<A: 'static, B: 'static>(a: A) -> B {
    let mut a = Some(a);
    (&mut a as &mut dyn std::any::Any)
        .downcast_mut::<Option<B>>()
        .and_then(Option::take)
        .expect("the observed element is a Stateful<Div>")
}

/// [`same`], for a reference.
#[cfg(feature = "test-support")]
fn same_mut<A: 'static, B: 'static>(a: &mut A) -> &mut B {
    (a as &mut dyn std::any::Any)
        .downcast_mut::<B>()
        .expect("the observed element is a Stateful<Div>")
}

/// A scroll area's configuration on [`A11yExtra`].
struct ScrollArea {
    handle: ScrollHandle,
    axes: scroll::Axes,
    top_inset: Pixels,
    listener: Option<scroll::Listener>,
    /// Where its press listener finds `state` (U22k2d1m11).
    press: scroll::PressSlot,
    /// What it keeps from frame to frame, from its prepaint on.
    state: Option<Rc<scroll::AreaState>>,
    /// The [`crate::held_row`]s laid out in it this frame.
    rows: hold::Marks,
    /// It draws scrollbars over its content (a `ThinScroll` has its own).
    bars: bool,
    /// This frame's, prepainted.
    drawn: Vec<AnyElement>,
}

impl ScrollArea {
    /// The scrollbars of an area that scrolls up and down, over `bounds`'
    /// edges, for the ways it has more than it shows (GF617). A strip that
    /// only scrolls sideways has none.
    fn prepaint_bars(
        &mut self,
        id: Option<ElementId>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.bars || !self.axes.y {
            return;
        }
        let max = self.handle.max_offset();
        let down = scroller::overflows(max.y);
        let across = self.axes.x && scroller::overflows(max.x);
        let thin = px(thin_scroll::THIN_PX);
        let corner = if down && across { thin } else { px(0.) };
        for (shown, vertical) in [(down, true), (across, false)] {
            if !shown {
                continue;
            }
            let at = if vertical {
                Bounds::from_corners(
                    point(bounds.right() - thin, bounds.top()),
                    point(bounds.right(), bounds.bottom() - corner),
                )
            } else {
                Bounds::from_corners(
                    point(bounds.left(), bounds.bottom() - thin),
                    point(bounds.right() - corner, bounds.bottom()),
                )
            };
            let id = id.clone();
            let axis = if vertical { "" } else { "-x" };
            let name = move || match id {
                Some(id) => format!("scrollbar-{id}{axis}"),
                None => format!("scrollbar{axis}"),
            };
            let mut bar = thin_scroll::overlay_bar(&self.handle, vertical, name, cx);
            bar.prepaint_as_root(at.origin, at.size.map(AvailableSpace::Definite), window, cx);
            self.drawn.push(bar);
        }
    }
}

/// A keyboard scroller's configuration on [`A11yExtra`]
/// ([`A11yExtra::keyboard_scroll`]).
struct Keys<E> {
    /// The ways its overflow lets it scroll.
    axes: scroll::Axes,
    /// Makes the element this frame's scroller: [`key_scroller`] for `E`.
    apply: fn(E, KeyScroller<'_>) -> E,
    /// Caller-owned focus handle shared across twins (U22e2a2).
    focus: Option<FocusHandle>,
    /// This frame's, from its layout on.
    frame: Option<KeyFrame>,
}

/// A keyboard scroller in one frame.
struct KeyFrame {
    state: Rc<scroller::State>,
    /// Its focus, when it is a stop in this frame.
    focus: Option<FocusHandle>,
    /// Whether the page gave it a role of its own (no name from contents).
    named: bool,
    /// Its name from its contents, while it is a focused `Group`
    /// (U22k2d1m10).
    name: Option<String>,
}

/// What [`key_scroller`] makes a keyboard scroller in one frame.
struct KeyScroller<'a> {
    /// Its own handle, when the page gave it none.
    handle: Option<&'a ScrollHandle>,
    /// Its own area's press slot, with that handle.
    press: Option<&'a scroll::PressSlot>,
    /// Its focus, when it is a stop.
    focus: Option<&'a FocusHandle>,
}

/// What a keyboard scroller is in one frame: its own `handle` tracked
/// (when the page gave it none), and with `focus` a tab stop that is a
/// node (`Group`: GPUI drops a `GenericContainer`, gpui-pre `div.rs`
/// ~1955) unless it has a role of its own.
///
/// A mouse press in it doesn't focus it (U22k2d1m11): Chromium's
/// keyboard-focusable scrollers are no mouse focus targets, so the press
/// blurs whatever had the focus and goes on to the focusable elements
/// around it (the page's root in the app), and Tab then goes on from just
/// after it, Shift-Tab to it (Chromium's sequential focus navigation
/// starting point). Unless something inside it took the press.
fn key_scroller<E: StatefulInteractiveElement + Element>(element: E, frame: KeyScroller<'_>) -> E {
    let element = match (frame.handle, frame.press) {
        (Some(handle), Some(press)) => scroll::on_press(
            scroll::keep_wheel(element.track_scroll(handle), handle),
            press,
        ),
        (Some(handle), None) => element.track_scroll(handle),
        _ => element,
    };
    let Some(focus) = frame.focus else {
        return element;
    };
    let named = element.a11y_role().is_some();
    let start = focus.clone();
    let element = element
        .track_focus(focus)
        .focus_on_mouse_down(false)
        .on_any_mouse_down(move |_, window, cx| {
            if window.default_prevented() {
                return;
            }
            window.blur(cx);
            let start = start.clone();
            window.defer(cx, move |window, _| window.set_focus_start(&start));
        });
    if named {
        element
    } else {
        element.role(Role::Group)
    }
}

/// An element whose AccessKit node also carries [`Extra`]: see the
/// [module docs](self).
///
/// # In a test build (the `test-support` feature, U21b1)
///
/// gpui-kit's test queries (`gpui_kit::test::TestQueryExt`: `find_by_label`,
/// `find_all_by_role`, `elements`) only list elements registered with
/// gpui-base's `.test_support()`, which wraps the element in another type
/// and so can't be added by [`crate::Pressable::pressable`] (it returns
/// `Self`). With the feature on, a wrapped `Stateful<Div>` (what every
/// pressable chain that ends in `.a11y()` / `.a11y_disabled(..)` / … is)
/// registers itself that way as it is laid out, so those queries see its
/// role, name, description, value and state. They don't see what [`Extra`]
/// adds (the observation reads the bare element), and gpui-base can't tell
/// whether such an element holds the focus (GPUI doesn't expose the handle
/// `focusable()` makes), so its snapshot's `focused()` panics, as gpui-base
/// documents: ask [`crate::probe`] or the window.
///
/// Without the feature (every production build: no crate turns it on
/// outside `[dev-dependencies]`) none of that code is compiled, and this
/// type is exactly the element and three small fields.
pub struct A11yExtra<E> {
    inner: Inner<E>,
    extra: Extra,
    /// The URL a `Role::Link` opens (`set_url`).
    url: Option<SharedString>,
    /// [`crate::probe::Probe`] records whether or not the probe is enabled.
    always_record: bool,
    /// The scroll area this element is, the ways it scrolls, and who
    /// hears of a reveal.
    area: Option<ScrollArea>,
    /// How a scroll area holds its rows ([`crate::hold`]).
    holding: hold::Holding,
    /// A keyboard scroller's, when it is one.
    keys: Option<Keys<E>>,
    /// [`Self::a11y_texts`], or [`Self::a11y_no_texts`].
    texts: Option<bool>,
}

impl<E> A11yExtra<E> {
    /// `inner` with no extra property yet.
    pub fn new(inner: E) -> Self {
        Self {
            inner: Inner::Plain(inner),
            extra: Extra::default(),
            url: None,
            always_record: false,
            area: None,
            holding: hold::Holding::default(),
            keys: None,
            texts: None,
        }
    }

    pub(crate) fn recording(inner: E) -> Self {
        Self {
            always_record: true,
            ..Self::new(inner)
        }
    }

    /// The plain texts drawn inside have nodes a screen reader reads, in the
    /// order drawn, as a browser's text nodes (GF924). One in a control that
    /// speaks for it (a button, a link, a heading, …) has none. For what is
    /// drawn `deferred`, say it inside that.
    pub fn a11y_texts(mut self) -> Self {
        self.texts = Some(true);
        self
    }

    /// The plain texts drawn inside have no nodes, whatever is around it or
    /// inside: `aria-hidden`, a copy that only sizes a box.
    pub fn a11y_no_texts(mut self) -> Self {
        self.texts = Some(false);
        self
    }

    /// The properties it writes.
    pub fn extra(&self) -> Extra {
        self.extra
    }

    /// A modal dialog: what is outside it is inert.
    pub fn a11y_modal(mut self, modal: bool) -> Self {
        self.extra.modal = modal;
        self
    }

    /// A control that takes no input now.
    pub fn a11y_disabled(mut self, disabled: bool) -> Self {
        self.extra.disabled = disabled;
        self
    }

    /// A region being updated (a list loading).
    pub fn a11y_busy(mut self, busy: bool) -> Self {
        self.extra.busy = busy;
        self
    }

    /// A field whose value fails validation (`None`: valid).
    pub fn a11y_invalid(mut self, invalid: impl Into<Option<Invalid>>) -> Self {
        self.extra.invalid = invalid.into();
        self
    }

    /// A field the form needs filled.
    pub fn a11y_required(mut self, required: bool) -> Self {
        self.extra.required = required;
        self
    }

    /// See [`Extra::focus_hidden`].
    pub(crate) fn focus_hidden(mut self) -> Self {
        self.extra.focus_hidden = true;
        self
    }

    /// The URL a `Role::Link` control opens (`<a href=…>`).
    pub fn a11y_url(mut self, url: impl Into<SharedString>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// The element is the scroll area that scrolls through `handle`
    /// ([`crate::FocusScroll::scroll_focus_into_view`]), whose press
    /// listener reads `press`.
    pub(crate) fn scroll_area(
        mut self,
        handle: &ScrollHandle,
        axes: scroll::Axes,
        press: scroll::PressSlot,
    ) -> Self {
        let prev = self.area.take();
        self.area = Some(ScrollArea {
            handle: handle.clone(),
            axes,
            top_inset: prev.as_ref().map_or(px(0.), |a| a.top_inset),
            listener: prev.and_then(|a| a.listener),
            press,
            state: None,
            rows: hold::Marks::new(),
            bars: !thin_scroll::has_bars(),
            drawn: Vec::new(),
        });
        self
    }

    /// Keeps the top `inset` of this scroll area clear when Tab's focus
    /// reveals a control (as CSS's `scroll-padding-top` does under a
    /// sticky header). No effect on an element that isn't a scroll area
    /// ([`crate::FocusScroll::scroll_focus_into_view`]).
    pub fn scroll_top_inset(mut self, inset: Pixels) -> Self {
        if let Some(area) = self.area.as_mut() {
            area.top_inset = inset;
        }
        self
    }

    /// Whose rows this scroll area's [`crate::held_row`]s are: a list that
    /// shows another owner's next (another chat's) isn't moved by it, though
    /// some keys are the same. No effect on an element that isn't a scroll
    /// area.
    pub fn held_rows_of(mut self, owner: impl Into<SharedString>) -> Self {
        self.holding.owner = Some(owner.into());
        self
    }

    /// This scroll area's [`crate::held_row`]s keep their place in the
    /// window, not only in the area: while it is scrolled, a line that
    /// comes or goes above the area itself doesn't move them either (a
    /// browser's box moves with its content). Not for an area inside
    /// another one, which moves when that one scrolls. No effect on an
    /// element that isn't a scroll area.
    pub fn hold_in_window(mut self) -> Self {
        self.holding.in_window = true;
        self
    }

    /// Called after Tab's focus scrolled this scroll area, with how far: a
    /// page that scrolls the area on its own rules (a list that sticks to
    /// its bottom) learns here that the keyboard moved it. No effect on an
    /// element that isn't a scroll area
    /// ([`crate::FocusScroll::scroll_focus_into_view`]).
    pub fn on_focus_scroll(
        mut self,
        listener: impl Fn(&scroll::FocusScrolled, &mut Window, &mut App) + 'static,
    ) -> Self {
        if let Some(area) = self.area.as_mut() {
            area.listener = Some(std::rc::Rc::new(listener));
        }
        self
    }
}

impl<E: StatefulInteractiveElement + Element> A11yExtra<E> {
    /// Chromium's keyboard-focusable scroller ([`crate::scroller`]): while
    /// a way the element scrolls overflows and nothing inside it takes
    /// Tab, it is a tab stop (a `Group` node), its keys scroll it, and a
    /// keyboard focus draws `ring` on it.
    ///
    /// Call it after the element's `overflow_*_scroll()`: only the ways it
    /// scrolls then count, and an element that scrolls neither way is never
    /// a stop. On a scroll area
    /// ([`crate::FocusScroll::scroll_focus_into_view`]) it scrolls through
    /// that handle; on any other element (`.a11y()`) through one of its
    /// own, kept while frames draw the element, and the element is then a
    /// scroll area too. It needs an id.
    pub fn keyboard_scroll(mut self, ring: impl Into<Ring>) -> Self {
        let overflow = &self.interactivity().base_style.overflow;
        let axes = scroll::Axes {
            x: overflow.x == Some(Overflow::Scroll),
            y: overflow.y == Some(Overflow::Scroll),
        };
        if !axes.x && !axes.y {
            return self;
        }
        let ring = ring.into();
        self.keys = Some(Keys {
            axes,
            apply: key_scroller::<E>,
            focus: None,
            frame: None,
        });
        self.focus_visible(move |s| ring.style(s))
    }

    /// Uses `focus` (instead of a per-element handle) when this keyboard
    /// scroller is a stop (U22e2a2: twins that never paint together share one
    /// focus handle). No effect unless [`Self::keyboard_scroll`] was called.
    pub fn keyboard_scroll_focus(mut self, focus: FocusHandle) -> Self {
        if let Some(keys) = self.keys.as_mut() {
            keys.focus = Some(focus.tab_stop(true));
        }
        self
    }
}

impl<E: Element> A11yExtra<E> {
    /// The wrapped element through `f`, by value.
    fn map_inner(&mut self, f: impl FnOnce(E) -> E) {
        let Inner::Plain(element) = std::mem::replace(&mut self.inner, Inner::Taken) else {
            unreachable!("a keyboard scroller is made before it is observed")
        };
        self.inner = Inner::Plain(f(element));
    }

    /// Makes a keyboard scroller what the last frame found it, for this
    /// frame: from its layout, so before its element lays out.
    fn key_frame(&mut self, id: &GlobalElementId, window: &mut Window, cx: &mut App) {
        let Some((axes, apply, shared)) = self
            .keys
            .as_ref()
            .map(|k| (k.axes, k.apply, k.focus.clone()))
        else {
            return;
        };
        let state = scroller::State::of(id, window);
        // A page that gave it no handle: its own.
        let own = self.area.is_none();
        if own {
            self.area = Some(ScrollArea {
                handle: state.handle().clone(),
                axes,
                top_inset: px(0.),
                listener: None,
                press: scroll::PressSlot::default(),
                state: None,
                rows: hold::Marks::new(),
                bars: true,
                drawn: Vec::new(),
            });
        }
        let was_stop = state.stop() || shared.as_ref().is_some_and(|f| f.is_focused(window));
        let focus = was_stop.then(|| shared.unwrap_or_else(|| state.focus(cx)));
        let handle = own.then(|| state.handle().clone());
        let press = own
            .then(|| self.area.as_ref().map(|a| a.press.clone()))
            .flatten();
        let named = inner!(&self.inner, e => e.a11y_role()).is_some();
        self.map_inner(|e| {
            apply(
                e,
                KeyScroller {
                    handle: handle.as_ref(),
                    press: press.as_ref(),
                    focus: focus.as_ref(),
                },
            )
        });
        if let Some(keys) = self.keys.as_mut() {
            keys.frame = Some(KeyFrame {
                state,
                focus,
                named,
                name: None,
            });
        }
    }

    /// Whether this frame names the keyboard scroller from its contents:
    /// while it is a focused stop with no role of its own (U22k2d1m10).
    fn key_named_from_contents(&self, window: &Window) -> bool {
        self.keys
            .as_ref()
            .and_then(|k| k.frame.as_ref())
            .is_some_and(|f| !f.named && f.focus.as_ref().is_some_and(|h| h.is_focused(window)))
    }

    /// An overflowing scroller takes Tab only if no child painted a stop.
    fn key_found(&self, inside: bool, window: &mut Window, cx: &mut App) {
        let (Some(keys), Some(area)) = (&self.keys, &self.area) else {
            return;
        };
        let Some(frame) = &keys.frame else {
            return;
        };
        let max = area.handle.max_offset();
        let overflows = (keys.axes.x && scroller::overflows(max.x))
            || (keys.axes.y && scroller::overflows(max.y));
        let stop = overflows && !inside;
        frame.state.found(stop, window, cx);
    }
}

#[cfg(feature = "test-support")]
impl<E: Element> A11yExtra<E> {
    /// Puts a `Stateful<Div>` under gpui-base's test observation, once,
    /// when it is about to be drawn (so after the whole builder chain).
    fn observe(&mut self) {
        use gpui_kit::{Div, Stateful, TestSupportExt as _};
        use std::any::TypeId;

        if TypeId::of::<E>() != TypeId::of::<Stateful<Div>>()
            || !matches!(self.inner, Inner::Plain(_))
        {
            return;
        }
        let Inner::Plain(element) = std::mem::replace(&mut self.inner, Inner::Taken) else {
            unreachable!("checked above")
        };
        let div: Stateful<Div> = same(element);
        self.inner = Inner::Seen(div.test_support());
    }
}

/// What an announcement is ([`Messages::a11y_message`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// `role="status"`.
    Status,
    /// `role="alert"`.
    Alert,
}

/// Elements whose text a screen reader says by itself, when they appear and
/// when it changes. macOS reads a node's value then, never its name, so the
/// text is part of the call (GF927): `tests/ratchet.rs` refuses the roles
/// anywhere else. An empty text says nothing.
pub trait Messages: StatefulInteractiveElement + Element + Sized {
    /// `role="status"` or `role="alert"`: a message that reads `text`.
    fn a11y_message(
        self,
        kind: Message,
        live: Live,
        text: impl Into<SharedString>,
    ) -> A11yExtra<Self> {
        let role = match kind {
            Message::Status => Role::Status,
            Message::Alert => Role::Alert,
        };
        self.role(role).a11y_live(live, text)
    }

    /// `aria-live` on an element that is no message (a count, a button whose
    /// name changes), which has a role of its own.
    fn a11y_live(self, live: Live, text: impl Into<SharedString>) -> A11yExtra<Self> {
        let text = text.into();
        let element = match text.is_empty() {
            true => self,
            false => self.aria_value(text),
        };
        let mut element = A11yExtra::new(element);
        element.extra.live = Some(live);
        element
    }
}

impl<E: StatefulInteractiveElement + Element> Messages for E {}

/// Starts an [`A11yExtra`] on any element: `.a11y_url(..)`,
/// `.a11y_modal(..)`, …, or `.a11y()` with none (an element the probe
/// records).
pub trait A11yExt: Element + Sized {
    /// The element in an [`A11yExtra`] with no extra property.
    fn a11y(self) -> A11yExtra<Self> {
        A11yExtra::new(self)
    }

    /// See [`A11yExtra::a11y_modal`].
    fn a11y_modal(self, modal: bool) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_modal(modal)
    }

    /// See [`A11yExtra::a11y_disabled`].
    fn a11y_disabled(self, disabled: bool) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_disabled(disabled)
    }

    /// See [`A11yExtra::a11y_busy`].
    fn a11y_busy(self, busy: bool) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_busy(busy)
    }

    /// See [`A11yExtra::a11y_invalid`].
    fn a11y_invalid(self, invalid: impl Into<Option<Invalid>>) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_invalid(invalid)
    }

    /// See [`A11yExtra::a11y_required`].
    fn a11y_required(self, required: bool) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_required(required)
    }

    /// See [`A11yExtra::a11y_texts`].
    fn a11y_texts(self) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_texts()
    }

    /// See [`A11yExtra::a11y_no_texts`].
    fn a11y_no_texts(self) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_no_texts()
    }

    /// See [`A11yExtra::a11y_url`].
    fn a11y_url(self, url: impl Into<SharedString>) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_url(url)
    }
}

impl<E: Element> A11yExt for E {}

impl<E: Element> IntoElement for A11yExtra<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: Styled> Styled for A11yExtra<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        inner!(&mut self.inner, e => e.style())
    }
}

impl<E: InteractiveElement> InteractiveElement for A11yExtra<E> {
    fn interactivity(&mut self) -> &mut Interactivity {
        inner!(&mut self.inner, e => e.interactivity())
    }
}

impl<E: StatefulInteractiveElement> StatefulInteractiveElement for A11yExtra<E> {}

impl<E: ParentElement> ParentElement for A11yExtra<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        inner!(&mut self.inner, e => e.extend(elements))
    }
}

impl<E: Element> Element for A11yExtra<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = Prepainted<E>;

    fn id(&self) -> Option<ElementId> {
        inner!(&self.inner, e => Element::id(e))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        inner!(&self.inner, e => e.source_location())
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        if let Some(id) = id {
            self.key_frame(id, window, cx);
        }
        #[cfg(feature = "test-support")]
        self.observe();
        let named = self.key_named_from_contents(window);
        let inner = &mut self.inner;
        let mut element = |window: &mut Window| match inner {
            Inner::Plain(e) => e.request_layout(id, inspector, window, cx),
            #[cfg(feature = "test-support")]
            Inner::Seen(e) => {
                let (layout, state) = e.request_layout(id, inspector, window, cx);
                (layout, same(state))
            }
            Inner::Taken => unreachable!("the element is being moved"),
        };
        let area = &mut self.area;
        let mut layout = |window: &mut Window| match area {
            // A scroll area: the rows it holds are the ones laid out in it.
            Some(area) => {
                let (result, rows) = hold::collect(|| element(window));
                area.rows = rows;
                result
            }
            None => element(window),
        };
        if !named {
            return layout(window);
        }
        // Chromium names a focused keyboard scroller from the text inside
        // it, laid out or not (U22k2d1m10).
        let (result, text) = window.collect_text(layout);
        if let Some(frame) = self.keys.as_mut().and_then(|k| k.frame.as_mut()) {
            frame.name = scroller::name_from_contents(&text);
        }
        result
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // A scroll area: its keyboard scrolling in progress moves it before
        // it lays its content out for the frame (U22k2d1m13).
        if let Some(area) = self.area.as_mut() {
            let state = scroll::AreaState::of(id, window);
            *area.press.borrow_mut() = Rc::downgrade(&state);
            if state
                .glide()
                .step(&area.handle, cx.background_executor().now())
            {
                window.request_animation_frame();
            }
            // Then what it shows stays where it is, though its content
            // changed above: after the layout, which says where the rows
            // are now, and before the element places them (GF633).
            state.hold().keep(
                std::mem::take(&mut area.rows),
                &self.holding,
                &area.handle,
                state.glide(),
                bounds,
                window,
            );
            area.state = Some(state);
        }
        let inner = &mut self.inner;
        let mut element = |window: &mut Window| match inner {
            #[cfg(not(feature = "test-support"))]
            Inner::Plain(e) => e.prepaint(id, inspector, bounds, layout, window, cx),
            #[cfg(feature = "test-support")]
            Inner::Plain(e) => {
                Prepainted::Plain(e.prepaint(id, inspector, bounds, layout, window, cx))
            }
            #[cfg(feature = "test-support")]
            Inner::Seen(e) => {
                Prepainted::Seen(e.prepaint(id, inspector, bounds, same_mut(layout), window, cx))
            }
            Inner::Taken => unreachable!("the element is being moved"),
        };
        let texts = self.texts;
        let element = |window: &mut Window| match texts {
            Some(on) => window.with_a11y_texts(on, element),
            None => element(window),
        };
        // A screen reader's "scroll into view" of what is inside, as Tab's
        // reveal (GF925): in the area as it was last painted.
        let state = match self.area.as_ref().and_then(|area| area.state.clone()) {
            Some(area) => window.with_a11y_scroller(
                move |target, window, cx| match area.area() {
                    Some(area) => scroll::reveal_in(target, &area, window, cx),
                    None => target,
                },
                element,
            ),
            None => element(window),
        };
        let own = Element::id(self);
        if let Some(area) = self.area.as_mut() {
            area.prepaint_bars(own, bounds, window, cx);
        }
        if let Some(id) = id
            && (self.always_record || probe::enabled())
        {
            probe::record(id, self, bounds, window);
        }
        state
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Inside a scroll area: what Tab's focus scrolls into view. Before
        // the element paints, while this element's dispatch node is still
        // the active one (a child's paint makes its own active).
        if let Some(area) = scroll::current()
            && let Some(own) = Element::id(self)
        {
            scroll::listen(own, bounds, area, window);
        }
        // A scroll area: a press anywhere first forgets the last one, before
        // the areas it lands in (this one's listener is the element's own,
        // registered as it paints) say it is theirs (U22k2d1m11).
        if self.area.is_some() {
            window.on_mouse_event(|_: &MouseDownEvent, phase, window, cx| {
                if phase.capture() {
                    scroller::press_began(window, cx);
                }
            });
        }
        // This element's own scroll area, for what it paints inside it.
        let _entered = self.area.as_ref().map(|a| {
            let state = a.state.clone().unwrap_or_default();
            let entered = scroll::enter(
                &a.handle,
                a.axes,
                a.top_inset,
                a.listener.as_ref(),
                state.glide(),
            );
            state.painted(scroll::current());
            entered
        });
        // A keyboard scroller that is a stop: its keys, and Tab's reveal of
        // it in the areas around it.
        if let Some(keys) = &self.keys
            && let Some(focus) = keys.frame.as_ref().and_then(|f| f.focus.clone())
            && let Some(area) = scroll::current().filter(|_| self.area.is_some())
        {
            scroller::listen(focus, area, Element::id(self), window);
        }
        // GPUI registers actual Tab stops during paint, including controls
        // without an accessibility wrapper and cached children.
        let scan = self.keys.as_ref().and_then(|keys| {
            let frame = keys.frame.as_ref()?;
            Some((window.tab_stop_anchor(), frame.focus.as_ref()))
        });
        match (&mut self.inner, prepaint) {
            #[cfg(not(feature = "test-support"))]
            (Inner::Plain(e), prepaint) => {
                e.paint(id, inspector, bounds, layout, prepaint, window, cx)
            }
            #[cfg(feature = "test-support")]
            (Inner::Plain(e), Prepainted::Plain(prepaint)) => {
                e.paint(id, inspector, bounds, layout, prepaint, window, cx)
            }
            #[cfg(feature = "test-support")]
            (Inner::Seen(e), Prepainted::Seen(prepaint)) => e.paint(
                id,
                inspector,
                bounds,
                same_mut(layout),
                prepaint,
                window,
                cx,
            ),
            _ => unreachable!("an element is painted in the form it was prepainted in"),
        }
        if let Some((anchor, own)) = scan {
            self.key_found(window.has_tab_stop_since(anchor, own), window, cx);
        }
        if let Some(area) = self.area.as_mut() {
            for bar in &mut area.drawn {
                bar.paint(window, cx);
            }
        }
    }

    fn a11y_role(&self) -> Option<gpui_kit::Role> {
        inner!(&self.inner, e => e.a11y_role())
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        inner!(&self.inner, e => e.write_a11y_info(node));
        // A focused keyboard scroller's name from its contents, unless the
        // page labelled it.
        if let Some(name) = self
            .keys
            .as_ref()
            .and_then(|k| k.frame.as_ref())
            .and_then(|f| f.name.as_deref())
            && node.label().is_none()
        {
            node.set_label(name);
        }
        self.extra.write(node);
        if let Some(url) = &self.url {
            node.set_url(url.to_string());
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui_kit::A11ySubtreeBuilder,
    ) {
        match (&mut self.inner, prepaint) {
            #[cfg(not(feature = "test-support"))]
            (Inner::Plain(e), prepaint) => e.a11y_synthetic_children(prepaint, builder),
            #[cfg(feature = "test-support")]
            (Inner::Plain(e), Prepainted::Plain(prepaint)) => {
                e.a11y_synthetic_children(prepaint, builder)
            }
            #[cfg(feature = "test-support")]
            (Inner::Seen(e), Prepainted::Seen(prepaint)) => {
                e.a11y_synthetic_children(prepaint, builder)
            }
            _ => unreachable!("an element is painted in the form it was prepainted in"),
        }
    }
}
