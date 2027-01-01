//! How a picture's bytes are drawn (GF911): one decoder for every picture, which goes by the
//! content, reads every frame of one that moves and keeps it no larger than it can be drawn; what can't be
//! drawn shows its fallback.

use std::borrow::Cow;
use std::io::Cursor;
use std::sync::Arc;

use gpui::{
    AtlasBackend, AtlasKey, AtlasState, AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds,
    DevicePixels, Image, ImageFormat, InteractiveElement as _, IntoElement, MAX_TILE_SIDE,
    ParentElement, PictureFit, PictureLimits, Render, RenderImage, RenderImageParams, Size, Styled,
    StyledImage, SvgLimits, SvgRenderer, TestAppContext, TileId, Window, decode_raster, div, img,
    picture_format, px,
};
use image::{DynamicImage, GrayImage, Luma, RgbaImage};

fn encoded(picture: DynamicImage, format: image::ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, format).unwrap();
    out.into_inner()
}

fn grey(width: u32, height: u32) -> DynamicImage {
    GrayImage::from_pixel(width, height, Luma([200])).into()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    encoded(grey(width, height), image::ImageFormat::Png)
}

fn drawn(format: ImageFormat, bytes: Vec<u8>) -> gpui::Result<Arc<RenderImage>> {
    Image::from_bytes(format, bytes).to_image_data(SvgRenderer::new(Arc::new(())))
}

fn sides(picture: &RenderImage) -> (i32, i32) {
    let size = picture.size(0);
    (size.width.0, size.height.0)
}

/// A GIF of `frames` 64 by 64 frames.
fn gif(frames: usize) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut out);
        for n in 0..frames {
            let shade = 50 * n as u8;
            let frame = RgbaImage::from_pixel(64, 64, image::Rgba([shade, shade, shade, 255]));
            encoder.encode_frame(image::Frame::new(frame)).unwrap();
        }
    }
    out
}

#[test]
fn an_animated_picture_keeps_its_frames_within_the_limits() {
    let picture = drawn(ImageFormat::Gif, gif(3)).unwrap();
    assert_eq!(picture.frame_count(), 3);
    assert_eq!(sides(&picture), (64, 64));
    assert_eq!(&picture.as_bytes(0).unwrap()[..4], [0, 0, 0, 255]);
    assert_ne!(picture.as_bytes(1), picture.as_bytes(0));
    // Its frames may take half of what one picture may: here two of them.
    let limits = PictureLimits {
        bytes: 4 * 64 * 64 * 4,
        ..PictureLimits::DEFAULT
    };
    for (frames, kept) in [(2, 2), (3, 1)] {
        let gif = gif(frames);
        let picture = decode_raster(&gif, ImageFormat::Gif, &limits, &PictureFit::FULL).unwrap();
        assert_eq!(picture.frame_count(), kept, "{frames} frames");
    }
    // A sixteenth for a small box: here less than two.
    let small = PictureFit {
        short: 64,
        ..PictureFit::FULL
    };
    let picture = decode_raster(&gif(2), ImageFormat::Gif, &limits, &small).unwrap();
    assert_eq!(picture.frame_count(), 1);
}

/// GF1124: an SVG is drawn as large as the limits let it, or not at all.
#[test]
fn an_svg_is_drawn_at_the_size_its_limits_allow() {
    let layers = r#"<g opacity="0.5"><rect width="400" height="400"/></g>"#;
    let noise = r#"<filter id="f"><feTurbulence baseFrequency="0.1" numOctaves="4"/></filter>
        <rect width="400" height="400" filter="url(#f)"/>"#;
    let tiles = r#"<pattern id="p" width="1" height="1"><g opacity="0.5">
        <rect width="400" height="400"/></g></pattern>
        <rect width="400" height="400" fill="url(#p)"/>"#;
    let renderer = SvgRenderer::new(Arc::new(()));
    let side = |body: &str, work: f64, held: f64| {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400">{body}</svg>"#
        );
        let limits = SvgLimits { work, held };
        renderer
            .render_limited(svg.as_bytes(), 1.0, PictureFit::FULL, limits)
            .ok()
            .map(|picture| sides(&picture).0)
    };
    for body in [layers, noise, tiles] {
        let default = SvgLimits::DEFAULT;
        assert_eq!(side(body, default.work, default.held), Some(800));
        // An 800 by 800 layer doesn't fit in half of its pixels.
        let smaller = side(body, default.work, 320_000.).expect("drawn smaller");
        assert!(smaller < 800, "{smaller}");
        assert_eq!(side(body, default.work, 100.), None);
        assert_eq!(side(body, 100., default.held), None);
    }
}

