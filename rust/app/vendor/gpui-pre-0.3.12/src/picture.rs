//! Claudius: the one decoder for every picture drawn from bytes.
//!
//! It goes by the picture's content rather than its declared type, reads the frames of one
//! that moves up to a limit, and keeps the picture no larger than it can be drawn.

use crate::{ImageFormat, RenderImage, Result};
use anyhow::{Context as _, ensure};
use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::metadata::{LoopCount, Orientation};
use image::{
    AnimationDecoder, Delay, DynamicImage, Frame, Frames, ImageDecoder, Limits, Rgba, RgbaImage,
};
use smallvec::SmallVec;
use std::io::Cursor;
use std::num::NonZeroU32;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The largest picture that is decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PictureLimits {
    /// Its size once decoded.
    pub bytes: u64,
    /// Width by height.
    pub pixels: u64,
}

impl PictureLimits {
    /// Enough for a 50 megapixel photo or a 1280 by 50,000 screenshot.
    pub const DEFAULT: Self = Self {
        bytes: 256 * 1024 * 1024,
        pixels: 1 << 26,
    };
}

/// How large a decoded picture is kept: scaled down, with its shape, to meet each bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PictureFit {
    /// The shorter side, in pixels; for a picture drawn cropped to a small box.
    pub short: u32,
    /// The longer side, in pixels.
    pub long: u32,
    /// Width by height.
    pub pixels: u64,
}

impl PictureFit {
    /// As large as anything is drawn.
    pub const FULL: Self = Self {
        short: u32::MAX,
        long: 8192,
        pixels: 1 << 24,
    };

    /// What `width` by `height` is multiplied by to meet the bounds, at most 1.
    pub(crate) fn scale(&self, width: f64, height: f64) -> f64 {
        (f64::from(self.short) / width.min(height))
            .min(f64::from(self.long) / width.max(height))
            .min((self.pixels as f64 / (width * height)).sqrt())
            .min(1.0)
    }
}

/// Pictures larger than this once decoded are decoded one at a time.
const LARGE: u64 = 32 * 1024 * 1024;

/// Held while a large picture is decoded or drawn.
pub(crate) fn one_large_at_a_time() -> MutexGuard<'static, ()> {
    static LARGE_DECODE: Mutex<()> = Mutex::new(());
    LARGE_DECODE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Claudius GF902: the most frames a moving picture has, and the most pixels
/// of them that are decoded. One with more stays still.
const MAX_FRAMES: usize = 4096;
const MAX_FRAME_PIXELS: u64 = 1 << 29;

/// The format `bytes` are in, by their content; `declared` only when the content doesn't say.
/// `None` for one that isn't drawn.
pub fn picture_format(bytes: &[u8], declared: Option<ImageFormat>) -> Option<ImageFormat> {
    let b = bytes;
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        Some(ImageFormat::Tiff)
    } else if b.starts_with(&[0, 0, 1, 0]) {
        Some(ImageFormat::Ico)
    } else if b.starts_with(b"BM") {
        Some(ImageFormat::Bmp)
    } else if b.len() >= 12 && &b[4..8] == b"ftyp" {
        // AVIF and HEIC: no decoder here.
        None
    } else if b[..b.len().min(1024)].windows(4).any(|w| w == b"<svg") {
        Some(ImageFormat::Svg)
    } else {
        declared
    }
}

/// Claudius GF906: whether a picture is shown on its side, its width being the
/// height its header names: by the orientation in its metadata.
pub fn picture_is_turned(bytes: &[u8]) -> bool {
    let format = match picture_format(bytes, None) {
        Some(ImageFormat::Jpeg) => image::ImageFormat::Jpeg,
        Some(ImageFormat::Png) => image::ImageFormat::Png,
        Some(ImageFormat::Webp) => image::ImageFormat::WebP,
        Some(ImageFormat::Tiff) => image::ImageFormat::Tiff,
        _ => return false,
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(own_buffers(LARGE));
    let orientation = reader
        .into_decoder()
        .and_then(|mut decoder| decoder.orientation());
    matches!(
        orientation,
        Ok(Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH)
    )
}

/// Decodes a picture other than an SVG: upright, scaled to `fit`, with every frame of
/// one that moves (GF902). One over `limits` is an error, found before it is decoded.
#[doc(hidden)]
pub fn decode_raster(
    bytes: &[u8],
    format: ImageFormat,
    limits: &PictureLimits,
    fit: &PictureFit,
) -> Result<RenderImage> {
    let format = match format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Webp => {
            let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
            if decoder.has_animation() {
                let _ = decoder.set_background_color(Rgba([0, 0, 0, 0]));
                let sized = Sizes::of(&mut decoder, limits, fit)?;
                let plays = match decoder.loop_count() {
                    LoopCount::Infinite => None,
                    LoopCount::Finite(plays) => Some(plays),
                };
                return decode_frames(decoder.into_frames(), plays, &sized, limits, fit);
            }
            return decode_from(decoder, limits, fit);
        }
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(Cursor::new(bytes))?;
            let sized = Sizes::of(&mut decoder, limits, fit)?;
            // A frame has a size of its own, besides the picture's, of which there are two.
            let frame = if sized.total > LARGE {
                limits.bytes
            } else {
                limits.bytes.min(LARGE)
            };
            decoder.set_limits(own_buffers(frame.saturating_add(2 * sized.total)))?;
            // Browsers play one that names no count once, and else once more than it says.
            let counted = bytes.windows(11).any(|name| name == b"NETSCAPE2.0");
            let plays = match decoder.loop_count() {
                _ if !counted => Some(NonZeroU32::MIN),
                LoopCount::Infinite => None,
                LoopCount::Finite(more) => Some(more.saturating_add(1)),
            };
            return decode_frames(decoder.into_frames(), plays, &sized, limits, fit);
        }
        ImageFormat::Bmp => image::ImageFormat::Bmp,
        ImageFormat::Tiff => image::ImageFormat::Tiff,
        ImageFormat::Ico => image::ImageFormat::Ico,
        ImageFormat::Pnm => image::ImageFormat::Pnm,
        ImageFormat::Svg => anyhow::bail!("an SVG has no pixels of its own"),
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(own_buffers(limits.bytes.saturating_add(LARGE)));
    let decoder = reader.into_decoder().context("creating image decoder")?;
    decode_from(decoder, limits, fit)
}

