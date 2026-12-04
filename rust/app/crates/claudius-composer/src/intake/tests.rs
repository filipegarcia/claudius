//! The helpers the golden doesn't reach (the TS's are the browser's).

use super::*;

#[test]
fn base64_round_trips_every_tail() {
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(base64_encode(&[0xfb, 0xff, 0xbf]), "+/+/");
    for n in 0..40u8 {
        let bytes: Vec<u8> = (0..n).map(|i| i.wrapping_mul(97).wrapping_add(3)).collect();
        assert_eq!(
            base64_decode(&base64_encode(&bytes)).as_deref(),
            Some(&bytes[..])
        );
    }
    assert_eq!(base64_decode("Zm8"), Some(b"fo".to_vec()));
    assert_eq!(base64_decode("Zm 8="), None);
}

#[test]
fn image_media_type_reads_the_extension() {
    assert_eq!(image_media_type("shot.PNG"), Some("image/png"));
    assert_eq!(image_media_type("a.b.jpeg"), Some("image/jpeg"));
    assert_eq!(image_media_type("x.jpg"), Some("image/jpeg"));
    assert_eq!(image_media_type("x.webp"), Some("image/webp"));
    assert_eq!(image_media_type("x.gif"), Some("image/gif"));
    assert_eq!(image_media_type("x.svg"), Some("image/svg+xml"));
    assert_eq!(image_media_type("notes.txt"), None);
    assert_eq!(image_media_type("png"), None);
    assert_eq!(image_media_type("Makefile"), None);
}

#[test]
fn offsets_convert_between_utf8_and_utf16() {
    let s = "a\u{e9}\u{1f600}b";
    assert_eq!(utf16_offset(s, 0), 0);
    assert_eq!(utf16_offset(s, 1), 1);
    assert_eq!(utf16_offset(s, 3), 2);
    assert_eq!(utf16_offset(s, 7), 4);
    assert_eq!(utf16_offset(s, 8), 5);
    // Inside a character: its start.
    assert_eq!(utf16_offset(s, 2), 1);
    assert_eq!(byte_offset(s, 4), 7);
    assert_eq!(byte_offset(s, 2), 3);
    assert_eq!(byte_offset(s, 3), 7);
    assert_eq!(byte_offset(s, 99), s.len());
}

#[test]
fn track_paste_places_an_exact_paste_and_diffs_the_rest() {
    let big = "x\n".repeat(3);
    let pending = PendingPaste {
        text: big.clone(),
        start: 2,
        end: 2,
    };
    let value = format!("ab{big}cd");
    let r = track_paste("abcd", &value, Some(&pending), None, &[]);
    assert_eq!(r, vec![PasteRange { start: 2, end: 8 }]);
    // Typing before it shifts it; typing inside cuts it.
    let r2 = track_paste(&value, &format!("Z{value}"), None, Some(1), &r);
    assert_eq!(r2, vec![PasteRange { start: 3, end: 9 }]);
    let r3 = track_paste(&value, "abx\nQx\nx\ncd", None, Some(5), &r);
    assert_eq!(
        r3,
        vec![
            PasteRange { start: 2, end: 4 },
            PasteRange { start: 5, end: 9 }
        ]
    );
}