#[test]
fn a_very_tall_picture_is_scaled_to_what_can_be_drawn() {
    let picture = drawn(ImageFormat::Png, png(1280, 20_000)).unwrap();
    assert_eq!(sides(&picture), (524, 8192));
    // One that fits stays as it is.
    let picture = drawn(ImageFormat::Png, png(1280, 800)).unwrap();
    assert_eq!(sides(&picture), (1280, 800));
}

#[test]
fn a_picture_goes_by_its_content() {
    let jpeg = encoded(grey(8, 6), image::ImageFormat::Jpeg);
    assert_eq!(sides(&drawn(ImageFormat::Png, jpeg).unwrap()), (8, 6));
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="6"/>"#.to_vec();
    assert_eq!(sides(&drawn(ImageFormat::Png, svg).unwrap()), (16, 12));
    // An AVIF has no decoder here, whatever it is called.
    let avif = b"\0\0\0\x1cftypavif\0\0\0\0".to_vec();
    assert_eq!(picture_format(&avif, Some(ImageFormat::Png)), None);
    assert!(drawn(ImageFormat::Png, avif).is_err());
    assert_eq!(
        picture_format(b"P1 1 1 0", Some(ImageFormat::Pnm)),
        Some(ImageFormat::Pnm)
    );
}

#[test]
fn a_compressed_svg_is_not_drawn() {
    // `<svg xmlns=".." width="4" height="4"/>` in one stored block.
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#;
    let n = svg.len() as u16;
    let mut bytes = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 1];
    bytes.extend(n.to_le_bytes());
    bytes.extend((!n).to_le_bytes());
    bytes.extend(svg);
    bytes.extend(crc32(svg).to_le_bytes());
    bytes.extend(u32::from(n).to_le_bytes());
    assert!(drawn(ImageFormat::Svg, svg.to_vec()).is_ok());
    assert!(drawn(ImageFormat::Svg, bytes).is_err());
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

#[test]
fn a_picture_over_the_limits_is_refused() {
    let limits = |bytes, pixels| PictureLimits { bytes, pixels };
    let decode = |bytes: &[u8], format, limits: PictureLimits| {
        decode_raster(bytes, format, &limits, &PictureFit::FULL)
    };
    let small = png(64, 64);
    assert!(decode(&small, ImageFormat::Png, limits(1 << 20, 4096)).is_ok());
    assert!(decode(&small, ImageFormat::Png, limits(1 << 20, 4095)).is_err());
    // 16 bits a channel count twice.
    let deep = DynamicImage::ImageLuma16(image::ImageBuffer::from_pixel(64, 64, Luma([9u16])));
    let deep = encoded(deep, image::ImageFormat::Png);
    assert!(decode(&deep, ImageFormat::Png, limits(8192, 4096)).is_ok());
    assert!(decode(&deep, ImageFormat::Png, limits(8191, 4096)).is_err());
    assert!(decode(&small, ImageFormat::Png, limits(8191, 4096)).is_ok());
    // A GIF's frame counts too, when it is larger than the picture.
    let mut wide = gif(1);
    let limit = limits(20_000, 1 << 20);
    assert!(decode(&wide, ImageFormat::Gif, limit).is_ok());
    let at = 13 + wide[13..].iter().position(|b| *b == 0x2c).unwrap();
    wide[at + 5..at + 9].copy_from_slice(&[0, 4, 0, 4]); // 1024 by 1024
    assert!(decode(&wide, ImageFormat::Gif, limit).is_err());
}

#[test]
fn a_smaller_fit_keeps_the_shape() {
    let fit = PictureFit {
        short: 128,
        long: 512,
        pixels: 1 << 24,
    };
    let keep = |width, height| {
        let image = Image::from_bytes(ImageFormat::Png, png(width, height));
        let svg = SvgRenderer::new(Arc::new(()));
        sides(&image.to_image_data_within(svg, fit).unwrap())
    };
    assert_eq!(keep(2880, 1800), (204, 128));
    assert_eq!(keep(6000, 300), (512, 25));
    assert_eq!(keep(100, 40), (100, 40));
}

