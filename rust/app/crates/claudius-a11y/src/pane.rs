//! Pane names (U32): the React UI's `data-pane-name`, which the pane-name
//! overlay (`components/overlays/PaneLabelsOverlay.tsx`) finds with
//! `document.querySelectorAll("[data-pane-name]")` and measures with
//! `getBoundingClientRect()`.
//!
//! - [`PaneExt::pane`] names an element: `div()….pane("left-nav")`, or a
//!   view, `status.pane("chat-header")`. The [`Pane`] it returns is the
//!   element and its name, with no layout node, id, focus stop or
//!   accessibility node of its own (as [`crate::A11yExtra`]): put it last
//!   in a builder chain.
//! - [`collect`] is the element that reads them: drawn after the named
//!   elements, it hands the ones this frame drew before it to a closure, in
//!   paint order, and draws what the closure returns over its own bounds.
//!
//! A frame records only while a [`collect`] is drawn: its layout (which
//! GPUI runs for the whole tree before any prepaint) turns recording on for
//! its window, each [`Pane`]'s prepaint then adds its bounds, and the
//! collector's own prepaint takes the list and turns recording off. A frame
//! without one costs each pane one global lookup. Two things a collector
//! can't see:
//! - a pane prepainted after it: one later in the tree, or inside a
//!   `deferred` element (GPUI prepaints those after the tree);
//! - a pane inside a cached view (`Entity::cached`) whose prepaint GPUI
//!   reuses from an earlier frame: the pane's prepaint doesn't run, so it
//!   isn't recorded. Draw such a view uncached while a collector is drawn.
//!
//! [`OpenPaneLabels`] is the `claudius:open-pane-labels` event
//! (`PANE_LABELS_EVENT`, PaneLabelsHost.tsx:15) as a GPUI action: any view
//! dispatches it (`window.dispatch_action(Box::new(OpenPaneLabels), cx)`),
//! and the app's shell opens the overlay.

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, Global, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, Refineable as _, SharedString, Style,
    StyleRefinement, Styled as _, Window, accesskit,
};

gpui_kit::actions!(
    pane_labels,
    [
        /// Opens the pane-name overlay (`claudius:open-pane-labels`).
        OpenPaneLabels
    ]
);

/// A named region as a frame drew it: one `[data-pane-name]` node and its
/// `getBoundingClientRect()`.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneRect {
    /// The `data-pane-name`.
    pub name: SharedString,
    /// Where it was laid out, in window coordinates (scrolled, not clipped).
    pub bounds: Bounds<Pixels>,
    /// The part of it its ancestors' clipping leaves on screen (`None`:
    /// none): where the pointer can hit it.
    pub visible: Option<Bounds<Pixels>>,
}

impl PaneRect {
    /// Whether `point` is on the visible part of it.
    pub fn hit(&self, point: Point<Pixels>) -> bool {
        self.visible.is_some_and(|v| v.contains(&point))
    }
}

/// The innermost named region under `point` (`elementFromPoint(x, y)
/// .closest("[data-pane-name]")`, PaneLabelsOverlay.tsx:74-76): of the
/// regions whose visible part holds it, the last in paint order. A region
/// nested in another is painted after it, and of two that overlap the later
/// one is on top, which is what `elementFromPoint` hits.
pub fn innermost(panes: &[PaneRect], point: Point<Pixels>) -> Option<usize> {
    panes.iter().rposition(|p| p.hit(point))
}

/// The panes the frame being drawn has prepainted so far, while a
/// [`collect`] is being drawn (a window draws its whole frame, layout to
/// paint, before another window draws).
#[derive(Default)]
struct Panes(Option<Vec<PaneRect>>);

impl Global for Panes {}

/// An element with a pane name: see [`PaneExt::pane`].
pub struct Pane<E> {
    name: SharedString,
    inner: E,
}

/// Names any element (`data-pane-name`).
pub trait PaneExt: IntoElement + Sized {
    /// The element, recorded as `name` in each frame a [`collect`] draws.
    fn pane(self, name: impl Into<SharedString>) -> Pane<Self::Element> {
        Pane {
            name: name.into(),
            inner: self.into_element(),
        }
    }
}

impl<E: IntoElement> PaneExt for E {}

impl<E: Element> IntoElement for Pane<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: Element> Element for Pane<E> {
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
        // Before the element's own prepaint, so a region comes before the
        // regions inside it (document order).
        record(&self.name, bounds, window, cx);
        self.inner
            .prepaint(id, inspector, bounds, layout, window, cx)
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
        self.inner.write_a11y_info(node)
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui_kit::A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder)
    }
}

/// Whether a frame is being recorded now: only between a [`collect`]'s
/// layout and its prepaint.
pub fn recording(cx: &App) -> bool {
    cx.try_global::<Panes>().is_some_and(|p| p.0.is_some())
}

/// Adds a pane to the frame being recorded, if one is.
fn record(name: &SharedString, bounds: Bounds<Pixels>, window: &Window, cx: &mut App) {
    if !recording(cx) {
        return;
    }
    let seen = bounds.intersect(&window.content_mask().bounds);
    let Some(panes) = cx.global_mut::<Panes>().0.as_mut() else {
        return;
    };
    panes.push(PaneRect {
        name: name.clone(),
        bounds,
        visible: (seen.size.width > Pixels::ZERO && seen.size.height > Pixels::ZERO)
            .then_some(seen),
    });
}

/// What a [`collect`] draws, from the panes and its own bounds.
type Draw = Box<dyn FnOnce(Vec<PaneRect>, Bounds<Pixels>, &mut Window, &mut App) -> AnyElement>;

/// An element that fills its parent (`absolute inset-0`) and draws
/// `draw(panes, bounds, …)` over it, `panes` being the named regions this
/// frame drew before it, in paint order: see the [module docs](self).
pub fn collect(
    draw: impl FnOnce(Vec<PaneRect>, Bounds<Pixels>, &mut Window, &mut App) -> AnyElement + 'static,
) -> Collect {
    Collect {
        draw: Some(Box::new(draw)),
    }
}

/// See [`collect`].
pub struct Collect {
    draw: Option<Draw>,
}

impl IntoElement for Collect {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Collect {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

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
        // Every element's layout comes before any prepaint: from here on,
        // this frame's panes record.
        cx.default_global::<Panes>().0 = Some(Vec::new());
        let mut style = Style::default();
        style.refine(&StyleRefinement::default().absolute().inset_0());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let panes = cx.default_global::<Panes>().0.take().unwrap_or_default();
        let draw = self.draw.take()?;
        let mut element = draw(panes, bounds, window, cx);
        element.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        Some(element)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        element: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(element) = element {
            element.paint(window, cx);
        }
    }
}
