//! Tailwind's `animate-pulse` for any page (U14c2): `--animate-pulse:
//! pulse 2s cubic-bezier(0.4, 0, 0.6, 1) infinite` with `@keyframes pulse {
//! 50% { opacity: .5 } }` (tailwindcss/theme.css). CSS runs the timing
//! function between each pair of keyframes, so the fade to 0.5 and the fade
//! back each ease on their own.
//!
//! [`pulse`] is a GPUI `with_animation`, so `App::reduce_motion` holds it
//! at full opacity, as `globals.css`'s reduced-motion rule stills the CSS
//! one. (The shell's tab dot and the chat's cards carry their own copies of
//! the same curve: `claudius-app/src/motion.rs`, `claudius-chat`'s
//! `pulse_opacity`.)

use std::time::Duration;

use gpui_kit::{Animation, AnimationElement, AnimationExt as _, ElementId, IntoElement, Styled};

/// `animate-pulse`'s cycle (`pulse 2s …`).
pub const PULSE: Duration = Duration::from_secs(2);

/// How often a pulse redraws, at most: a 2 s fade between 1 and 0.5 is
/// smooth at 30 frames a second, and it halves the redraws.
pub const PULSE_FPS: f32 = 30.;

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
pub fn pulse<E>(el: E, id: impl Into<ElementId>) -> AnimationElement<E>
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(
        id,
        Animation::new(PULSE).repeat().with_max_fps(PULSE_FPS),
        |el, phase| el.opacity(pulse_opacity(phase)),
    )
}
