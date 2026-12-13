//! `thin_scroll_y`: a box that is `overflow-y-auto scroll-thin`
//! (app/globals.css:231-242). Headless layout: where the scrollbar's strip
//! stands, what it takes from the content, and when it is there at all.
//! The thumb's pixels are read in `claudius-chat/tests/thin_scroll_pixels.rs`,
//! on the three transcript boxes that use it.

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::thin_scroll::{THIN_PX, THIN_RADIUS_PX, thin_scroll_y};
use gpui::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _,
    Pixels, Render, ScrollDelta, ScrollEvent, ScrollSource, Styled as _, TestAppContext,
    TouchPhase, VisualTestContext, Window, div, point, px, size,
};

/// A 300 px wide box, at most 100 px high, `pad` px of padding and a
/// `border` px border, around content `content` px high; under a 20 px
/// margin on its frame.
struct Page {
    content: f32,
    pad: f32,
    border: f32,
    /// A second box under the first, with its own id and content.
    second: Option<f32>,
}

impl Page {
    fn new(content: f32) -> Self {
        Page {
            content,
            pad: 0.,
            border: 0.,
            second: None,
        }
    }

    fn a_box(&self, id: &'static str, content: f32) -> impl IntoElement {
        let (text, bar): (&'static str, &'static str) = if id == "one" {
            ("text", "bar")
        } else {
            ("text-2", "bar-2")
        };
        let body = div()
            .debug_selector(move || id.to_owned())
            .max_h(px(100.))
            .p(px(self.pad))
            .when_border(self.border)
            .child(
                div()
                    .debug_selector(move || text.to_owned())
                    .h(px(content))
                    .w_full(),
            );
        thin_scroll_y(id, body)
            .border(self.border)
            .frame(|f| f.mt(px(20.)).ml(px(20.)))
            .bar_selector(bar)
    }
}

trait WhenBorder {
    fn when_border(self, width: f32) -> Self;
}

impl WhenBorder for gpui::Div {
    fn when_border(self, width: f32) -> Self {
        if width > 0. {
            self.border(px(width))
        } else {
            self
        }
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(320.))
            .flex()
            .flex_col()
            .child(self.a_box("one", self.content))
            .children(self.second.map(|c| self.a_box("two", c)))
    }
}

fn init(app: &mut TestAppContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
}

