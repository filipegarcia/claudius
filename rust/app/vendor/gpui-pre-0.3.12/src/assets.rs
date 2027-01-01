use crate::{DevicePixels, Pixels, Result, SharedString, Size, size};
use smallvec::SmallVec;

use image::{Delay, Frame};
use std::{
    borrow::Cow,
    fmt,
    hash::Hash,
    num::NonZeroU32,
    sync::OnceLock,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    time::Duration,
};

use scheduler::Instant;

/// A source of assets for this app to use.
pub trait AssetSource: 'static + Send + Sync {
    /// Load the given asset from the source path.
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>>;

    /// List the assets at the given path.
    fn list(&self, path: &str) -> Result<Vec<SharedString>>;
}

impl AssetSource for () {
    fn load(&self, _path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(None)
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

/// A unique identifier for the image cache
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ImageId(pub usize);

#[derive(PartialEq, Eq, Hash, Clone)]
#[expect(missing_docs)]
pub struct RenderImageParams {
    pub image_id: ImageId,
    pub frame_index: usize,
}

/// A cached and processed image, in BGRA format
pub struct RenderImage {
    /// The ID associated with this image
    pub id: ImageId,
    /// The scale factor of this image on render.
    pub(crate) scale_factor: f32,
    data: SmallVec<[Frame; 1]>,
    reel: Option<Reel>,
}

/// Claudius GF902: how the frames of a moving picture follow each other.
struct Reel {
    /// When each frame ends, from the start.
    ends: Vec<Duration>,
    /// How often it plays, if not for ever.
    plays: Option<NonZeroU32>,
    /// When it was first painted.
    start: OnceLock<Instant>,
    /// Its textures were given back: it waits to be painted again.
    gone: AtomicBool,
}

impl PartialEq for RenderImage {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for RenderImage {}

impl RenderImage {
    /// Create a new image from the given data.
    pub fn new(data: impl Into<SmallVec<[Frame; 1]>>) -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

        Self {
            id: ImageId(NEXT_ID.fetch_add(1, SeqCst)),
            scale_factor: 1.0,
            data: data.into(),
            reel: None,
        }
    }

    /// Claudius GF902: a picture whose frames follow each other wherever it is painted,
    /// `plays` times or for ever, without a draw (see [`crate::Window::with_live`]).
    pub(crate) fn moving(frames: SmallVec<[Frame; 1]>, plays: Option<NonZeroU32>) -> Self {
        let mut image = Self::new(frames);
        if image.data.len() > 1 {
            let mut end = Duration::ZERO;
            let ends = image.data.iter().map(|frame| {
                end += Duration::from(frame.delay());
                end
            });
            image.reel = Some(Reel {
                ends: ends.collect(),
                plays,
                start: OnceLock::new(),
                gone: AtomicBool::new(false),
            });
        }
        image
    }

    /// Whether its frames follow each other by themselves.
    pub(crate) fn moves(&self) -> bool {
        self.reel.is_some()
    }

    /// The frame shown at `now`, and how long until the next one.
    pub(crate) fn frame_at(&self, now: Instant) -> (usize, Option<Duration>) {
        let Some(reel) = &self.reel else {
            return (0, None);
        };
        let last = self.data.len() - 1;
        let cycle = reel.ends[last].as_nanos().max(1);
        let start = *reel.start.get_or_init(|| now);
        let elapsed = now.saturating_duration_since(start).as_nanos();
        if reel
            .plays
            .is_some_and(|plays| elapsed / cycle >= u128::from(plays.get()))
        {
            return (last, None);
        }
        let within = Duration::from_nanos((elapsed % cycle) as u64);
        let frame = reel.ends.partition_point(|end| *end <= within).min(last);
        (frame, Some(reel.ends[frame].saturating_sub(within)))
    }

    /// Whether its textures were given back since it was last painted.
    pub(crate) fn is_gone(&self) -> bool {
        self.reel.as_ref().is_some_and(|reel| reel.gone.load(SeqCst))
    }

    pub(crate) fn set_gone(&self, gone: bool) {
        if let Some(reel) = &self.reel {
            reel.gone.store(gone, SeqCst);
        }
    }

    /// Convert this image into a byte slice.
    pub fn as_bytes(&self, frame_index: usize) -> Option<&[u8]> {
        self.data
            .get(frame_index)
            .map(|frame| frame.buffer().as_raw().as_slice())
    }

    /// Get the size of this image, in pixels.
    pub fn size(&self, frame_index: usize) -> Size<DevicePixels> {
        self.data
            .get(frame_index)
            .map(|frame| {
                let (width, height) = frame.buffer().dimensions();
                size(width.into(), height.into())
            })
            .unwrap_or_default()
    }

    /// Get the size of this image, in pixels for display, adjusted for the scale factor.
    pub(crate) fn render_size(&self, frame_index: usize) -> Size<Pixels> {
        self.size(frame_index)
            .map(|v| (v.0 as f32 / self.scale_factor).into())
    }

    /// Get the delay of this frame from the previous
    pub fn delay(&self, frame_index: usize) -> Delay {
        self.data
            .get(frame_index)
            .map(|frame| frame.delay())
            .unwrap_or(Delay::from_numer_denom_ms(100, 1))
    }

    /// Get the number of frames for this image.
    pub fn frame_count(&self) -> usize {
        self.data.len()
    }
}

impl fmt::Debug for RenderImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageData")
            .field("id", &self.id)
            .field("size", &self.data.first().map(|f| f.buffer().dimensions()))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smallvec::SmallVec;

    #[test]
    fn empty_render_image_does_not_panic() {
        let image = RenderImage::new(SmallVec::new());
        assert_eq!(image.frame_count(), 0);
        assert_eq!(image.size(0), Size::default());
        assert_eq!(image.as_bytes(0), None);
        assert_eq!(image.render_size(0), Size::default());
        assert_eq!(image.delay(0), Delay::from_numer_denom_ms(100, 1));
        let _ = format!("{image:?}");
    }
}
