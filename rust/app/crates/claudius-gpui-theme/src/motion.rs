//! Tailwind's `animate-pulse` for any page (U14c2): `--animate-pulse:
//! pulse 2s cubic-bezier(0.4, 0, 0.6, 1) infinite` with `@keyframes pulse {
//! 50% { opacity: .5 } }` (tailwindcss/theme.css). CSS runs the timing
//! function between each pair of keyframes, so the fade to 0.5 and the fade
//! back each ease on their own.
//!
//! [`pulse`] and [`spin`] (`animate-spin`) don't draw the window again
//! (GF836): a browser's compositor runs the CSS ones, and here the window
//! changes the finished picture (`Window::with_live`), 30 times a second for
//! all of them together. `App::reduce_motion` holds them at their first look,
//! as `globals.css`'s reduced-motion rule stills the CSS ones, and one that
//! isn't on screen costs nothing.

use std::time::Duration;

use gpui_kit::{
    AnyElement, App, Bounds, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement as _, IntoElement, LayoutId, Motion, ParentElement as _, Pixels,
    SharedString, Styled as _, Wave, Window, div,
};

/// `animate-pulse`'s cycle (`pulse 2s …`).
pub const PULSE: Duration = Duration::from_secs(2);

/// `animate-spin`'s turn (`spin 1s linear infinite`).
pub const SPIN: Duration = Duration::from_secs(1);

/// CSS `cubic-bezier(x1, y1, x2, y2)` at progress `x` (clamped to 0..=1):
/// the curve's y where its x is `x`. x is monotonic for `x1, x2` in 0..=1,
/// so a bisection finds the curve's parameter; 30 halvings are below a
/// millionth.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    let bez = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.;
        if bez(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(y1, y2, (lo + hi) / 2.)
}

/// The pulsing element's opacity at `phase` (taken modulo 1) of a
/// [`PULSE`] cycle: 1 → 0.5 at the half → 1, each half eased by
/// `cubic-bezier(0.4, 0, 0.6, 1)`.
pub fn pulse_opacity(phase: f32) -> f32 {
    let phase = phase.rem_euclid(1.);
    let ease = |p: f32| cubic_bezier(0.4, 0., 0.6, 1., p);
    if phase < 0.5 {
        1. - 0.5 * ease(phase * 2.)
    } else {
        0.5 + 0.5 * ease((phase - 0.5) * 2.)
    }
}

/// `animate-pulse` on `el`; `id` keys the animation's clock (one per
/// pulsing element, stable across renders).
pub fn pulse<E: IntoElement + 'static>(el: E, id: impl Into<ElementId>) -> Moving<E> {
    Moving {
        el: Some(el),
        id: id.into(),
        kind: Kind::Pulse,
    }
}

/// `animate-spin` on `el`, an icon; `id` keys the animation's clock.
pub fn spin<E: IntoElement + 'static>(el: E, id: impl Into<ElementId>) -> Moving<E> {
    Moving {
        el: Some(el),
        id: id.into(),
        kind: Kind::Spin,
    }
}

/// [`spin`] in a box of its own: `id` is the animation's key and the
/// selector a test finds it by.
pub fn spinning<E: IntoElement + 'static>(icon: E, id: impl Into<SharedString>) -> Div {
    let id = id.into();
    let selector = id.clone();
    div()
        .debug_selector(move || selector.to_string())
        .flex()
        .flex_none()
        .child(spin(icon, ElementId::Name(id)))
}

#[derive(Clone, Copy)]
enum Kind {
    Pulse,
    Spin,
}

/// See [`pulse`] and [`spin`].
pub struct Moving<E> {
    el: Option<E>,
    id: ElementId,
    kind: Kind,
}

impl<E: IntoElement + 'static> IntoElement for Moving<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: IntoElement + 'static> Element for Moving<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
    ) -> (LayoutId, AnyElement) {
        let mut el = self.el.take().expect("laid out once").into_any_element();
        (el.request_layout(window, cx), el)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        el: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        el.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        el: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = cx.background_executor().now();
        // A cycle starts at the first paint, and goes on over the next ones.
        let start = window.with_element_state(id.expect("it has an id"), |start, _| {
            let start = start.unwrap_or(now);
            (start, start)
        });
        let (wave, cycle) = match self.kind {
            Kind::Pulse => (Wave::Opacity(pulse_opacity), PULSE),
            Kind::Spin => (Wave::Turn(bounds.center()), SPIN),
        };
        window.with_live(Motion { wave, cycle, start }, |window| el.paint(window, cx));
    }
}