fn open(app: &mut TestAppContext, page: Page) -> (Entity<Page>, &mut VisualTestContext) {
    let (view, cx) = app.add_window_view(|_, _| page);
    cx.simulate_resize(size(px(600.), px(600.)));
    settle(cx);
    (view, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        draw(cx);
    }
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn wheel(cx: &mut VisualTestContext, selector: &'static str, dy: f32) {
    let at = bounds(cx, selector).center();
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

/// `.scroll-thin::-webkit-scrollbar { width: 8px }`, its thumb
/// `border-radius: 4px`.
#[test]
fn the_stylesheet_s_sizes() {
    assert_eq!((THIN_PX, THIN_RADIUS_PX), (8., 4.));
}

/// Content taller than the box: the box stops at its `max_h` and scrolls,
/// the scrollbar's strip stands at its right edge, as tall as the box, and
/// the content is 8 px narrower.
#[gpui::test]
fn a_box_that_scrolls_shows_the_strip_and_gives_it_8_px(app: &mut TestAppContext) {
    init(app);
    let (_, cx) = open(app, Page::new(300.));
    let (frame, text, bar) = (bounds(cx, "one"), bounds(cx, "text"), bounds(cx, "bar"));
    // The frame's margins place the box.
    assert_eq!(frame.origin, point(px(20.), px(20.)));
    assert_eq!(frame.size, size(px(300.), px(100.)));
    assert_eq!(bar.size, size(px(8.), px(100.)));
    assert_eq!(bar.right(), frame.right());
    assert_eq!(bar.top(), frame.top());
    assert_eq!(text.size, size(px(292.), px(300.)));
    assert_eq!(text.right(), bar.left());

    // The wheel scrolls the content under the strip, which stays.
    wheel(cx, "one", -50.);
    assert_eq!(bounds(cx, "text").origin.y, text.origin.y - px(50.));
    assert_eq!(bounds(cx, "bar"), bar);
    wheel(cx, "one", -100_000.);
    assert_eq!(bounds(cx, "text").bottom(), frame.bottom());
    wheel(cx, "one", 100_000.);
    assert_eq!(bounds(cx, "text"), text);
}

/// Content that fits: no strip, the whole width, nothing scrolls. And
/// content exactly as tall as the box fits.
#[gpui::test]
fn a_box_that_fits_has_no_strip(app: &mut TestAppContext) {
    init(app);
    for content in [40., 100.] {
        let (_, cx) = open(app, Page::new(content));
        assert!(!drawn(cx, "bar"), "{content} px of content");
        let (frame, text) = (bounds(cx, "one"), bounds(cx, "text"));
        assert_eq!(frame.origin, point(px(20.), px(20.)));
        assert_eq!(frame.size, size(px(300.), px(content)));
        assert_eq!(text.size, size(px(300.), px(content)));
        wheel(cx, "one", -50.);
        assert_eq!(bounds(cx, "text"), text);
    }
    let (_, cx) = open(app, Page::new(101.));
    assert!(drawn(cx, "bar"), "one pixel more scrolls");
}

/// The strip stands inside the box's border, and its 8 px come on top of
/// the box's own padding.
#[gpui::test]
fn the_strip_is_inside_the_border_and_the_padding_stays(app: &mut TestAppContext) {
    init(app);
    let mut page = Page::new(300.);
    (page.pad, page.border) = (12., 2.);
    let (_, cx) = open(app, page);
    let (frame, text, bar) = (bounds(cx, "one"), bounds(cx, "text"), bounds(cx, "bar"));
    assert_eq!(frame.size, size(px(300.), px(100.)));
    assert_eq!(bar.size, size(px(8.), px(96.)));
    assert_eq!(bar.right(), frame.right() - px(2.));
    assert_eq!(bar.top(), frame.top() + px(2.));
    // Border, padding, text, padding, strip, border.
    assert_eq!(text.left(), frame.left() + px(14.));
    assert_eq!(text.right(), bar.left() - px(12.));
    assert_eq!(text.size.width, px(300. - 2. * 14. - 8.));

    // The same box when it fits: padding and border only.
    let mut page = Page::new(40.);
    (page.pad, page.border) = (12., 2.);
    let (_, cx) = open(app, page);
    assert!(!drawn(cx, "bar"));
    assert_eq!(bounds(cx, "text").size.width, px(300. - 2. * 14.));
}

/// The strip comes and goes with the content: a box whose content grows
/// past it gets the strip, and loses it when the content fits again.
#[gpui::test]
fn the_strip_follows_the_content(app: &mut TestAppContext) {
    init(app);
    let (view, cx) = open(app, Page::new(40.));
    assert!(!drawn(cx, "bar"));
    let grow = |cx: &mut VisualTestContext, content: f32| {
        cx.update(|_, cx| {
            view.update(cx, |p, cx| {
                p.content = content;
                cx.notify();
            })
        });
        settle(cx);
    };
    grow(cx, 300.);
    assert!(drawn(cx, "bar"));
    assert_eq!(bounds(cx, "text").size.width, px(292.));
    grow(cx, 40.);
    assert!(!drawn(cx, "bar"));
    assert_eq!(bounds(cx, "text").size.width, px(300.));
}

/// Two boxes keep their own scroll position and their own strip.
#[gpui::test]
fn two_boxes_scroll_on_their_own(app: &mut TestAppContext) {
    init(app);
    let mut page = Page::new(300.);
    page.second = Some(40.);
    let (view, cx) = open(app, page);
    assert!(drawn(cx, "bar") && !drawn(cx, "bar-2"));
    assert_eq!(bounds(cx, "two").origin.y, px(20. + 100. + 20.));

    cx.update(|_, cx| {
        view.update(cx, |p, cx| {
            p.second = Some(500.);
            cx.notify();
        })
    });
    settle(cx);
    let (one, two) = (bounds(cx, "text"), bounds(cx, "text-2"));
    assert_eq!(bounds(cx, "bar-2").top(), bounds(cx, "two").top());
    wheel(cx, "two", -70.);
    assert_eq!(bounds(cx, "text").origin.y, one.origin.y, "the first stays");
    assert_eq!(bounds(cx, "text-2").origin.y, two.origin.y - px(70.));
}
