//! A change row's actions as they are drawn (U22k7): "Open in new window",
//! "Revert" and "Delete" hide until the row is hovered or selected
//! (ChangesList.tsx:918-964, `opacity-0 group-hover:opacity-100`), and one
//! the keyboard focuses shows by itself, with its ring. Read back pixel by
//! pixel from gpui's headless Metal renderer (no window on screen), over
//! the demo fixture. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::data::GitData;
use claudius_git::fixture::FixtureGitData;
use claudius_git::page::Scope;
use claudius_git::view::GitScreen;
use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
use claudius_theme::Theme as Tokens;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseMoveEvent, Pixels, PlatformInput, Point, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const THEME: ThemeName = ThemeName::Dark;
const SIZE: (f32, f32) = (1280., 800.);
/// The first row (the 13th Tab stop is its checkbox, the 14th to 16th its
/// actions) and one further down.
const FIRST: &str = "staged-lib/server/git.ts";
const OTHER: &str = "worktree-components/git/ChangesList.tsx";
const ACTIONS: [&str; 3] = ["open-window", "revert", "delete"];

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

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    screen: Entity<GitScreen>,
}

struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let p = |v: f32| ((v + 0.5) * self.scale) as usize;
        let i = (p(y) * self.width + p(x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

fn accent() -> [u8; 3] {
    let c = gpui::Rgba::from(hsla(Tokens::of(THEME).palette.accent));
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// What is drawn of a 16 px action.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Drawn {
    /// Nothing: every pixel is the row's own surface.
    Hidden,
    /// Its icon.
    Icon,
    /// Its icon inside the focus ring.
    Ringed,
}

fn stage() -> Stage {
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
    probe::enable();
    let data: Arc<dyn GitData> = Arc::new(FixtureGitData::demo());
    let (handle, screen): (AnyWindowHandle, Entity<GitScreen>) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(SIZE.0), px(SIZE.1)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| GitScreen::new(data, cx)),
            )
        })
        .expect("the window");
    let scope = Scope {
        id: "wks_3f2a9c81d0e4".into(),
        name: "claudius".into(),
        root_path: "/Users/demo/src/claudius".into(),
        commit_prefix: None,
    };
    cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(scope), THEME, cx)));
    let mut stage = Stage { cx, handle, screen };
    stage.draw();
    stage
}

impl Stage {
    fn draw(&mut self) {
        for _ in 0..4 {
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

    fn event(&mut self, event: PlatformInput) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("the window");
    }

    /// Tab's press and release, `n` times: the keyboard's focus.
    fn tab(&mut self, n: usize) {
        let keystroke = Keystroke::parse("tab").expect("a key");
        for _ in 0..n {
            self.event(PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }));
            self.event(PlatformInput::KeyUp(KeyUpEvent {
                keystroke: keystroke.clone(),
            }));
            self.draw();
        }
    }

    fn pointer(&mut self, position: Point<Pixels>) {
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::none(),
        }));
        self.draw();
    }

    fn select(&mut self, path: &'static str, mode: DiffMode) {
        let screen = self.screen.clone();
        self.cx.update(|cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| p.select_change(Some(DiffSelection::new(path, mode))),
                    cx,
                )
            })
        });
        self.draw();
    }

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .unwrap_or_else(|| panic!("{id} isn't drawn"))
            .bounds
            .unwrap_or_else(|| panic!("{id} has no bounds"))
    }

    fn frame(&mut self) -> Frame {
        let image = self
            .cx
            .capture_screenshot(self.handle)
            .expect("a screenshot");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / SIZE.0,
        }
    }

    /// What the frame shows of each of `row`'s three actions.
    fn actions(&mut self, row: &str) -> [Drawn; 3] {
        let boxes = ACTIONS.map(|a| self.bounds(&format!("changes-{a}-{row}")));
        let f = self.frame();
        boxes.map(|b| drawn(&f, b))
    }
}

fn drawn(f: &Frame, b: Bounds<Pixels>) -> Drawn {
    assert_eq!(b.size, size(px(16.), px(16.)), "an action is `h-4 w-4`");
    let (x0, y0) = (f32::from(b.left()), f32::from(b.top()));
    // The row's surface, in the gap before the action.
    let surface = f.at(x0 - 3., y0 + 8.);
    let ink = |x: f32, y: f32| off(f.at(x0 + x, y0 + y), surface) > 24;
    // The icon is 12 px, centred: inside the ring's 2 px.
    let mut icon = 0;
    for y in 2..14 {
        for x in 2..14 {
            icon += usize::from(ink(x as f32, y as f32));
        }
    }
    // The ring: the middle of each edge, 2 px deep.
    let ring = [
        (0., 8.),
        (1., 8.),
        (15., 8.),
        (14., 8.),
        (8., 0.),
        (8., 15.),
    ]
    .iter()
    .filter(|(x, y)| off(f.at(x0 + x, y0 + y), accent()) <= 3)
    .count();
    let edge = (0..16)
        .filter(|i| ink(*i as f32, 0.) || ink(0., *i as f32))
        .count();
    match (icon, ring, edge) {
        (0, 0, 0) => Drawn::Hidden,
        (n, 0, 0) if n >= 8 => Drawn::Icon,
        (n, 6, _) if n >= 8 => Drawn::Ringed,
        other => panic!("an action drawn in part: (icon, ring, edge) = {other:?}"),
    }
}

use Drawn::{Hidden, Icon, Ringed};

#[test]
fn a_row_s_actions_hide_until_the_keyboard_focuses_one() {
    if !metal() {
        return;
    }
    let mut s = stage();
    assert_eq!(s.actions(FIRST), [Hidden; 3], "as the page shows");
    assert_eq!(s.actions(OTHER), [Hidden; 3]);
    // The row's checkbox: the actions stay hidden.
    s.tab(13);
    assert_eq!(s.actions(FIRST), [Hidden; 3]);
    // Each action in turn shows by itself, with the ring.
    s.tab(1);
    assert_eq!(s.actions(FIRST), [Ringed, Hidden, Hidden]);
    s.tab(1);
    assert_eq!(s.actions(FIRST), [Hidden, Ringed, Hidden]);
    s.tab(1);
    assert_eq!(s.actions(FIRST), [Hidden, Hidden, Ringed]);
    assert_eq!(s.actions(OTHER), [Hidden; 3]);
    // On to the next row's checkbox: hidden again.
    s.tab(1);
    assert_eq!(s.actions(FIRST), [Hidden; 3]);
}

#[test]
fn the_selected_row_and_the_hovered_row_show_their_actions() {
    if !metal() {
        return;
    }
    let mut s = stage();
    // ChangesList.tsx: the selected row's actions stay shown.
    s.select("lib/server/git.ts", DiffMode::Staged);
    assert_eq!(s.actions(FIRST), [Icon; 3]);
    assert_eq!(s.actions(OTHER), [Hidden; 3]);
    // The pointer over another row shows that row's too.
    let over = s.bounds(&format!("change-row-{OTHER}")).center();
    s.pointer(over);
    assert_eq!(s.actions(OTHER), [Icon; 3]);
    assert_eq!(s.actions(FIRST), [Icon; 3]);
    // And away again hides them.
    s.pointer(point(px(900.), px(500.)));
    assert_eq!(s.actions(OTHER), [Hidden; 3]);
    // A focused action of a selected row: the ring on that one, the
    // others as they were.
    s.tab(14);
    assert_eq!(s.actions(FIRST), [Ringed, Icon, Icon]);
}
