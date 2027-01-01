//! Pictures that several tests show. `#[path]`-included.
#![allow(dead_code)] // each includer uses a different part

/// A 400 by 300 photo that its EXIF turns by a quarter (orientation 6).
pub fn turned_photo() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(400, 300)
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .unwrap();
    let mut photo = out.into_inner();
    let mut exif = b"\xff\xe1\0\x22Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();
    exif.extend(b"\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
    photo.splice(2..2, exif);
    photo
}

/// A GIF of 3 frames of 100 ms that plays for ever.
pub fn moving_gif() -> Vec<u8> {
    use image::codecs::gif::{GifEncoder, Repeat};
    let mut out = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut out);
        encoder.set_repeat(Repeat::Infinite).unwrap();
        for shade in [0, 90, 180] {
            let frame = image::RgbaImage::from_pixel(64, 48, image::Rgba([shade, 0, 0, 255]));
            let delay = image::Delay::from_numer_denom_ms(100, 1);
            encoder
                .encode_frame(image::Frame::from_parts(frame, 0, 0, delay))
                .unwrap();
        }
    }
    out
}
