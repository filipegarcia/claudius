//! U12g / U12i as drawn: offscreen Metal frames of the Git page (Dark)
//! over the fixture. A hovered handle is lit (`hover:bg-[var(--accent)]/30`,
//! the strips' hairline `group-hover:bg-[var(--accent)]`), and a held one
//! stays lit though GPUI draws no hover while a drag is on; the busy Refresh
//! turns between frames; a selection in the diff is painted in the theme's
//! `::selection`. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::probe;
use claudius_git::data::GitData;
use claudius_git::fixture::FixtureGitData;
use claudius_git::page::{GitPage, Scope};
use claudius_git::view::GitScreen;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_theme::{Rgba, Theme, color::with_opacity};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, PlatformInput, Point, Render, Styled as _, Window, WindowBounds, WindowOptions, div,
    point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use image::RgbaImage;

const WIDTH: f32 = 1280.;
const THEME: ThemeName = ThemeName::Dark;

fn metal() -> bool {
    match MetalHeadlessRenderer::new() {
        Ok(_) => true,
        Err(e) => {
            // GF817: CI can ask for the pixels.
            let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
            assert!(!required, "no Metal renderer: {e}");
            eprintln!("no Metal renderer ({e}): skipped");
            false
        }
    }
}

fn headless() -> HeadlessAppContext {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(THEME, cx);
        claudius_git::view::bind(cx);
    });
    cx
}

fn options() -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size: size(px(WIDTH), px(800.)),
        })),
        focus: false,
        show: false,
        ..Default::default()
    }
}

struct Page {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    screen: Option<Entity<GitScreen>>,
}

/// The Git page over the demo repo, probed (its handles' bounds).
fn page() -> Page {
    probe::enable();
    let mut cx = headless();
    let data: Arc<dyn GitData> = Arc::new(FixtureGitData::demo());
    let (handle, screen): (AnyWindowHandle, Entity<GitScreen>) = cx
        .update(|cx| {
            gpui_kit::open_window(options(), cx, |_window, cx| {
                cx.new(|cx| GitScreen::new(data, cx))
            })
        })
        .expect("the window");
    let scope = Scope {
        id: "wks_3f2a9c81d0e4".into(),
        name: "claudius".into(),
        root_path: "/Users/demo/src/claudius".into(),
        commit_prefix: None,
    };
    cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(scope), THEME, cx)));
    let mut page = Page {
        cx,
        handle,
        screen: Some(screen),
    };
    page.draw();
    page
}

impl Page {
    fn draw(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .expect("the window");
        }
        self.cx.run_until_parked();
    }

    fn shot(&mut self) -> RgbaImage {
        self.cx.capture_screenshot(self.handle).expect("a frame")
    }

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| {
                probe::find(window, id).and_then(|s| s.bounds)
            })
            .expect("the window")
            .unwrap_or_else(|| panic!("{id} wasn't probed"))
    }

    fn set(&mut self, f: impl FnOnce(&mut GitPage) + 'static) {
        let screen = self.screen.clone().expect("the page");
        self.cx.update(|cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        f(p);
                        Vec::new()
                    },
                    cx,
                )
            })
        });
        self.draw();
    }

    fn input(&mut self, event: PlatformInput) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("the window");
        self.draw();
    }

    fn down(&mut self, at: Point<Pixels>, clicks: usize) {
        self.input(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: clicks,
            first_mouse: false,
        }));
    }

    fn held_move(&mut self, at: Point<Pixels>) {
        self.input(PlatformInput::MouseMove(MouseMoveEvent {
            position: at,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        }));
    }

    /// The pointer at `at`, no button down.
    fn hover(&mut self, at: Point<Pixels>) {
        self.input(PlatformInput::MouseMove(MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: Modifiers::none(),
        }));
    }

    /// The pointer away from the handles.
    fn away(&mut self) {
        self.hover(point(px(WIDTH - 10.), px(10.)));
    }

    fn up(&mut self, at: Point<Pixels>, clicks: usize) {
        self.input(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: clicks,
        }));
    }
}

