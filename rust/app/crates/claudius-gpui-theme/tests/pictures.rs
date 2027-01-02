//! `Picture` (GF669): what it decoded and drew goes with its last holder; and
//! one that moves (GF902) does so without a draw.

use std::sync::Arc;
use std::time::Duration;

use claudius_gpui_theme::picture::{CHIP, Picture, picture_format};
use gpui::{
    Context, Entity, Image, ImageFormat, IntoElement, ParentElement, PictureFit, Render,
    RenderImage, Styled, TestAppContext, VisualTestContext, Window, div, px,
};

/// The pictures, and how far down they are.
struct Page(Vec<Picture>, gpui::Pixels);

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .pt(self.1)
            .children(self.0.iter().map(|p| p.img().w(px(40.)).h(px(30.))))
    }
}

fn image(width: u32) -> Arc<Image> {
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="600"/>"#);
    Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
}

fn show(cx: &mut VisualTestContext, page: &Entity<Page>, picture: Option<Picture>) {
    page.update(cx, |p, cx| {
        p.0 = picture.into_iter().collect();
        cx.notify();
    });
    cx.run_until_parked();
}

fn has_tile(cx: &mut VisualTestContext, drawn: &RenderImage) -> bool {
    cx.update(|window, _| window.has_image_atlas_entry(drawn))
}

#[gpui::test]
fn a_picture_goes_with_its_last_holder(cx: &mut TestAppContext) {
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new(), px(0.)));
    let a = cx.update(|_, cx| Picture::open(image(800), PictureFit::FULL, cx));
    let b = cx.update(|_, cx| Picture::open(image(800), PictureFit::FULL, cx));
    show(cx, &page, Some(a));
    let drawn = b.drawn().expect("equal pictures are one");
    assert!(has_tile(cx, &drawn));

    // Still held elsewhere.
    show(cx, &page, None);
    assert!(has_tile(cx, &drawn));

    drop(b);
    cx.run_until_parked();
    assert!(!has_tile(cx, &drawn));
    // Decoded anew, not kept.
    let again = cx.update(|_, cx| Picture::open(image(800), PictureFit::FULL, cx));
    show(cx, &page, Some(again.clone()));
    assert_ne!(again.drawn().unwrap().id, drawn.id);
}

#[gpui::test]
fn a_picture_opened_again_at_once_stays_and_still_goes_later(cx: &mut TestAppContext) {
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new(), px(0.)));
    let first = cx.update(|_, cx| Picture::open(image(400), PictureFit::FULL, cx));
    show(cx, &page, Some(first.clone()));
    let drawn = first.drawn().unwrap();
    // The page's goes too, then it is opened before anything is freed.
    page.update(cx, |p, _| p.0.clear());
    drop(first);
    let second = cx.update(|_, cx| Picture::open(image(400), PictureFit::FULL, cx));
    cx.run_until_parked();
    assert!(has_tile(cx, &drawn));
    // Never drawn itself, it frees what the first drew.
    drop(second);
    cx.run_until_parked();
    assert!(!has_tile(cx, &drawn));
}

#[gpui::test]
fn a_chip_is_decoded_small(cx: &mut TestAppContext) {
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new(), px(0.)));
    let chip = cx.update(|_, cx| Picture::open(image(960), CHIP, cx));
    show(cx, &page, Some(chip.clone()));
    let size = chip.drawn().unwrap().size(0);
    assert!(size.width.0 <= 512 && size.height.0 <= 128, "{size:?}");
    let full = cx.update(|_, cx| chip.full(cx));
    show(cx, &page, Some(full.clone()));
    assert!(full.drawn().unwrap().size(0).height.0 >= 600);
}

