//! `thin_scroll`: a box that is `overflow-auto scroll-thin`
//! (app/globals.css:231-242, U21c2k). Headless layout: the second strip at
//! the box's bottom edge, what the two take from the content, the corner
//! they leave, and that `thin_scroll_y` still never scrolls sideways.

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::thin_scroll::{thin_scroll, thin_scroll_y};
use gpui::{
    Bounds, Context, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels,
    Render, ScrollDelta, ScrollEvent, ScrollSource, Styled as _, TestAppContext, TouchPhase,
    VisualTestContext, Window, div, point, px, size,
};

/// A 300 px wide box, at most 100 px high, with `pad` px of padding and a
/// `border` px border, around content of a fixed size that does not
/// shrink (a `<pre>`'s lines); under a 20 px margin on its frame.
struct Page {
    content: (f32, f32),
    pad: f32,
    border: f32,
    /// `overflow-auto` (else `overflow-y-auto`).
    sideways: bool,
}

impl Page {
    fn new(width: f32, height: f32) -> Self {
        Page {
            content: (width, height),
            pad: 0.,
            border: 0.,
            sideways: true,
        }
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (w, h) = self.content;
        let mut body = div()
            .debug_selector(|| "box".to_owned())
            .max_h(px(100.))
            .p(px(self.pad))
            .flex()
            .child(
                div()
                    .debug_selector(|| "text".to_owned())
                    .flex_none()
                    .w(px(w))
                    .h(px(h)),
            );
        if self.border > 0. {
            body = body.border(px(self.border));
        }
        let scroll = match self.sideways {
            true => thin_scroll("box", body),
            false => thin_scroll_y("box", body),
        };
        div().w(px(320.)).flex().flex_col().child(
            scroll
                .border(self.border)
                .frame(|f| f.mt(px(20.)).ml(px(20.)))
                .bar_selector("bar"),
        )
    }
}

