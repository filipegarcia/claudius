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
//! - with the crate's `test-support` feature (test builds only), a wrapped
//!   `Stateful<Div>` is also registered with gpui-base's test observation,
//!   so gpui-kit's `find_by_label` / `find_all_by_role` see it (U21b1): see
//!   [`A11yExtra`]'s own docs.

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement, Interactivity, IntoElement, LayoutId, ParentElement, Pixels, ScrollHandle,
    SharedString, StatefulInteractiveElement, StyleRefinement, Styled, Window,
    accesskit::{self, Invalid, Live},
    px,
};

use crate::{probe, scroll};

/// The extra properties, each written only when set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    /// `aria-live`: `Polite` or `Assertive` (`Off` is written too).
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
    /// Only while [`A11yExtra::observe`] moves the element.
    #[cfg(feature = "test-support")]
    Taken,
}

/// `$body` on the wrapped element, whichever form it is in.
macro_rules! inner {
    ($inner:expr, $e:ident => $body:expr) => {
        match $inner {
            Inner::Plain($e) => $body,
            #[cfg(feature = "test-support")]
            Inner::Seen($e) => $body,
            #[cfg(feature = "test-support")]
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
        }
    }

    pub(crate) fn recording(inner: E) -> Self {
        Self {
            always_record: true,
            ..Self::new(inner)
        }
    }

    /// The properties it writes.
    pub fn extra(&self) -> Extra {
        self.extra
    }

    /// A live region: assistive technology reads its value (or name) out
    /// when it changes, `Polite`ly after what it is reading or
    /// `Assertive`ly at once.
    pub fn a11y_live(mut self, live: Live) -> Self {
        self.extra.live = Some(live);
        self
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

    /// The URL a `Role::Link` control opens (`<a href=…>`).
    pub fn a11y_url(mut self, url: impl Into<SharedString>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// The element is the scroll area that scrolls through `handle`
    /// ([`crate::FocusScroll::scroll_focus_into_view`]).
    pub(crate) fn scroll_area(mut self, handle: &ScrollHandle, axes: scroll::Axes) -> Self {
        let prev = self.area.take();
        self.area = Some(ScrollArea {
            handle: handle.clone(),
            axes,
            top_inset: prev.as_ref().map_or(px(0.), |a| a.top_inset),
            listener: prev.and_then(|a| a.listener),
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

/// Starts an [`A11yExtra`] on any element: `.a11y_live(..)`,
/// `.a11y_modal(..)`, …, or `.a11y()` with none (an element the probe
/// records).
pub trait A11yExt: Element + Sized {
    /// The element in an [`A11yExtra`] with no extra property.
    fn a11y(self) -> A11yExtra<Self> {
        A11yExtra::new(self)
    }

    /// See [`A11yExtra::a11y_live`].
    fn a11y_live(self, live: Live) -> A11yExtra<Self> {
        A11yExtra::new(self).a11y_live(live)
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
        #[cfg(feature = "test-support")]
        self.observe();
        match &mut self.inner {
            Inner::Plain(e) => e.request_layout(id, inspector, window, cx),
            #[cfg(feature = "test-support")]
            Inner::Seen(e) => {
                let (layout, state) = e.request_layout(id, inspector, window, cx);
                (layout, same(state))
            }
            #[cfg(feature = "test-support")]
            Inner::Taken => unreachable!("the element is being moved"),
        }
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
        let state = match &mut self.inner {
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
            #[cfg(feature = "test-support")]
            Inner::Taken => unreachable!("the element is being moved"),
        };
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
        // This element's own scroll area, for what it paints inside it.
        let _entered = self
            .area
            .as_ref()
            .map(|a| scroll::enter(&a.handle, a.axes, a.top_inset, a.listener.as_ref()));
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
            #[cfg(feature = "test-support")]
            _ => unreachable!("an element is painted in the form it was prepainted in"),
        }
    }

    fn a11y_role(&self) -> Option<gpui_kit::Role> {
        inner!(&self.inner, e => e.a11y_role())
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        inner!(&self.inner, e => e.write_a11y_info(node));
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
            #[cfg(feature = "test-support")]
            _ => unreachable!("an element is painted in the form it was prepainted in"),
        }
    }
}