fn rgb8(c: Rgba) -> [u8; 3] {
    let [r, g, b, _] = c.to_rgba8();
    [r, g, b]
}

/// `top` (its alpha) over the opaque `under`, as the compositor blends.
fn over(top: Rgba, under: [u8; 3]) -> [u8; 3] {
    let mix = |t: f32, u: u8| {
        let v = t.clamp(0., 1.) * top.a + f32::from(u) / 255. * (1. - top.a);
        (v * 255.).round() as u8
    };
    [
        mix(top.r, under[0]),
        mix(top.g, under[1]),
        mix(top.b, under[2]),
    ]
}

fn near(a: [u8; 3], b: [u8; 3], by: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= by)
}

/// The frame's pixel under the point `(x, y)` of the window.
fn at(frame: &RgbaImage, x: f32, y: f32) -> [u8; 3] {
    let scale = frame.width() as f32 / WIDTH;
    let p = frame.get_pixel((x * scale) as u32, (y * scale) as u32).0;
    [p[0], p[1], p[2]]
}

#[test]
fn a_hovered_or_held_handle_is_lit() {
    if !metal() {
        return;
    }
    let accent = Theme::of(THEME).palette.accent;
    let mut page = page();

    // CommitBox.tsx and GitConsole.tsx share the 6 px strip and 32 px hairline.
    page.set(|p| p.console.open = true);
    for id in ["commit-box-resizer", "git-console-resizer"] {
        let strip = page.bounds(id);
        assert_eq!(strip.size.height, px(6.), "{id}");
        let (x, y) = (f32::from(strip.center().x), f32::from(strip.top()) + 3.);
        let off = x - 60.;
        let rest = page.shot();
        let (rest_off, rest_line) = (at(&rest, off, y), at(&rest, x, y));
        assert!(!near(rest_line, rgb8(accent), 8), "{rest_line:?}");
        let want = over(with_opacity(accent, 30.), rest_off);
        // Hovered: `hover:bg-[var(--accent)]/30`, the hairline accent.
        page.hover(point(px(off), strip.center().y));
        let hovered = page.shot();
        assert!(
            near(at(&hovered, off, y), want, 3),
            "hovered strip: {:?}, want {want:?}",
            at(&hovered, off, y)
        );
        assert!(
            near(at(&hovered, x, y), rgb8(accent), 3),
            "hovered hairline"
        );
        page.away();
        assert_eq!(at(&page.shot(), off, y), rest_off);
        // Held, moved sideways (the box keeps its height, the strip stays).
        page.down(strip.center(), 1);
        for dx in [3., 40.] {
            page.held_move(point(strip.center().x + px(dx), strip.center().y));
        }
        let held = page.shot();
        assert!(
            near(at(&held, off, y), want, 3),
            "the strip: {:?}, want {want:?}",
            at(&held, off, y)
        );
        assert!(
            near(at(&held, x, y), rgb8(accent), 3),
            "the hairline: {:?}",
            at(&held, x, y)
        );
        page.up(point(strip.center().x + px(40.), strip.center().y), 1);
        page.away();
        let after = page.shot();
        assert_eq!(at(&after, off, y), rest_off, "out again");
        assert_eq!(at(&after, x, y), rest_line);
    }

    // The seam's `w-1` band (the target's middle 4 px).
    let seam = page.bounds("git-panel-resizer");
    let (x, y) = (f32::from(seam.left()) + 6., f32::from(seam.center().y));
    let rest = at(&page.shot(), x, y);
    let want = over(with_opacity(accent, 30.), rest);
    page.hover(seam.center());
    let got = at(&page.shot(), x, y);
    assert!(near(got, want, 3), "hovered seam: {got:?}, want {want:?}");
    page.away();
    page.down(seam.center(), 1);
    for dy in [3., 40.] {
        page.held_move(point(seam.center().x, seam.center().y + px(dy)));
    }
    let got = at(&page.shot(), x, y);
    assert!(near(got, want, 3), "the seam: {got:?}, want {want:?}");
    page.up(point(seam.center().x, seam.center().y + px(40.)), 1);
    page.away();
    assert_eq!(at(&page.shot(), x, y), rest, "out again");
}

