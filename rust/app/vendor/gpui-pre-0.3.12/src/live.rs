//! Claudius GF836: parts of a painted window that keep moving without a new
//! draw, as a browser's compositor runs a CSS animation.
//!
//! A pulse changes only the opacity of what an element painted and a spin only
//! how it is turned, and the finished [`crate::Scene`] holds both for each
//! primitive. So the window changes them there, [`FPS`] times a second and for
//! all of them at once, and presents the scene again. No view renders, and
//! nothing is laid out or painted.

use std::time::Duration;

use scheduler::Instant;

use crate::{Pixels, Point, Primitive, TransformationMatrix, radians};

/// How often moving parts are shown anew, at most.
pub(crate) const FPS: u32 = 30;

/// How a part moves, in cycles without end.
#[derive(Clone, Copy, Debug)]
pub enum Wave {
    /// Its opacity is this function's of the phase (0 to 1), times its own.
    Opacity(fn(f32) -> f32),
    /// It turns clockwise around this point of the window, once per cycle.
    /// Only sprites of one color turn (an SVG's, or a glyph's).
    Turn(Point<Pixels>),
}

/// A movement, for [`crate::Window::with_live`].
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    /// How it moves.
    pub wave: Wave,
    /// How long a cycle takes.
    pub cycle: Duration,
    /// When the first cycle began.
    pub start: Instant,
}

impl Motion {
    fn phase(&self, now: Instant) -> f32 {
        let cycle = self.cycle.as_nanos().max(1);
        let elapsed = now.saturating_duration_since(self.start).as_nanos();
        ((elapsed % cycle) as f64 / cycle as f64) as f32
    }
}

/// A movement in a scene, its center in the scene's pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SceneLive {
    pub live: Motion,
    pub scale_factor: f32,
}

/// What a movement does to a primitive at one moment.
#[derive(Clone, Copy)]
pub(crate) enum Look {
    Opacity(f32),
    Turn(TransformationMatrix),
}

impl SceneLive {
    /// Its look at `now`; at phase 0 when `still` (reduced motion).
    pub fn look(&self, now: Instant, still: bool) -> Look {
        let phase = if still { 0. } else { self.live.phase(now) };
        match self.live.wave {
            Wave::Opacity(at) => Look::Opacity(at(phase)),
            Wave::Turn(center) => {
                let center = center.scale(self.scale_factor);
                let back = center.map(|c| crate::ScaledPixels(-c.0));
                Look::Turn(
                    TransformationMatrix::unit()
                        .translate(center)
                        .rotate(radians(phase * std::f32::consts::TAU))
                        .translate(back),
                )
            }
        }
    }
}

impl Look {
    pub fn apply(self, primitive: &mut Primitive) {
        match (self, primitive) {
            (Look::Opacity(o), Primitive::Shadow(p)) => p.color = p.color.opacity(o),
            (Look::Opacity(o), Primitive::Quad(p)) => {
                p.background = p.background.opacity(o);
                p.border_color = p.border_color.opacity(o);
            }
            (Look::Opacity(o), Primitive::Path(p)) => p.color = p.color.opacity(o),
            (Look::Opacity(o), Primitive::Underline(p)) => p.color = p.color.opacity(o),
            (Look::Opacity(o), Primitive::MonochromeSprite(p)) => p.color = p.color.opacity(o),
            (Look::Opacity(o), Primitive::SubpixelSprite(p)) => p.color = p.color.opacity(o),
            (Look::Opacity(o), Primitive::PolychromeSprite(p)) => p.opacity *= o,
            (Look::Turn(t), Primitive::MonochromeSprite(p)) => {
                p.transformation = t.compose(p.transformation)
            }
            (Look::Turn(t), Primitive::SubpixelSprite(p)) => {
                p.transformation = t.compose(p.transformation)
            }
            _ => {}
        }
    }
}

/// The time from `origin` to the next beat after `now`: beat `n` is `n / FPS`
/// seconds after `origin`, so movements that began at different times share
/// their frames, and a late frame doesn't move the ones after it.
pub(crate) fn until_next_beat(origin: Instant, now: Instant) -> Duration {
    const SECOND: u128 = 1_000_000_000;
    let elapsed = now.saturating_duration_since(origin).as_nanos();
    let beat = elapsed * u128::from(FPS) / SECOND + 1;
    let at = (beat * SECOND).div_ceil(u128::from(FPS));
    Duration::from_nanos((at - elapsed) as u64)
}