/// What a decoder may take besides the picture itself.
fn own_buffers(bytes: u64) -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(bytes);
    limits
}

/// A picture's size, and the one it is kept at.
struct Sizes {
    width: u32,
    height: u32,
    /// Its bytes once decoded.
    total: u64,
    orientation: Orientation,
    /// The kept size, if it is smaller.
    smaller: Option<(u32, u32)>,
    /// The part of its sides that is kept.
    kept: f32,
}

impl Sizes {
    fn of(
        decoder: &mut impl ImageDecoder,
        limits: &PictureLimits,
        fit: &PictureFit,
    ) -> Result<Self> {
        let (width, height) = decoder.dimensions();
        let pixels = u64::from(width) * u64::from(height);
        let total = decoder.total_bytes();
        ensure!(pixels > 0, "the picture is empty");
        ensure!(
            pixels <= limits.pixels && total <= limits.bytes,
            "a {width} by {height} picture is too large to show"
        );
        let orientation = decoder
            .orientation()
            .context("reading decoder's orientation")?;
        let scale = fit.scale(f64::from(width), f64::from(height));
        let scaled = |side: u32| ((f64::from(side) * scale) as u32).max(1);
        // The longer side rounds the least.
        let long = width.max(height);
        Ok(Self {
            width,
            height,
            total,
            orientation,
            smaller: (scale < 1.0).then(|| (scaled(width), scaled(height))),
            kept: if scale < 1.0 {
                scaled(long) as f32 / long as f32
            } else {
                1.0
            },
        })
    }

    /// What is kept of a frame: scaled, upright, in the order of colors that is drawn.
    fn keep(&self, mut image: DynamicImage) -> RgbaImage {
        if let Some((width, height)) = self.smaller {
            image = image.thumbnail_exact(width, height);
        }
        image.apply_orientation(self.orientation);
        let mut data = image.into_rgba8();
        for pixel in data.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        data
    }
}

fn decode_from(
    mut decoder: impl ImageDecoder,
    limits: &PictureLimits,
    fit: &PictureFit,
) -> Result<RenderImage> {
    let sized = Sizes::of(&mut decoder, limits, fit)?;
    let _alone = (sized.total > LARGE).then(one_large_at_a_time);
    let image = DynamicImage::from_decoder(decoder).context("decoding image")?;
    let mut image = RenderImage::new(SmallVec::from_const([Frame::new(sized.keep(image))]));
    // Drawn without a size of its own, it takes the original's.
    image.scale_factor = sized.kept;
    Ok(image)
}

/// Claudius GF902: a picture of several frames, up to the first one that can't be read.
/// Its frames may take half of what one picture may, and a sixteenth when it is
/// kept for a small box.
fn decode_frames(
    frames: Frames<'_>,
    plays: Option<NonZeroU32>,
    sized: &Sizes,
    limits: &PictureLimits,
    fit: &PictureFit,
) -> Result<RenderImage> {
    // Many small ones are shown at once.
    let most = if *fit == PictureFit::FULL {
        limits.bytes / 2
    } else {
        limits.bytes / 16
    };
    let mut alone = (sized.total > LARGE).then(one_large_at_a_time);
    let pixels = u64::from(sized.width) * u64::from(sized.height);
    let mut kept: SmallVec<[Frame; 1]> = SmallVec::new();
    let mut bytes = 0;
    for frame in frames {
        let frame = match frame {
            Ok(frame) => frame,
            Err(error) if kept.is_empty() => return Err(error).context("decoding image"),
            Err(_) => break,
        };
        let delay = frame.delay();
        let data = sized.keep(frame.into_buffer().into());
        bytes += data.as_raw().len() as u64;
        // Browsers show a frame without a time of its own for 100 ms.
        let delay = if Duration::from(delay) <= Duration::from_millis(10) {
            Delay::from_numer_denom_ms(100, 1)
        } else {
            delay
        };
        kept.push(Frame::from_parts(data, 0, 0, delay));
        let count = kept.len();
        if count > 1
            && (count > MAX_FRAMES
                || bytes > most
                || pixels * count as u64 > MAX_FRAME_PIXELS)
        {
            kept.truncate(1);
            break;
        }
        if alone.is_none() {
            alone = Some(one_large_at_a_time());
        }
    }
    ensure!(!kept.is_empty(), "the picture is empty");
    let mut image = RenderImage::moving(kept, plays);
    image.scale_factor = sized.kept;
    Ok(image)
}
