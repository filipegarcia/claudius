//! Rounded-corner helpers for children of `overflow_hidden().rounded(..)`
//! containers (U21c2y, U21c2ab2).
//!
//! GPUI's `Style::overflow_mask` is a rectangle without corner radii, so a
//! child that paints a background or image flush against a rounded parent's
//! edge bleeds square corners outside the parent's curve. Non-scrolling edge
//! children match the parent's padding-box curve with [`inner_radius`];
//! scrolling children paint their background through [`clipped_fill`] or
//! [`clipped_fill_corners`].

use gpui_kit::{ContentMask, Corners, Hsla, IntoElement, Pixels, Styled as _, canvas, fill, px};

/// The padding-box corner radius of a rounded container with an `outer`
/// radius and a `border` width: `max(outer - border, 0)`.
///
/// Chromium clips children of an `overflow-hidden rounded-* border` box to
/// this curve. Apply it to the corner(s) a flush child covers (e.g.
/// `rounded_t` on a header, `rounded_b` on a footer or last row, `rounded` on
/// a full-bleed thumbnail).
pub fn inner_radius(outer: Pixels, border: Pixels) -> Pixels {
    (outer - border).max(px(0.))
}

/// Paints `color` over its parent's visible region clipped to the enclosing
/// scroll/overflow mask's rounded `corners`.
///
/// Place this as the first child of a `.relative()` element inside a
/// scrolling rounded container (so it paints behind the element's content and
/// inside the parent's border). Wherever the element sits as the container
/// scrolls, only the portion inside both the element and the container's
/// rounded inner curve is painted.
pub fn clipped_fill_corners(color: Hsla, corners: Corners<Pixels>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let mask = window.content_mask().bounds;
            let seen = bounds.intersect(&mask);
            if seen.size.width <= px(0.) || seen.size.height <= px(0.) {
                return;
            }
            window.with_content_mask(Some(ContentMask { bounds: seen }), |window| {
                window.paint_quad(fill(mask, color).corner_radii(corners));
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// [`clipped_fill_corners`] with `radius` on all four corners of the
/// enclosing scroll mask (e.g. a scrolling listbox/menu whose rows can reach
/// both the top and bottom edges).
pub fn clipped_fill(color: Hsla, radius: Pixels) -> impl IntoElement {
    clipped_fill_corners(color, Corners::all(radius))
}

/// [`clipped_fill_corners`] with `radius` on the bottom corners only (e.g. a
/// scrolling body below a fixed header).
pub fn clipped_fill_bottom(color: Hsla, radius: Pixels) -> impl IntoElement {
    clipped_fill_corners(
        color,
        Corners {
            top_left: px(0.),
            top_right: px(0.),
            bottom_right: radius,
            bottom_left: radius,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_radius_subtracts_border_and_clamps_at_zero() {
        assert_eq!(inner_radius(px(12.), px(1.)), px(11.));
        assert_eq!(inner_radius(px(8.), px(1.)), px(7.));
        assert_eq!(inner_radius(px(6.), px(1.)), px(5.));
        assert_eq!(inner_radius(px(0.), px(1.)), px(0.));
        assert_eq!(inner_radius(px(1.), px(2.)), px(0.));
    }
}