fn open(app: &mut TestAppContext, page: Page) -> &mut VisualTestContext {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (_, cx) = app.add_window_view(|_, _| page);
    cx.simulate_resize(size(px(600.), px(600.)));
    settle(cx);
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn wheel(cx: &mut VisualTestContext, dx: f32, dy: f32) {
    let at = bounds(cx, "box").center();
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

/// Content wider than the box and no taller: one strip, at the bottom
/// edge, as wide as the box, and the box is 8 px taller for it (the
/// browser's scrollbar adds to an `auto` height the same way).
#[gpui::test]
fn wide_content_gets_the_bottom_strip_only(app: &mut TestAppContext) {
    let cx = open(app, Page::new(700., 40.));
    assert!(!drawn(cx, "bar"), "nothing to scroll down");
    let (frame, text, bar) = (bounds(cx, "box"), bounds(cx, "text"), bounds(cx, "bar-x"));
    assert_eq!(frame.origin, point(px(20.), px(20.)));
    assert_eq!(frame.size, size(px(300.), px(48.)));
    assert_eq!(bar.size, size(px(300.), px(8.)));
    assert_eq!(bar.bottom(), frame.bottom());
    assert_eq!(bar.left(), frame.left());
    assert_eq!(text.size, size(px(700.), px(40.)));
    assert_eq!(text.bottom(), bar.top());

    // The wheel scrolls sideways, to the content's last pixel and back.
    wheel(cx, -50., 0.);
    assert_eq!(bounds(cx, "text").origin.x, text.origin.x - px(50.));
    assert_eq!(bounds(cx, "bar-x"), bar, "the strip stays");
    wheel(cx, -100_000., 0.);
    assert_eq!(bounds(cx, "text").right(), frame.right());
    wheel(cx, 100_000., 0.);
    assert_eq!(bounds(cx, "text"), text);
}

/// Content wider and taller: both strips, each 8 px short of the corner
/// where they meet, and scrolled to the end the content's last pixel is
/// beside the vertical strip and above the horizontal one.
#[gpui::test]
fn wide_and_tall_content_gets_both_strips_and_an_empty_corner(app: &mut TestAppContext) {
    let cx = open(app, Page::new(700., 300.));
    let frame = bounds(cx, "box");
    let (bar, bar_x) = (bounds(cx, "bar"), bounds(cx, "bar-x"));
    assert_eq!(frame.size, size(px(300.), px(100.)));
    assert_eq!(bar.size, size(px(8.), px(92.)));
    assert_eq!((bar.top(), bar.right()), (frame.top(), frame.right()));
    assert_eq!(bar_x.size, size(px(292.), px(8.)));
    assert_eq!(
        (bar_x.left(), bar_x.bottom()),
        (frame.left(), frame.bottom())
    );
    assert_eq!(bar.bottom(), bar_x.top());
    assert_eq!(bar_x.right(), bar.left());

    // (One wheel event scrolls one way.)
    wheel(cx, -100_000., 0.);
    wheel(cx, 0., -100_000.);
    let text = bounds(cx, "text");
    assert_eq!(text.right(), bar.left());
    assert_eq!(text.bottom(), bar_x.top());
}

/// Both strips stand inside the border, and their 8 px come on top of the
/// box's padding.
#[gpui::test]
fn both_strips_are_inside_the_border_and_the_padding_stays(app: &mut TestAppContext) {
    let mut page = Page::new(700., 300.);
    (page.pad, page.border) = (12., 2.);
    let cx = open(app, page);
    let frame = bounds(cx, "box");
    let (bar, bar_x) = (bounds(cx, "bar"), bounds(cx, "bar-x"));
    assert_eq!(bar.size, size(px(8.), px(100. - 4. - 8.)));
    assert_eq!(bar.right(), frame.right() - px(2.));
    assert_eq!(bar_x.size, size(px(300. - 4. - 8.), px(8.)));
    assert_eq!(bar_x.bottom(), frame.bottom() - px(2.));
    let text = bounds(cx, "text");
    assert_eq!(text.left(), frame.left() + px(14.));
    assert_eq!(text.top(), frame.top() + px(14.));

    // Scrolled to the end, the padding is between the content and each
    // strip. (Without a border: gpui-pre 0.3.12 leaves a box's border out
    // of how far it scrolls, with or without this helper, so a bordered
    // box stops two border widths early.)
    let mut page = Page::new(700., 300.);
    page.pad = 12.;
    let cx = open(app, page);
    let (bar, bar_x) = (bounds(cx, "bar"), bounds(cx, "bar-x"));
    // (One wheel event scrolls one way.)
    wheel(cx, -100_000., 0.);
    wheel(cx, 0., -100_000.);
    let text = bounds(cx, "text");
    assert_eq!(text.right(), bar.left() - px(12.));
    assert_eq!(text.bottom(), bar_x.top() - px(12.));
}

/// Content taller only: the vertical strip, the whole height, as
/// `thin_scroll_y` draws it. Content that fits: no strip.
#[gpui::test]
fn tall_content_gets_the_right_strip_only_and_content_that_fits_none(app: &mut TestAppContext) {
    let cx = open(app, Page::new(200., 300.));
    assert!(!drawn(cx, "bar-x"));
    let (frame, bar) = (bounds(cx, "box"), bounds(cx, "bar"));
    assert_eq!(bar.size, size(px(8.), px(100.)));
    assert_eq!(bar.right(), frame.right());

    let cx = open(app, Page::new(300., 100.));
    assert!(!drawn(cx, "bar") && !drawn(cx, "bar-x"));
    assert_eq!(bounds(cx, "box").size, size(px(300.), px(100.)));
    wheel(cx, -50., -50.);
    assert_eq!(bounds(cx, "text").origin, point(px(20.), px(20.)));
}

/// The vertical strip's 8 px can be what makes the content too wide: the
/// second strip then shows too, as in the browser.
#[gpui::test]
fn the_right_strip_s_width_can_bring_the_bottom_one(app: &mut TestAppContext) {
    let cx = open(app, Page::new(296., 300.));
    assert!(drawn(cx, "bar") && drawn(cx, "bar-x"));
    assert_eq!(bounds(cx, "bar").size.height, px(92.));
}

/// `thin_scroll_y` is `overflow-y-auto`: wide content gets no bottom
/// strip and nothing moves it sideways.
#[gpui::test]
fn the_vertical_box_never_scrolls_sideways(app: &mut TestAppContext) {
    let mut page = Page::new(700., 300.);
    page.sideways = false;
    let cx = open(app, page);
    assert!(drawn(cx, "bar") && !drawn(cx, "bar-x"));
    assert_eq!(bounds(cx, "bar").size, size(px(8.), px(100.)));
    // (GPUI gives a sideways wheel to the one axis that scrolls.)
    let text = bounds(cx, "text");
    wheel(cx, -50., 0.);
    assert_eq!(bounds(cx, "text").origin.x, text.origin.x);
    wheel(cx, -100_000., 0.);
    assert_eq!(bounds(cx, "text").origin.x, text.origin.x);
}

/// Each strip sees twice its length in content. Moving the grab point
/// by a quarter track must scroll exactly half the available distance.
#[gpui::test]
fn dragging_both_thumbs_maps_to_the_visible_content(app: &mut TestAppContext) {
    use gpui::MouseButton;
    let cx = open(app, Page::new(584., 184.));
    let before = bounds(cx, "text").origin;
    for (selector, delta) in [
        ("bar", point(px(0.), px(23.))),
        ("bar-x", point(px(73.), px(0.))),
    ] {
        let to = bounds(cx, selector).center();
        let from = to - delta;
        cx.simulate_mouse_move(from, None, Modifiers::default());
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        settle(cx);
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        settle(cx);
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        settle(cx);
    }
    assert_eq!(bounds(cx, "text").origin, before - point(px(146.), px(46.)));
}
