//! Send as it is drawn under the pointer's press (GF576): `active:scale-95`
//! (PromptInput.tsx), its disc a little smaller around the same centre, read
//! back pixel by pixel from gpui's headless Metal renderer (no window on
//! screen). Skipped without Metal. macOS only.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, PlatformInput, WindowBounds, WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const THEME: ThemeName = ThemeName::Dark;
const WINDOW: (f32, f32) = (900., 600.);

fn metal() -> bool {
    match MetalHeadlessRenderer::new() {
        Ok(_) => true,
        Err(e) => {
            eprintln!("no Metal renderer ({e}): skipped");
            false
        }
    }
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<ComposerView>,
}

/// One frame: RGBA, row by row.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The pixel at a window position (the middle of that window pixel).
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let p = |v: f32| ((v + 0.5) * self.scale) as usize;
        let i = (p(y) * self.width + p(x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }
}

impl Stage {
    fn open() -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(THEME, cx);
        });
        probe::enable();
        let target: Arc<dyn ComposerTarget> =
            FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
        let (handle, view): (AnyWindowHandle, Entity<ComposerView>) = cx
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
                    |window, cx| cx.new(|cx| ComposerView::new(target, THEME, window, cx)),
                )
            })
            .expect("the window");
        let mut stage = Stage { cx, handle, view };
        let view = stage.view.clone();
        stage
            .cx
            .update_window(stage.handle, |_, window, cx| {
                view.update(cx, |v, cx| v.set_session(Some("s1"), window, cx));
            })
            .expect("the window");
        stage.draw();
        stage
    }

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

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / WINDOW.0,
        }
    }

    /// Where the drawn control whose element id starts with `id` is.
    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        let found = self
            .cx
            .update_window(self.handle, |_, window, _| {
                probe::all(window)
                    .into_iter()
                    .filter(|s| s.path.last().is_some_and(|last| last.starts_with(id)))
                    .filter_map(|s| s.bounds)
                    .collect::<Vec<_>>()
            })
            .expect("the window");
        assert_eq!(found.len(), 1, "one control {id:?} is drawn: {found:?}");
        found[0]
    }
}

#[test]
fn a_pressed_send_shrinks_around_its_centre() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open();
    let view = stage.view.clone();
    stage
        .cx
        .update_window(stage.handle, |_, window, cx| {
            view.update(cx, |v, cx| v.append("hello", window, cx));
        })
        .expect("the window");
    stage.draw();
    let b = stage.bounds("composer-send");
    assert_eq!(f32::from(b.size.width), 32.);
    let (left, right, mid) = (
        f32::from(b.left()),
        f32::from(b.right()) - 1.,
        f32::from(b.center().y),
    );
    let outside = stage.frame().at(left - 2., mid);
    let send = |stage: &mut Stage, event: PlatformInput| {
        stage
            .cx
            .update_window(stage.handle, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("the window");
        stage.draw();
        stage.frame()
    };
    let position = b.center();
    let over = send(
        &mut stage,
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::none(),
        }),
    );
    let down = send(
        &mut stage,
        PlatformInput::MouseDown(MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            modifiers: Modifiers::none(),
            first_mouse: false,
        }),
    );
    let gap = |f: &Frame, x: f32| {
        f.at(x, mid)
            .iter()
            .zip(outside)
            .map(|(a, b)| a.abs_diff(b) as u32)
            .sum::<u32>()
    };
    for x in [left, right] {
        // The edge pixel is the frame's now.
        assert!(
            gap(&down, x) * 2 < gap(&over, x),
            "at {x}: {} of {}",
            gap(&down, x),
            gap(&over, x)
        );
    }
    assert_eq!(down.at(left + 3., mid), over.at(left + 3., mid));
    // Nothing else moved.
    assert_eq!(stage.bounds("composer-send").center(), b.center());
}
