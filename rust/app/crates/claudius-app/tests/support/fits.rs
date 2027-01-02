//! GF602, one check for every page (`#[path]`-included): a text of 200
//! characters beside buttons crosses none of them, and the buttons stay
//! inside the window.
#![allow(dead_code)] // each includer uses a different part

use gpui::{VisualTestContext, px, size};

/// 200 characters in words, as a long error reads.
pub fn long_text() -> String {
    "ENOENT no such file ".repeat(10)
}

/// The app's default window, a small one, and the smallest zoomed in most.
pub const SIZES: [(f32, f32); 3] = [(1280., 820.), (800., 600.), (617., 395.)];

/// At each size: `text` ends before each of `buttons`, or is on another
/// line, and each button is whole.
pub fn check(cx: &mut VisualTestContext, text: &'static str, buttons: &[&'static str]) {
    for (w, h) in SIZES {
        cx.simulate_resize(size(px(w), px(h)));
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        let t = cx.debug_bounds(text).expect(text);
        assert!(t.size.width > px(0.), "{text} at {w}: {t:?}");
        assert!(t.right() <= px(w), "{text} at {w}: {t:?}");
        for b in buttons {
            let at = cx.debug_bounds(b).expect(b);
            assert!(
                at.left() >= px(0.) && at.right() <= px(w),
                "{b} at {w}: {at:?}"
            );
            assert!(
                !t.intersects(&at),
                "{text} {t:?} runs into {b} {at:?} at {w}"
            );
        }
    }
}