/// A GIF of `frames` frames, 100 ms each, that plays for ever or once.
fn gif(frames: u8, for_ever: bool) -> Arc<Image> {
    use image::codecs::gif::{GifEncoder, Repeat};
    let mut out = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut out);
        if for_ever {
            encoder.set_repeat(Repeat::Infinite).unwrap();
        }
        for shade in 0..frames {
            let pixel = image::Rgba([shade * 40, 0, 0, 255]);
            let frame = image::RgbaImage::from_pixel(16, 16, pixel);
            let delay = image::Delay::from_numer_denom_ms(100, 1);
            encoder
                .encode_frame(image::Frame::from_parts(frame, 0, 0, delay))
                .unwrap();
        }
    }
    Arc::new(Image::from_bytes(ImageFormat::Gif, out))
}

/// The frames shown while the clock runs `ms`, one for each change.
fn frames(cx: &mut VisualTestContext, drawn: &RenderImage, ms: u64) -> Vec<usize> {
    let mut shown = Vec::new();
    for _ in 0..ms / 10 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        let frame = cx.update(|window, _| window.shown_frame(drawn)).unwrap();
        if shown.last() != Some(&frame) {
            shown.push(frame);
        }
    }
    shown
}

#[gpui::test]
fn a_moving_picture_changes_without_a_draw(cx: &mut TestAppContext) {
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new(), px(0.)));
    let picture = cx.update(|_, cx| Picture::open(gif(3, true), PictureFit::FULL, cx));
    show(cx, &page, Some(picture.clone()));
    let drawn = picture.drawn().unwrap();
    assert_eq!(cx.update(|w, _| w.shown_frame(&drawn)), Some(0));
    let count = |cx: &mut VisualTestContext| cx.update(|w, _| (w.frames_drawn(), w.live_ticks()));
    let before = count(cx);
    let shown = frames(cx, &drawn, 1000);
    assert_eq!(shown[..7], [0, 1, 2, 0, 1, 2, 0], "{shown:?}");
    let after = count(cx);
    assert_eq!(after.0, before.0, "no draws");
    let ticks = after.1 - before.1;
    assert!((9..=11).contains(&ticks), "{ticks} changes in a second");

    // Every frame's texture goes with the picture.
    assert!(has_tile(cx, &drawn));
    show(cx, &page, None);
    drop(picture);
    cx.run_until_parked();
    for frame in 0..3 {
        assert!(!cx.update(|w, _| w.has_image_frame(&drawn, frame)));
    }
}

#[gpui::test]
fn a_moving_picture_stops_out_of_view_and_under_reduced_motion(cx: &mut TestAppContext) {
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new(), px(0.)));
    let picture = cx.update(|_, cx| Picture::open(gif(3, true), PictureFit::FULL, cx));
    show(cx, &page, Some(picture.clone()));
    let drawn = picture.drawn().unwrap();
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    assert_eq!(frames(cx, &drawn, 500), [0]);
    cx.update(|_, cx| cx.set_reduce_motion(false));
    cx.run_until_parked();
    assert!(frames(cx, &drawn, 500).len() > 2);

    page.update(cx, |p, cx| {
        p.1 = px(5000.);
        cx.notify();
    });
    cx.run_until_parked();
    let before = cx.update(|w, _| w.live_ticks());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(cx.update(|w, _| w.live_ticks()), before);
}

#[gpui::test]
fn a_picture_that_plays_once_stays_on_its_last_frame(cx: &mut TestAppContext) {
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new(), px(0.)));
    let picture = cx.update(|_, cx| Picture::open(gif(3, false), PictureFit::FULL, cx));
    show(cx, &page, Some(picture.clone()));
    let drawn = picture.drawn().unwrap();
    assert_eq!(frames(cx, &drawn, 1000), [0, 1, 2]);
    let before = cx.update(|w, _| w.live_ticks());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(cx.update(|w, _| w.live_ticks()), before);
}

