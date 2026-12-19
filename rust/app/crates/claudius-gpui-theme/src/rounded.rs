//! Clip child backgrounds to rounded containers with a one-pixel border.

use gpui_kit::{
    Bounds, ContentMask, Corners, Hsla, IntoElement, Pixels, Styled as _, canvas, fill, point, px,
};

/// The curve a rounded card clips its children to. Chromium clips the
/// children of an `overflow-hidden rounded-* border` box to its padding
/// box's corners: the radius less the 1 px border, about the same centre.
/// GPUI's content mask is a rectangle (gpui-pre 0.3.12's
/// `Style::overflow_mask` keeps no radii), so a child that paints a
/// background across a card's corner paints it square, over the backdrop
/// outside the card's curve (U21c2y). That child takes this radius on the
/// corners it covers.
pub fn inner_radius(outer: f32) -> Pixels {
    px(outer - 1.)
}

/// `color` over its parent as the card clips it, for a child of a box
/// that scrolls under the card's rounded bottom (the plan's body, `min-h-0
/// flex-1 overflow-auto` under its header, Overlay.tsx:188, which ends at
/// the panel's bottom): its own corners move with the scroll, so rounding
/// them can't follow the card's.
///
/// So the colour is painted as the box's own rounded bottom (its width,
/// its bottom corners on [`inner_radius`]) under a content mask of the
/// parent's part in view: the parent's rectangle cut by the card's
/// curve, wherever the scroll puts it. A footer cut by the card's bottom
/// is round where the card cuts it, a box that ends a few pixels above the
/// bottom loses just the curve's corner, and a footer beside a scrollbar's
/// 8 px strip stays (all but) square, as in Chromium.
///
/// The parent is `relative`, and this is its first child (it paints under
/// the rest, and the parent's border paints over it).
pub fn clipped_fill(color: Hsla, outer: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            // The box's mask: the scrolling box within the card's.
            let mask = window.content_mask().bounds;
            let seen = bounds.intersect(&mask);
            if seen.size.width <= px(0.) || seen.size.height <= px(0.) {
                return;
            }
            let r = inner_radius(outer);
            // The box's bottom, from at least two radii up (GPUI keeps a
            // quad's corners only while they fit its half height).
            let low = mask.bottom() - r * 2.;
            let top = if seen.top() < low { seen.top() } else { low };
            let shape =
                Bounds::from_corners(point(mask.left(), top), point(mask.right(), mask.bottom()));
            let corners = Corners {
                top_left: px(0.),
                top_right: px(0.),
                bottom_right: r,
                bottom_left: r,
            };
            window.with_content_mask(Some(ContentMask { bounds: seen }), |window| {
                window.paint_quad(fill(shape, color).corner_radii(corners));
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