/// Adds a texture for each tile, and fails after that when the tile is larger than it.
#[derive(Default)]
struct Textures(u32);

impl AtlasBackend for Textures {
    fn insert(
        &mut self,
        kind: AtlasTextureKind,
        size: Size<DevicePixels>,
        _: &[u8],
    ) -> gpui::Result<AtlasTile> {
        self.0 += 1;
        if size.width.0 > MAX_TILE_SIDE || size.height.0 > MAX_TILE_SIDE {
            return Err(std::io::Error::other("no room").into());
        }
        Ok(AtlasTile {
            texture_id: AtlasTextureId {
                index: self.0,
                kind,
            },
            tile_id: TileId(self.0),
            padding: 0,
            bounds: Bounds {
                origin: Default::default(),
                size,
            },
        })
    }

    fn remove(&mut self, _: AtlasTile) {}
}

fn blank(width: u32, height: u32) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(RgbaImage::new(
        width, height,
    ))]))
}

fn atlas_key(picture: &RenderImage) -> AtlasKey {
    RenderImageParams {
        image_id: picture.id,
        frame_index: 0,
    }
    .into()
}

#[test]
fn a_tile_is_sized_before_it_is_stored() {
    let mut atlas = AtlasState::new(Textures::default());
    let mut ask = |picture: &RenderImage| {
        let tile = atlas.get_or_insert_with(atlas_key(picture), &mut || {
            Ok(Some((
                picture.size(0),
                Cow::Borrowed(picture.as_bytes(0).unwrap()),
            )))
        });
        (tile.is_ok(), atlas.backend.0)
    };
    let wide = blank(17_000, 1);
    for _ in 0..100 {
        assert_eq!(ask(&wide), (false, 0));
    }
    assert_eq!(ask(&blank(MAX_TILE_SIDE as u32, 1)), (true, 1));
}

struct Shown {
    picture: gpui::ImageSource,
}

impl Render for Shown {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().flex().items_start().child(
            div().debug_selector(|| "box".into()).child(
                img(self.picture.clone())
                    .debug_selector(|| "picture".into())
                    .with_fallback(|| {
                        div()
                            .debug_selector(|| "fallback".into())
                            .size(px(10.))
                            .into_any_element()
                    }),
            ),
        )
    }
}

#[gpui::test]
fn a_picture_that_fits_no_texture_is_left_out(cx: &mut TestAppContext) {
    let wide = blank(17_000, 1);
    let picture = wide.clone().into();
    let (_, cx) = cx.add_window_view(|_, _| Shown { picture });
    cx.run_until_parked();
    assert!(!cx.update(|window, _| window.has_image_atlas_entry(&wide)));
}

#[gpui::test]
fn a_scaled_picture_keeps_its_own_size_and_a_broken_one_shows_the_fallback(
    cx: &mut TestAppContext,
) {
    let tall = Arc::new(Image::from_bytes(ImageFormat::Png, png(100, 20_000)));
    let big = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9000" height="9000"/>"#;
    let big = Arc::new(Image::from_bytes(ImageFormat::Svg, big.into()));
    let mut cut = png(64, 64);
    cut.truncate(cut.len() / 2);
    let cut = Arc::new(Image::from_bytes(ImageFormat::Png, cut));
    let picture = tall.into();
    let (view, cx) = cx.add_window_view(|_, _| Shown { picture });
    cx.run_until_parked();
    let near = |side: gpui::Pixels, want: f32| (f32::from(side) - want).abs() < want * 0.02;
    let shown = cx.debug_bounds("box").unwrap().size;
    assert!(near(shown.height, 20_000.), "{shown:?}");

    view.update(cx, |view, cx| {
        view.picture = big.into();
        cx.notify();
    });
    cx.run_until_parked();
    let shown = cx.debug_bounds("box").unwrap().size;
    assert!(near(shown.height, 9000.), "{shown:?}");
    assert!(cx.debug_bounds("fallback").is_none());

    view.update(cx, |view, cx| {
        view.picture = cut.into();
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("fallback").is_some());
}