/// GF903: a browser reads a picture's own signature, whatever it is named.
#[test]
fn a_picture_is_what_its_bytes_say() {
    for (bytes, format) in [
        (&b"\x89PNG\r\n\x1a\n...."[..], ImageFormat::Png),
        (b"\xff\xd8\xff\xe0....", ImageFormat::Jpeg),
        (b"GIF89a..", ImageFormat::Gif),
        (b"RIFF\0\0\0\0WEBPVP8 ", ImageFormat::Webp),
        (b"BM..", ImageFormat::Bmp),
        (b"II*\0", ImageFormat::Tiff),
        (b"\0\0\x01\0", ImageFormat::Ico),
    ] {
        for declared in ["image/png", "image/webp", "application/octet-stream", ""] {
            assert_eq!(picture_format(bytes, &[declared]), Some(format));
        }
    }
    let svg = b"<?xml version=\"1.0\"?><svg></svg>";
    assert_eq!(picture_format(svg, &["text/xml"]), Some(ImageFormat::Svg));
    assert_eq!(picture_format(b"<html>404</html>", &["text/html"]), None);
}

#[test]
fn bytes_without_a_signature_are_what_they_are_declared_as() {
    for (ct, ext, f) in [
        ("image/png", "", Some(ImageFormat::Png)),
        ("IMAGE/PNG; charset=binary", "", Some(ImageFormat::Png)),
        ("image/jpeg", "png", Some(ImageFormat::Jpeg)),
        ("image/jpg", "", Some(ImageFormat::Jpeg)),
        ("image/webp", "", Some(ImageFormat::Webp)),
        ("image/gif", "", Some(ImageFormat::Gif)),
        ("image/svg+xml", "", Some(ImageFormat::Svg)),
        ("application/octet-stream", "PNG", Some(ImageFormat::Png)),
        ("", "jpg", Some(ImageFormat::Jpeg)),
        ("", "jpeg", Some(ImageFormat::Jpeg)),
        ("", "webp", Some(ImageFormat::Webp)),
        ("", "gif", Some(ImageFormat::Gif)),
        ("", "svg", Some(ImageFormat::Svg)),
        ("", "bmp", Some(ImageFormat::Bmp)),
        ("image/x-icon", "", Some(ImageFormat::Ico)),
        ("image/avif", "avif", None),
        ("text/plain", "", None),
    ] {
        assert_eq!(picture_format(b"", &[ct, ext]), f, "{ct:?} {ext:?}");
    }
}

/// GF612: at a higher scale an SVG is drawn again with more pixels, in the
/// same place and size, and what was drawn before goes.
#[gpui::test]
fn an_svg_is_drawn_larger_for_a_zoomed_window(cx: &mut TestAppContext) {
    struct Natural(Picture);
    impl Render for Natural {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            use gpui::InteractiveElement as _;
            div().flex().child(
                div()
                    .debug_selector(|| "box".into())
                    .flex_none()
                    .child(self.0.img()),
            )
        }
    }
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60"/>"#;
    let svg = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into()));
    let p = cx.update(|cx| Picture::open(svg, PictureFit::FULL, cx));
    let held = p.clone();
    let (page, cx) = cx.add_window_view(|_, _| Natural(p));
    cx.update(|window, _| window.set_scale_factor(2.));
    cx.run_until_parked();
    let small = held.drawn().unwrap();
    assert_eq!(small.size(0).width.0, 200);
    let shown = cx.debug_bounds("box").unwrap();
    assert_eq!(shown.size.width, px(100.));

    cx.update(|window, _| window.set_scale_factor(6.));
    page.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let large = held.drawn().unwrap();
    assert_eq!(large.size(0).width.0, 600);
    assert_eq!(cx.debug_bounds("box").unwrap(), shown);
    assert!(has_tile(cx, &large) && !has_tile(cx, &small));

    // Back down it stays as it is.
    cx.update(|window, _| window.set_scale_factor(2.));
    cx.run_until_parked();
    assert_eq!(held.drawn().unwrap().id, large.id);

    page.update(cx, |_, _| ());
    cx.update(|window, _| window.remove_window());
    drop((page, held));
    cx.run_until_parked();
}
