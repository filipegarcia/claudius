//! The session header's rename pencil as it is drawn (U21p2), read back
//! pixel by pixel from gpui's headless Metal renderer (no window on
//! screen), over the bundled fixture: `RecapBanner`'s pencil is
//! `opacity-0 group-hover:opacity-100 focus:opacity-100` while the session
//! has a title, and `opacity-70 focus:opacity-100` while it has none
//! (RecapBanner.tsx:256-261). session-rename-shortcut :50-55 checks the
//! chip's reveal the same way; `chat_surface_banners.rs` reads the chip's
//! painted box and whether each button is drawn, this file the pencil's
//! 70 %. Skipped without Metal. macOS only.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::state::ChatState;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers,
    MouseMoveEvent, Pixels, PlatformInput, Point, WindowBounds, WindowOptions, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use serde_json::{Value, json};

const W1: &str = "wks_3f2a9c81d0e4";
const SSE: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
const SIZE: (f32, f32) = (1280., 800.);

fn metal() -> bool {
    match MetalHeadlessRenderer::new() {
        Ok(_) => true,
        Err(e) => {
            eprintln!("no Metal renderer ({e}): skipped");
            false
        }
    }
}

/// The fixture's sessions, the bound one's `sessionTitle` set by the test.
struct Titled {
    inner: Arc<FixtureTranscripts>,
    title: Mutex<Value>,
}

impl TranscriptSource for Titled {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let title = self.title.lock().unwrap().clone();
        self.inner.read(session_id, &mut |base| {
            let mut s = base.clone();
            s.session_title = title.clone();
            f(&s);
        })
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    src: Arc<Titled>,
}

/// One frame: RGBA, row by row.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The pixel at a device position.
    fn device(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    /// The pixel at a window position (the middle of that window pixel).
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let p = |v: f32| ((v + 0.5) * self.scale) as usize;
        self.device(p(x), p(y))
    }
}

/// What the pencil draws: the row's surface just left of it, and the
/// device pixels of its 12 px icon (inside the button's 2 px padding).
struct Glyph {
    surface: [u8; 3],
    pixels: Vec<[u8; 3]>,
}

impl Glyph {
    /// How far the icon's pixels are from the surface, summed: 0 when
    /// nothing is drawn.
    fn ink(&self) -> u32 {
        self.pixels
            .iter()
            .map(|p| off(*p, self.surface) as u32)
            .sum()
    }

