//! U21c2w1: a `claudius-select` opened inside a deferred layer (such as a
//! priority-2 `claudius-dialog`) is prepainted in GPUI's second deferred round
//! — after every round-1 draw, including the priority-99 title bar — while
//! paint sorts all rounds by priority. With `DEFAULT_PRIORITY` (100 > 99), an
//! upward-flipped list that reaches `y < 32` both paints and hit-tests over the
//! title bar (matching Chromium's native `<select>` popup), never painting
//! under the bar while silently stealing clicks there. macOS (CoreText + Metal).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_select::{Answer, DEFAULT_PRIORITY, Ids, Look, PageSelect, Spec, sync};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
    InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels, Point, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowBounds, WindowOptions, deferred, div, point, px, rgb, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const BAR_HEIGHT: f32 = 32.;
const TITLE_BAR_PRIORITY: usize = 99;
const DIALOG_PRIORITY: usize = 2;
/// Distinct title bar colour so the pixel test can tell bar from select panel.
const BAR_RGB: u32 = 0x1155aa;

struct Host {
    open: bool,
    value: usize,
    bar_overlap_clicks: usize,
    bar_outside_clicks: usize,
    select: Option<PageSelect>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options: Vec<String> = (0..10).map(|i| format!("Option {i}")).collect();
        let spec = Spec::new(Ids::new("nested-pick"), options, Some(self.value)).open(self.open);
        sync(&mut self.select, Some(spec), cx);
        let select =
            self.select
                .as_ref()
                .unwrap()
                .render(ThemeName::Dark, cx, |h: &mut Host, a, _, cx| {
                    match a {
                        Answer::Open => h.open = true,
                        Answer::Close => h.open = false,
                        Answer::Pick(i) => {
                            h.value = i;
                            h.open = false;
                        }
                        Answer::Submit => {}
                    }
                    cx.notify();
                });

        // Round-1 deferred title bar at priority 99 (matches `claudius-app`'s
        // `TITLE_BAR_PRIORITY`).
        let title_bar = deferred(
            div()
                .id("titlebar")
                .debug_selector(|| "titlebar".into())
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(BAR_HEIGHT))
                .bg(rgb(BAR_RGB))
                .flex()
                .items_center()
                .child(
                    div()
                        .id("bar-overlap")
                        .debug_selector(|| "bar-overlap".into())
                        .w(px(220.))
                        .h(px(BAR_HEIGHT))
                        .on_click(cx.listener(|h, _, _, cx| {
                            h.bar_overlap_clicks += 1;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("bar-outside")
                        .debug_selector(|| "bar-outside".into())
                        .flex_1()
                        .h(px(BAR_HEIGHT))
                        .on_click(cx.listener(|h, _, _, cx| {
                            h.bar_outside_clicks += 1;
                            cx.notify();
                        })),
                ),
        )
        .with_priority(TITLE_BAR_PRIORITY);

        // Round-1 deferred dialog backdrop at priority 2 (matches
        // `claudius-dialog`'s default), with the select nested inside it so
        // the select's open list is a round-2 deferred draw. Positioned near
        // the bottom of a short window so opening it flips upward into y < 32.
        let dialog = deferred(
            div()
                .id("dialog-backdrop")
                .debug_selector(|| "dialog-backdrop".into())
                .occlude()
                .absolute()
                .inset_0()
                .bg(rgb(0x222222))
                .child(
                    div()
                        .absolute()
                        .top(px(120.))
                        .left(px(16.))
                        .w(px(180.))
                        .child(select),
                ),
        )
        .with_priority(DIALOG_PRIORITY);

        div()
            .size_full()
            .relative()
            .bg(rgb(0x000000))
            .child(title_bar)
            .child(dialog)
    }
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't drawn"))
}

#[test]
fn nested_select_over_title_bar_hit_tests_consistently() {
    assert!(
        Look::default().priority == DEFAULT_PRIORITY && DEFAULT_PRIORITY > TITLE_BAR_PRIORITY,
        "select popup priority ({}) must sit above TITLE_BAR_PRIORITY ({TITLE_BAR_PRIORITY})",
        Look::default().priority
    );

    let app = app();
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Host {
                    open: false,
                    value: 2,
                    bar_overlap_clicks: 0,
                    bar_outside_clicks: 0,
                    select: None,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(400.), px(160.)));
    settle(&mut cx);

