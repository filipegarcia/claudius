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

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement, Interactivity, IntoElement, LayoutId, ParentElement, Pixels,
    StatefulInteractiveElement, StyleRefinement, Styled, Window,
    accesskit::{self, Invalid, Live},
};

use crate::probe;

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

/// An element whose AccessKit node also carries [`Extra`]: see the
/// [module docs](self).
pub struct A11yExtra<E> {
    inner: E,
    extra: Extra,
    /// [`crate::probe::Probe`] records whether or not the probe is enabled.
    always_record: bool,
}

impl<E> A11yExtra<E> {
    /// `inner` with no extra property yet.
    pub fn new(inner: E) -> Self {
        Self {
            inner,
            extra: Extra::default(),
            always_record: false,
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
        self.inner.style()
    }
}

impl<E: InteractiveElement> InteractiveElement for A11yExtra<E> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}

impl<E: StatefulInteractiveElement> StatefulInteractiveElement for A11yExtra<E> {}

impl<E: ParentElement> ParentElement for A11yExtra<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}

impl<E: Element> Element for A11yExtra<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector, window, cx)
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
        let state = self
            .inner
            .prepaint(id, inspector, bounds, layout, window, cx);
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
        self.inner
            .paint(id, inspector, bounds, layout, prepaint, window, cx)
    }

    fn a11y_role(&self) -> Option<gpui_kit::Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
        self.extra.write(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui_kit::A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder);
    }
}
