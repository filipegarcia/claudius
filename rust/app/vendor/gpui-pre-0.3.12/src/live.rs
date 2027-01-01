//! Claudius GF836: parts of a painted window that keep moving without a new
//! draw, as a browser's compositor runs a CSS animation.
//!
//! A pulse changes only the opacity of what an element painted and a spin only
//! how it is turned, and the finished [`crate::Scene`] holds both for each
//! primitive. So the window changes them there, [`FPS`] times a second and for
//! all of them at once, and presents the scene again. No view renders, and
//! nothing is laid out or painted.

use std::{sync::Arc, time::Duration};

use scheduler::Instant;

use crate::{
    AtlasTile, Bounds, Pixels, Point, Primitive, RenderImage, TransformationMatrix, radians,
};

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

/// A movement in a scene.
#[derive(Clone)]
pub(crate) enum SceneLive {
    Motion {
        live: Motion,
        /// Takes its center to the scene's pixels.
        scale_factor: f32,
    },
    /// Claudius GF902: a picture's frames, one after the other.
    Frames(Frames),
}

/// A moving picture's place in the window.
#[derive(Clone)]
pub(crate) struct Frames {
    pub image: Arc<RenderImage>,
    /// Where the whole picture would be, and the part of it that is painted.
    pub full: Bounds<Pixels>,
    pub visible: Bounds<Pixels>,
}

/// What a movement does to a primitive at one moment.
#[derive(Clone, Copy)]
pub(crate) enum Look {
    Opacity(f32),
    Turn(TransformationMatrix),
    Tile(AtlasTile),
}

/// When what moves looks different next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// At the next beat.
    Beat,
    After(Duration),
}

impl SceneLive {
    /// Its look at `now`, and when that changes; at phase 0 when `still` (reduced
    /// motion). `tile` finds the texture of a picture's frame.
    pub fn look(
        &self,
        now: Instant,
        still: bool,
        tile: &mut dyn FnMut(&Frames, usize) -> Option<AtlasTile>,
    ) -> (Option<Look>, Option<Next>) {
        let (live, scale_factor) = match self {
            SceneLive::Motion { live, scale_factor } => (live, *scale_factor),
            SceneLive::Frames(frames) => {
                let (frame, after) = if still {
                    (0, None)
                } else {
                    frames.image.frame_at(now)
                };
                return (tile(frames, frame).map(Look::Tile), after.map(Next::After));
            }
        };
        let phase = if still { 0. } else { live.phase(now) };
        let look = match live.wave {
            Wave::Opacity(at) => Look::Opacity(at(phase)),
            Wave::Turn(center) => {
                let center = center.scale(scale_factor);
                let back = center.map(|c| crate::ScaledPixels(-c.0));
                Look::Turn(
                    TransformationMatrix::unit()
                        .translate(center)
                        .rotate(radians(phase * std::f32::consts::TAU))
                        .translate(back),
                )
            }
        };
        (Some(look), Some(Next::Beat))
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
            (Look::Tile(tile), Primitive::PolychromeSprite(p)) => p.tile = tile,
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

/// How long from `now` until what changes `next` is shown anew: on a beat, so that
/// everything that moves shares its frames.
pub(crate) fn until(next: Next, origin: Instant, now: Instant) -> Duration {
    match next {
        Next::Beat => until_next_beat(origin, now),
        Next::After(wait) => {
            // A change right on a beat is shown with it.
            let wait = wait.saturating_sub(Duration::from_nanos(1));
            wait + until_next_beat(origin, now + wait)
        }
    }
}
