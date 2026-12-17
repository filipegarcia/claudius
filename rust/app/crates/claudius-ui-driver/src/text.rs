//! Observed drawn text inside a selector's bounds (U21d2).
//!
//! GPUI's `VisualTestContext` exposes only element bounds, painted quads /
//! underlines, and raw pixels — plain `div().child("...")` glyphs are
//! rasterised directly into sprite atlas tiles without retaining string
//! metadata. `gpui-base`'s `test-support` observation records painted text
//! chunks ([`gpui_kit::base::test_support::TextSnapshot`]) during each
//! element's `paint` pass:
//!
//! - automatically for `gpui-kit` text components (`Label`, `TextView`,
//!   `Kbd`);
//! - opt-in for any other element via [`crate::kit::TestTextExt::test_text`]
//!   (a zero-cost no-op in builds without `test-support`).
//!
//! Because `gpui-base` clears its per-window text list in `Root::render`,
//! [`crate::Drive::settle`] calls [`begin_frame`] before each draw so views
//! opened without `Root` never accumulate stale text from earlier frames.

use gpui::{Bounds, Pixels, VisualTestContext, Window};

/// Clears the previous frame's recorded text snapshots for `window`.
pub(crate) fn begin_frame(window: &Window) {
    gpui_kit::base::test_support::begin_frame(window);
}

/// The visible drawn text chunks painted inside `within` (their centres are)
/// in the last frame, in paint order. Excludes clipped/offscreen text and
/// `<img alt>` alternative text (`test_alt_text`).
pub(crate) fn texts_in(cx: &mut VisualTestContext, within: Bounds<Pixels>) -> Vec<String> {
    cx.update(|window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|t| t.visible() && !t.is_alternative())
            .filter(|t| within.contains(&t.bounds().center()))
            .map(|t| t.text().to_owned())
            .collect()
    })
}