    /// The largest gap, over the icon's pixels, between what is drawn and
    /// `full`'s pixels laid over this surface at `alpha` (`opacity` on
    /// the icon, as the renderer blends it).
    fn off_from(&self, full: &Glyph, alpha: f32) -> u8 {
        assert_eq!(self.surface, full.surface, "the same row surface");
        self.pixels
            .iter()
            .zip(&full.pixels)
            .map(|(got, f)| {
                let want: [u8; 3] = std::array::from_fn(|i| {
                    let s = self.surface[i] as f32;
                    (s + alpha * (f[i] as f32 - s)).round() as u8
                });
                off(*got, want)
            })
            .max()
            .unwrap_or(0)
    }
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

impl Stage {
    fn new() -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            claudius_app::init(ThemeName::Dark, cx);
            cx.set_reduce_motion(true);
        });
        probe::enable();
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let src = Arc::new(Titled {
            inner: FixtureTranscripts::builtin(),
            title: Mutex::new(Value::Null),
        });
        let transcripts: Arc<dyn TranscriptSource> = src.clone();
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx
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
                    |window, cx| {
                        cx.new(|cx| {
                            Shell::with_transcripts(
                                data,
                                transcripts,
                                Appearance::Fixed(ThemeName::Dark),
                                window,
                                cx,
                            )
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage {
            cx,
            handle,
            shell,
            src,
        };
        stage.draw();
        let shell = stage.shell.clone();
        stage.cx.update(|cx| {
            shell.update(cx, |s, cx| {
                s.navigate(
                    Route::Workspace {
                        id: W1.into(),
                        page: WorkspacePage::Chat {
                            session: Some(SSE.into()),
                        },
                    },
                    cx,
                )
            })
        });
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

    fn title(&mut self, title: Value) {
        *self.src.title.lock().unwrap() = title;
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.update(cx, |_, cx| cx.notify()));
        self.draw();
    }

    fn pointer(&mut self, position: Point<Pixels>) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })
            .expect("the window");
        self.draw();
    }

    fn away(&mut self) {
        self.pointer(point(px(SIZE.0 - 40.), px(SIZE.1 / 2.)));
    }

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .and_then(|s| s.bounds)
            .unwrap_or_else(|| panic!("{id} isn't drawn"))
    }

    fn hover_title(&mut self) {
        let b = self.bounds("recap-banner-button");
        self.pointer(point(b.left() + px(20.), b.center().y));
    }

    fn blur(&mut self) {
        self.cx
            .update_window(self.handle, |_, window, cx| window.blur(cx))
            .expect("the window");
        self.draw();
    }

    fn focus_within(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx
            .update_window(self.handle, |_, window, cx| {
                shell.read(cx).recap_focus_within(window)
            })
            .expect("the window")
    }

    /// `focus_next` (Tab) until the keyboard is in the row (on its title),
    /// then once more: the pencil.
    fn focus_pencil(&mut self) {
        let next = |s: &mut Stage| {
            s.cx.update_window(s.handle, |_, window, cx| window.focus_next(cx))
                .expect("the window");
            s.draw();
        };
        for _ in 0..200 {
            if self.focus_within() {
                next(self);
                assert!(self.focus_within(), "the pencil is the row's next stop");
                return;
            }
            next(self);
        }
        panic!("Tab never reached the RecapBanner row");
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

    fn pencil(&mut self) -> Glyph {
        let b = self.bounds("recap-rename-button");
        assert_eq!(
            b.size,
            size(px(16.), px(16.)),
            "`rounded p-0.5` round a 12 px icon"
        );
        let f = self.frame();
        let (x0, y0) = (f32::from(b.left()), f32::from(b.top()));
        let surface = f.at(x0 - 3., y0 + 8.);
        let dev = |v: f32| (v * f.scale).round() as usize;
        let mut pixels = Vec::new();
        for y in dev(y0 + 2.)..dev(y0 + 14.) {
            for x in dev(x0 + 2.)..dev(x0 + 14.) {
                pixels.push(f.device(x, y));
            }
        }
        Glyph { surface, pixels }
    }
}

#[test]
fn the_pencil_hides_until_the_row_is_hovered_and_shows_at_70_percent_without_a_title() {
    if !metal() {
        return;
    }
    let mut s = Stage::new();

    // A title: hidden at rest, drawn whole on the row's hover.
    s.title(json!("Refactor auth flow"));
    s.away();
    let rest = s.pencil();
    s.hover_title();
    let full = s.pencil();
    assert!(
        full.ink() > 2_000,
        "the hovered row's pencil: {}",
        full.ink()
    );
    assert!(rest.off_from(&full, 0.) <= 3, "nothing drawn at rest");
    assert_eq!(rest.ink(), 0, "nothing drawn at rest");

    // Its own focus, the pointer away: drawn whole.
    s.away();
    s.focus_pencil();
    let focused = s.pencil();
    assert!(focused.off_from(&full, 1.) <= 3, "the focused pencil");

    // No title: 70 % at rest and on the row's hover (no reveal there).
    s.blur();
    s.title(Value::Null);
    s.away();
    let placeholder = s.pencil();
    assert!(
        placeholder.off_from(&full, 0.7) <= 3,
        "70 %: {} off",
        placeholder.off_from(&full, 0.7)
    );
    assert!(placeholder.off_from(&full, 1.) > 3, "not drawn whole");
    s.hover_title();
    assert!(s.pencil().off_from(&full, 0.7) <= 3, "still 70 % on hover");
    // Focused: whole.
    s.away();
    s.focus_pencil();
    assert!(
        s.pencil().off_from(&full, 1.) <= 3,
        "the focused placeholder pencil"
    );
}