    // Open the nested select.
    host.update(&mut cx, |h, cx| {
        h.open = true;
        cx.notify();
    });
    settle(&mut cx);

    let bar = bounds(&mut cx, "bar-overlap");
    let list = bounds(&mut cx, "nested-pick-list");
    let opt0 = bounds(&mut cx, "nested-pick-option-Option 0");
    assert!(
        list.top() < px(BAR_HEIGHT) && opt0.top() < px(BAR_HEIGHT),
        "upward-flipped list ({list:?}) and option 0 ({opt0:?}) should reach y < {BAR_HEIGHT}"
    );

    // Click Option 0 inside the region overlapping the title bar (y < 32):
    // the select takes the click (matching its priority 100 paint layer).
    let overlap_pt = point(opt0.center().x, opt0.top() + px(6.));
    assert!(bar.contains(&overlap_pt) && opt0.contains(&overlap_pt));
    cx.simulate_click(overlap_pt, Modifiers::none());
    settle(&mut cx);
    let (open, value, overlap_clicks) = cx.read(|cx| {
        let h = host.read(cx);
        (h.open, h.value, h.bar_overlap_clicks)
    });
    assert!(!open, "clicking Option 0 closed the select");
    assert_eq!(value, 0);
    assert_eq!(
        overlap_clicks, 0,
        "bar underneath the select popup must not also take the click"
    );

    // Re-open and click the title bar outside the select popup: the title bar
    // button receives the click and the select closes via on_mouse_down_out.
    host.update(&mut cx, |h, cx| {
        h.open = true;
        cx.notify();
    });
    settle(&mut cx);
    let outside = bounds(&mut cx, "bar-outside");
    let outside_pt = outside.center();
    assert!(!bounds(&mut cx, "nested-pick-list").contains(&outside_pt));
    cx.simulate_click(outside_pt, Modifiers::none());
    settle(&mut cx);
    let (open, outside_clicks) = cx.read(|cx| {
        let h = host.read(cx);
        (h.open, h.bar_outside_clicks)
    });
    assert!(!open, "outside click on title bar closed the select");
    assert_eq!(
        outside_clicks, 1,
        "title bar outside the select popup took the click"
    );
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

#[test]
fn nested_select_paints_over_title_bar_where_it_takes_clicks() {
    if let Err(e) = MetalHeadlessRenderer::new() {
        // GF817: CI can ask for the pixels.
        let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
        assert!(!required, "no Metal renderer: {e}");
        eprintln!("no Metal renderer ({e}): skipped");
        return;
    }
    let w = 400.;
    let h = 160.;
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        cx.set_reduce_motion(true);
    });
    let (handle, _host): (AnyWindowHandle, Entity<Host>) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(w), px(h)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|_| Host {
                        open: true,
                        value: 0,
                        bar_overlap_clicks: 0,
                        bar_outside_clicks: 0,
                        select: None,
                    })
                },
            )
        })
        .expect("window");

    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("draw");
    }
    cx.run_until_parked();

    let image = cx.capture_screenshot(handle).expect("screenshot");
    let width = image.width() as usize;
    let raw = image.into_raw();
    let scale = width as f32 / w;
    let at = |p: Point<Pixels>| -> [u8; 3] {
        let d = |v: Pixels| ((f32::from(v) + 0.5) * scale) as usize;
        let i = (d(p.y) * width + d(p.x)) * 4;
        [raw[i], raw[i + 1], raw[i + 2]]
    };

    let bar_rgb = [
        ((BAR_RGB >> 16) & 0xff) as u8,
        ((BAR_RGB >> 8) & 0xff) as u8,
        (BAR_RGB & 0xff) as u8,
    ];

    // Outside the select list in y < 32 (over the priority-2 dialog backdrop):
    // the priority-99 title bar paints over the dialog.
    let outside_px = at(point(px(320.), px(16.)));
    assert!(
        off(outside_px, bar_rgb) <= 4,
        "title bar should paint over priority-2 dialog outside select: got {outside_px:?}, want {bar_rgb:?}"
    );

    // Inside the select list in y < 32 (right side of the 180 px list, clear of
    // "Option 0" text on the left): the nested select paints OVER the title bar,
    // matching its round-2 hit-test order.
    let inside_px = at(point(px(160.), px(16.)));
    assert!(
        off(inside_px, bar_rgb) > 40,
        "nested select must paint over the title bar in y < 32 (not under it): got {inside_px:?}, bar is {bar_rgb:?}"
    );
}