#[test]
fn the_busy_refresh_turns_between_frames() {
    if !metal() {
        return;
    }
    let mut page = page();
    let button = page.bounds("git-refresh");
    let crop = |frame: &RgbaImage| {
        let scale = frame.width() as f32 / WIDTH;
        let (x0, y0) = (
            (f32::from(button.left()) * scale) as u32,
            (f32::from(button.top()) * scale) as u32,
        );
        let (w, h) = (
            (f32::from(button.size.width) * scale) as u32,
            (f32::from(button.size.height) * scale) as u32,
        );
        image::imageops::crop_imm(frame, x0, y0, w, h).to_image()
    };
    // Idle: the same icon on the next frame.
    let a = crop(&page.shot());
    page.cx.advance_clock(Duration::from_millis(250));
    page.draw();
    assert_eq!(crop(&page.shot()), a, "an idle Refresh holds still");
    // Loading: a quarter turn later it is drawn otherwise.
    page.set(|p| p.status_loading = true);
    let b = crop(&page.shot());
    page.cx.advance_clock(Duration::from_millis(250));
    page.draw();
    let c = crop(&page.shot());
    let moved = b
        .pixels()
        .zip(c.pixels())
        .filter(|(p, q)| p.0[..3] != q.0[..3])
        .count();
    assert!(moved > 20, "the arrows turned: {moved} pixels changed");
    // Match Chromium's spin 1s linear infinite. RefreshCw has half-turn
    // symmetry, so compare adjacent quarter turns and the repeated frame.
    let mut previous = c.clone();
    for ms in [500, 750, 1000, 1250] {
        page.cx.advance_clock(Duration::from_millis(250));
        page.draw();
        let next = crop(&page.shot());
        assert_ne!(next, previous, "stopped at {ms} ms");
        previous = next;
    }
    assert_eq!(
        previous, c,
        "the quarter-turn frame repeats after one second"
    );
}

#[test]
fn a_selection_in_the_diff_is_painted_in_the_themes_selection_color() {
    if !metal() {
        return;
    }
    struct Viewer;
    impl Render for Viewer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(claudius_git::view::diff_viewer(
                    format!("@@ -1,1 +1,1 @@\n {}\n", "a".repeat(60)),
                    false,
                    THEME,
                ))
        }
    }
    let mut cx = headless();
    let (handle, _) = cx
        .update(|cx| gpui_kit::open_window(options(), cx, |_, cx| cx.new(|_| Viewer)))
        .expect("the window");
    let mut page = Page {
        cx,
        handle,
        screen: None,
    };
    page.draw();
    // The context row (the second, 20 px each): a double click takes its
    // one long word.
    let row_y = 30.;
    let frame = page.shot();
    let bg = at(&frame, WIDTH - 4., row_y);
    let word = point(px(200.), px(row_y));
    page.down(word, 1);
    page.up(word, 1);
    page.down(word, 2);
    page.up(word, 2);
    let frame = page.shot();
    let want = over(Theme::of(THEME).selection, bg);
    let scale = frame.width() as f32 / WIDTH;
    let (top, bottom) = (
        ((row_y - 10.) * scale) as u32,
        ((row_y + 10.) * scale) as u32,
    );
    let lit = (top..bottom)
        .flat_map(|y| (0..frame.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let p = frame.get_pixel(x, y).0;
            near([p[0], p[1], p[2]], want, 2)
        })
        .count();
    assert!(lit > 200, "{lit} pixels in {want:?}");
}
