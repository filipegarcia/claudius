//! Claudius: the one decoder for every picture drawn from bytes.
//!
//! It goes by the picture's content rather than its declared type, shows the first frame,
//! and keeps the picture no larger than it can be drawn.

use crate::{ImageFormat, RenderImage, Result};
use anyhow::{Context as _, ensure};
use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::{DynamicImage, Frame, ImageDecoder, Limits, Rgba};
use smallvec::SmallVec;
use std::io::Cursor;
use std::sync::{Mutex, PoisonError};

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
static LARGE_DECODE: Mutex<()> = Mutex::new(());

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

/// Decodes a picture other than an SVG: its first frame, upright, scaled to `fit`. One over
/// `limits` is an error, found before it is decoded.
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
            }
            return decode_from(decoder, limits, fit);
        }
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(Cursor::new(bytes))?;
            // A frame has a size of its own, besides the picture's.
            let frame = if decoder.total_bytes() > LARGE {
                limits.bytes
            } else {
                limits.bytes.min(LARGE)
            };
            decoder.set_limits(own_buffers(frame))?;
            return decode_from(decoder, limits, fit);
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

fn decode_from(
    mut decoder: impl ImageDecoder,
    limits: &PictureLimits,
    fit: &PictureFit,
) -> Result<RenderImage> {
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    let total = decoder.total_bytes();
    ensure!(pixels > 0, "the picture is empty");
    ensure!(
        pixels <= limits.pixels && total <= limits.bytes,
        "a {width} by {height} picture is too large to show"
    );
    let _one_at_a_time =
        (total > LARGE).then(|| LARGE_DECODE.lock().unwrap_or_else(PoisonError::into_inner));

    let orientation = decoder
        .orientation()
        .context("reading decoder's orientation")?;
    let mut image = DynamicImage::from_decoder(decoder).context("decoding image")?;
    let scale = fit.scale(f64::from(width), f64::from(height));
    let mut kept = 1.0;
    if scale < 1.0 {
        let scaled = |side: u32| ((f64::from(side) * scale) as u32).max(1);
        image = image.thumbnail_exact(scaled(width), scaled(height));
        // The longer side rounds the least.
        let long = width.max(height);
        kept = scaled(long) as f32 / long as f32;
    }
    image.apply_orientation(orientation);

    let mut data = image.into_rgba8();
    for pixel in data.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let mut image = RenderImage::new(SmallVec::from_const([Frame::new(data)]));
    // Drawn without a size of its own, it takes the original's.
    image.scale_factor = kept;
    Ok(image)
}
