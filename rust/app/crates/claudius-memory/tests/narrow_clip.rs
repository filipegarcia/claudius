//! U36b: the CLAUDE.md column in a narrow window. At the desktop app's
//! 800 px least width the column (page.tsx:136, `min-w-0 flex-1` against
//! the two `w-[30%] min-w-[300px] shrink-0` sections) gets about 144 px,
//! and its tab row (the scope tabs, Resolved and Save, ~400 px) doesn't
//! fit: laid out, Resolved sits over the Auto-memory header and Save over
//! its end and the Rules header's start. The column is `overflow-hidden`
//! (in the TS too since U36b), so the row is cut at the column's border
//! instead of running into the headers beside it: nothing of it paints
//! there, and nothing of it takes a click there.
//!
//! The page alone in a 744 px window gives the column the same 144 px.
//! The layout and the clicks through gpui's test window (CoreText); the
//! pixels through the headless Metal renderer (skipped without one).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_memory::MemoryData;
use claudius_memory::fixture::{Call, FixtureMemoryData, demo_route};
use claudius_memory::view::{MemoryScreen, Slot};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers, Pixels,
    TestAppContext, TestDispatcher, VisualTestContext, WindowBounds, WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (744., 760.);
/// What the CLAUDE.md column gets: the window less the two 300 px sections.
const COLUMN: f32 = 144.;
const DRAFT: &str = "# Claudius\n";

/// Where the tab row and its neighbours are laid out.
#[derive(Debug, Clone, Copy)]
struct Layout {
    column: Bounds<Pixels>,
    resolved: Bounds<Pixels>,
    save: Bounds<Pixels>,
    auto: Bounds<Pixels>,
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't drawn"))
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// The page in the narrow window with a dirty draft (so Save is live),
/// through gpui's test window.
fn open(app: &mut TestAppContext, data: &FixtureMemoryData) -> (VisualTestContext, Layout) {
    let memory: Arc<dyn MemoryData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| MemoryScreen::new(memory, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(WINDOW.0), px(WINDOW.1)));
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
    });
    settle(&mut cx);
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.type_into(Slot::ClaudeMd, DRAFT, window, cx));
    });
    settle(&mut cx);
    let layout = Layout {
        column: bounds(&mut cx, "claudemd-section"),
        resolved: bounds(&mut cx, "claudemd-resolved-toggle"),
        save: bounds(&mut cx, "claudemd-save"),
        auto: bounds(&mut cx, "auto-section"),
    };
    (cx, layout)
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

/// The row is laid out wider than the column, as in the TS (the clip
/// doesn't move it): Resolved lands over the Auto-memory section, and
/// Save's middle too.
fn assert_overflows(l: &Layout) {
    assert_eq!(l.column.size.width, px(COLUMN), "{l:?}");
    assert_eq!(l.auto.left(), l.column.right(), "{l:?}");
    let over_auto = |b: Bounds<Pixels>| b.left() > l.auto.left() && b.right() < l.auto.right();
    assert!(over_auto(l.resolved), "Resolved over Auto-memory: {l:?}");
    assert!(l.save.left() > l.auto.left(), "Save past the column: {l:?}");
    assert!(
        l.save.center().x < l.auto.right(),
        "Save's middle over Auto-memory: {l:?}"
    );
}

/// Resolved and Save, laid out over the Auto-memory section, take no click
/// there: the column's clip cuts their hitboxes too. (Unclipped, a click on
/// the Auto-memory header switched the column to the resolved view, or
/// saved the CLAUDE.md draft.)
#[test]
fn the_cut_off_buttons_take_no_click_over_auto_memory() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let (mut cx, l) = open(&mut app, &data);
    assert_overflows(&l);
    data.clear_calls();
    cx.simulate_click(l.save.center(), Modifiers::none());
    settle(&mut cx);
    assert!(
        !data
            .calls()
            .iter()
            .any(|c| matches!(c, Call::SaveClaudeMd { .. })),
        "a click over Auto-memory saved: {:?}",
        data.calls()
    );
    cx.simulate_click(l.resolved.center(), Modifiers::none());
    settle(&mut cx);
    assert!(
        cx.debug_bounds("claudemd-resolved").is_none(),
        "a click over Auto-memory opened the resolved view"
    );
    assert!(
        cx.debug_bounds("claudemd-editor").is_some(),
        "the editor stays"
    );
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

/// Nothing of the tab row paints over the Auto-memory header: across the
/// rows Resolved and Save span, every pixel of the header off its own
/// content (past its count, round its `+`) is the header's bare
/// background, the pixel above it in the header's top padding (which the
/// row's buttons never reach). (Unclipped, Resolved and Save painted
/// there, under the header's 40% fill.)
#[test]
fn nothing_of_the_tab_row_paints_over_auto_memory() {
    if let Err(e) = MetalHeadlessRenderer::new() {
        // GF817: CI can ask for the pixels.
        let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
        assert!(!required, "no Metal renderer: {e}");
        eprintln!("no Metal renderer ({e}): skipped");
        return;
    }
    let data = FixtureMemoryData::demo();
    let (l, head, count, add) = {
        let mut app = app();
        let (mut cx, l) = open(&mut app, &data);
        let head = bounds(&mut cx, "auto-head");
        let count = bounds(&mut cx, "auto-count");
        let add = bounds(&mut cx, "auto-add");
        (l, head, count, add)
    };
    assert_overflows(&l);
    assert!(
        head.top() + px(2.) < l.resolved.top().min(l.save.top()),
        "{head:?} {l:?}"
    );

    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let memory: Arc<dyn MemoryData> = Arc::new(data.clone());
    let (handle, screen): (AnyWindowHandle, Entity<MemoryScreen>) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(WINDOW.0), px(WINDOW.1)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| MemoryScreen::new(memory, cx)),
            )
        })
        .expect("window");
    let draw = |cx: &mut HeadlessAppContext| {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("draw");
        }
        cx.run_until_parked();
    };
    cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx)));
    draw(&mut cx);
    cx.update_window(handle, |_, window, cx| {
        screen.update(cx, |s, cx| s.type_into(Slot::ClaudeMd, DRAFT, window, cx))
    })
    .expect("type");
    draw(&mut cx);

    let image = cx.capture_screenshot(handle).expect("screenshot");
    let width = image.width() as usize;
    let raw = image.into_raw();
    let scale = width as f32 / WINDOW.0;
    let device = |v: Pixels| (f32::from(v) * scale).round() as usize;
    let at = |x: usize, y: usize| {
        let i = (y * width + x) * 4;
        [raw[i], raw[i + 1], raw[i + 2]]
    };

    let blank = device(head.top()) + 4;
    let xs: Vec<usize> = (device(count.right()) + 4..device(add.left()) - 4)
        .chain(device(add.right()) + 4..device(head.right()) - 2)
        .collect();
    let rows = device(l.resolved.top().min(l.save.top()))
        ..device(l.resolved.bottom().max(l.save.bottom()));
    let mut painted = Vec::new();
    for y in rows {
        for &x in &xs {
            let (got, bare) = (at(x, y), at(x, blank));
            if off(got, bare) > 2 {
                painted.push((x, y, got, bare));
            }
        }
    }
    assert!(
        painted.is_empty(),
        "{} pixels of the Auto-memory header aren't its background (first {:?}); layout {l:?}",
        painted.len(),
        painted.first()
    );
}
