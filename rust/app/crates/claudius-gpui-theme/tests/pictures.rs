//! `Picture` (GF669): what it decoded and drew goes with its last holder.

use std::sync::Arc;

use claudius_gpui_theme::picture::{CHIP, Picture, picture_format};
use gpui::{
    Context, Entity, Image, ImageFormat, IntoElement, ParentElement, PictureFit, Render,
    RenderImage, Styled, TestAppContext, VisualTestContext, Window, div, px,
};

struct Page(Vec<Picture>);

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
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
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new()));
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
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new()));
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
    let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new()));
    let chip = cx.update(|_, cx| Picture::open(image(960), CHIP, cx));
    show(cx, &page, Some(chip.clone()));
    let size = chip.drawn().unwrap().size(0);
    assert!(size.width.0 <= 512 && size.height.0 <= 128, "{size:?}");
    let full = cx.update(|_, cx| chip.full(cx));
    show(cx, &page, Some(full.clone()));
    assert!(full.drawn().unwrap().size(0).height.0 >= 600);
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
