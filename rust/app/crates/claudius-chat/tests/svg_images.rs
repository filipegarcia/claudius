//! What an SVG may load when gpui draws it (GF459). Every picture the app
//! shows from bytes (the replies' images, the tool cards, the lightbox,
//! Files, Assets, attached images) is a `gpui::Image` drawn by the app's one
//! `SvgRenderer`, so its options are the ones checked here: an `<image>` or
//! `<feImage>` names no file and no address, and a `data:` image draws up to
//! a size.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use gpui::{Image, ImageFormat, SvgRenderer};

/// The `side` x `side` SVG holding `body`, drawn as any image source is:
/// its pixels, BGRA. `None` when it doesn't draw at all. On its own thread:
/// a renderer that waits on a file fails the test instead of hanging it.
fn draw(body: String, side: u32) -> Option<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
             width=\"{side}\" height=\"{side}\">{body}</svg>"
        );
        let image = Image::from_bytes(ImageFormat::Svg, svg.into_bytes());
        let drawn = image.to_image_data(SvgRenderer::new(Arc::new(())));
        let _ = tx.send(drawn.ok().and_then(|d| d.as_bytes(0).map(<[u8]>::to_vec)));
    });
    rx.recv_timeout(Duration::from_secs(20))
        .expect("the SVG draws without waiting on anything")
}

fn blank(pixels: &Option<Vec<u8>>) -> bool {
    pixels
        .as_ref()
        .is_none_or(|p| p.iter().all(|byte| *byte == 0))
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_pixel(width, height, image::Luma([200]))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

/// `data:{mime},` with `bytes` percent-encoded.
fn data_url(mime: &str, bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|b| format!("%{b:02X}")).collect();
    format!("data:{mime},{hex}")
}

fn image_tag(href: &str) -> String {
    format!("<image href=\"{href}\" width=\"10\" height=\"10\"/>")
}

#[test]
fn an_svg_names_no_file_and_no_address() {
    let dir = std::env::temp_dir().join(format!("gf459-svg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("red.png");
    std::fs::write(&file, png(4, 4)).unwrap();
    let path = file.to_str().unwrap().to_owned();
    let relative = {
        let ups = "../".repeat(std::env::current_dir().unwrap().components().count());
        format!("{ups}{}", path.trim_start_matches('/'))
    };
    for href in [
        path.clone(),
        relative,
        format!("file://{path}"),
        "https://example.invalid/red.png".into(),
    ] {
        for body in [
            image_tag(&href),
            format!("<image xlink:href=\"{href}\" width=\"10\" height=\"10\"/>"),
            format!(
                "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feImage href=\"{href}\"/>\
                 </filter><rect width=\"10\" height=\"10\" filter=\"url(#f)\"/>"
            ),
            // An SVG inside the SVG follows the same rule.
            image_tag(&data_url(
                "image/svg+xml",
                format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">{}</svg>",
                    image_tag(&href)
                )
                .as_bytes(),
            )),
        ] {
            assert!(blank(&draw(body.clone(), 10)), "{body}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Not only the picture stays away: the file is never opened. A pipe nobody
/// writes to would hold the renderer.
#[cfg(unix)]
#[test]
fn an_svg_opens_no_pipe() {
    let dir = std::env::temp_dir().join(format!("gf459-pipe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pipe = dir.join("x.png");
    let c = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
    // SAFETY: a valid NUL-terminated path in a folder this test made.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let (tx, rx) = mpsc::channel();
    let body = image_tag(pipe.to_str().unwrap());
    std::thread::spawn(move || {
        let _ = tx.send(blank(&draw(body, 10)));
    });
    let settled = rx.recv_timeout(Duration::from_secs(5));
    // Lets a waiting reader go before the verdict.
    let _ = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&pipe);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(settled, Ok(true));
}

#[test]
fn a_data_image_draws_up_to_a_size() {
    let body = image_tag(&data_url("image/png", &png(4, 4)));
    assert!(!blank(&draw(body, 10)), "a small one draws");
    let nested = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">\
        <rect width=\"10\" height=\"10\"/></svg>";
    let body = image_tag(&data_url("image/svg+xml", nested));
    assert!(!blank(&draw(body, 10)), "an SVG in it draws");
    // Small as a file, 49 million pixels to decode.
    let body = image_tag(&data_url("image/png", &png(7_000, 7_000)));
    assert!(blank(&draw(body, 10)), "a huge one doesn't");
}
