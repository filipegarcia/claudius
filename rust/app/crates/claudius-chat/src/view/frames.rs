//! One redraw budget for the transcript's animations (U27a1).
//!
//! In the TS, `animate-pulse` (a running call's dot, a live ask's pill, a
//! running chip, a workflow's live summary, a streaming reply's header dot
//! (U27a1a), the jump pill's pending dot) and `animate-spin` (the working
//! row's and Restore files' `Loader2`) are CSS animations: the compositor
//! runs them and React never renders again. Here every frame of an
//! animation renders the transcript's visible rows again, so how often
//! that happens is ours to set: at most [`PULSE_FPS`] times a second, for
//! all of them together.
//!
//! GPUI's `Animation::with_max_fps` caps one animation on a clock of its
//! own: each element arms its own timer. Two of them on screen notify the
//! view twice a frame, and two that mount on different frames run out of
//! step, so the transcript is drawn twice as often as either asks. That is
//! the common case, not a corner: a running call's pulse always has the
//! working row's spinner under it, because the row shows for as long as
//! the turn runs (`MessageList.tsx:727-729`).
//!
//! So a view keeps one [`Frames`] timer, and every [`animated`] element asks
//! it for the next frame. Each element keeps its own phase, counted from
//! the frame it first rendered in, as `with_animation` does. Reduced motion
//! holds each one at phase 0 and asks for no frame (GPUI's rule for a
//! repeating animation; `globals.css` stills the CSS ones).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

use super::card_view::PULSE_FPS;

/// A view's frame timer, shared by its animations: set while a frame is
/// asked for.
#[derive(Clone, Default)]
pub(super) struct Frames(Rc<Cell<bool>>);

impl Frames {
    /// Asks for a frame `1 / PULSE_FPS` from now (it notifies the view
    /// being drawn), unless one is asked for already.
    fn request(&self, window: &mut Window, cx: &mut App) {
        if self.0.replace(true) {
            return;
        }
        let asked = self.0.clone();
        let view = window.current_view();
        window
            .spawn(cx, async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_secs_f32(1. / PULSE_FPS))
                    .await;
                asked.set(false);
                cx.update(move |_, cx| cx.notify(view)).ok();
            })
            .detach();
    }
}

/// Where a repeating animation of `cycle` is, `elapsed` after it started:
/// in `[0, 1)`.
pub(super) fn phase_at(elapsed: Duration, cycle: Duration) -> f32 {
    let cycle = cycle.as_nanos();
    if cycle == 0 {
        return 0.;
    }
    ((elapsed.as_nanos() % cycle) as f64 / cycle as f64) as f32
}

/// `el` animated without end, `animator` drawing it at each frame's phase,
/// its frames asked from `frames`; `id` keys its start.
pub(super) fn animated<E>(
    el: E,
    id: impl Into<ElementId>,
    cycle: Duration,
    frames: &Frames,
    animator: impl FnOnce(E, f32) -> E + 'static,
) -> Animated<E>
where
    E: IntoElement + 'static,
{
    Animated {
        id: id.into(),
        el: Some(el),
        cycle,
        frames: frames.clone(),
        animator: Some(Box::new(animator)),
    }
}

/// See [`animated`].
pub(super) struct Animated<E> {
    id: ElementId,
    el: Option<E>,
    cycle: Duration,
    frames: Frames,
    animator: Option<Box<dyn FnOnce(E, f32) -> E>>,
}

impl<E: IntoElement + 'static> IntoElement for Animated<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: IntoElement + 'static> Element for Animated<E> {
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
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let still = cx.reduce_motion();
        let now = cx.background_executor().now();
        let cycle = self.cycle;
        let phase = window.with_element_state(id.expect("an animation has an id"), |start, _| {
            let start = start.unwrap_or(now);
            let phase = if still {
                0.
            } else {
                phase_at(now - start, cycle)
            };
            (phase, start)
        });
        let el = self.el.take().expect("laid out once");
        let animator = self.animator.take().expect("laid out once");
        let mut el = animator(el, phase).into_any_element();
        if !still {
            self.frames.request(window, cx);
        }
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
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        el: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        el.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phase_runs_from_0_to_1_and_starts_over() {
        let s = Duration::from_secs(1);
        assert_eq!(phase_at(Duration::ZERO, s), 0.);
        assert_eq!(phase_at(Duration::from_millis(250), s), 0.25);
        assert_eq!(phase_at(Duration::from_millis(999), s), 0.999);
        assert_eq!(phase_at(s, s), 0.);
        assert_eq!(phase_at(Duration::from_millis(2_500), s), 0.5);
        assert_eq!(
            phase_at(Duration::from_millis(500), Duration::from_secs(2)),
            0.25
        );
        assert_eq!(phase_at(Duration::from_secs(3), Duration::ZERO), 0.);
    }
}
