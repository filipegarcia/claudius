//! The session header's rename pencil as it is drawn (U21p2), read back
//! pixel by pixel from gpui's headless Metal renderer (no window on
//! screen), over the bundled fixture: `RecapBanner`'s pencil is
//! `opacity-0 group-hover:opacity-100 focus:opacity-100` while the session
//! has a title, and `opacity-70 focus:opacity-100` while it has none
//! (RecapBanner.tsx:256-261). session-rename-shortcut :50-55 checks the
//! chip's reveal the same way; `chat_surface_banners.rs` reads the chip's
//! painted box and whether each button is drawn, this file the pencil's
//! 70 %. And the goal row under it (T07b2a1): drawn on the header's one
//! panel, the achieved goal struck through in `decoration-emerald-400/40`.
//! Skipped without Metal. macOS only.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::state::{ChatState, GoalState};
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
            // GF817: CI can ask for the pixels.
            let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
            assert!(!required, "no Metal renderer: {e}");
            eprintln!("no Metal renderer ({e}): skipped");
            false
        }
    }
}

/// The fixture's sessions, the bound one's `sessionTitle` (and goal) set
/// by the test.
struct Titled {
    inner: Arc<FixtureTranscripts>,
    title: Mutex<Value>,
    goal: Option<GoalState>,
}

impl TranscriptSource for Titled {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let title = self.title.lock().unwrap().clone();
        self.inner.read(session_id, &mut |base| {
            let mut s = base.clone();
            s.session_title = title.clone();
            if self.goal.is_some() {
                s.goal = self.goal.clone();
            }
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
        Stage::open(None)
    }

    /// With `goal` on every session, and the fixture's rail target (which
    /// mounts the session header's goal row) when there is one.
    fn open(goal: Option<GoalState>) -> Stage {
        let rail = goal.is_some();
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
        let fixture = FixtureShellData::builtin();
        // The rail and the goal row mount once the status line does.
        let status = FixtureShellStatus::new(fixture.clone());
        let data: Arc<dyn ShellData> = Arc::new(fixture);
        let src = Arc::new(Titled {
            inner: FixtureTranscripts::builtin(),
            title: Mutex::new(Value::Null),
            goal,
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
                            let mut shell = Shell::with_transcripts(
                                data,
                                transcripts,
                                Appearance::Fixed(ThemeName::Dark),
                                window,
                                cx,
                            );
                            if rail {
                                shell.set_status_target(status, cx);
                                shell.set_fixture_rail(cx);
                            }
                            shell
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

/// T07b2a1: the session header is one panel (ChatSurface.tsx:3390,
/// `border-b border-[var(--border)] bg-[var(--panel-2)]/40`) and the
/// embedded goal row draws no frame of its own: down the header, left of
/// the rows' content, one surface from the title row past the goal row's
/// buttons (and its `pb-2`), then the header's border, one pixel. And the
/// achieved goal's `line-through decoration-emerald-400/40`
/// (GoalBanner.tsx:233): the strike gpui paints over the goal's line is
/// emerald-400 at 40 %, and so are its pixels where it crosses no glyph,
/// over that surface.
#[test]
fn the_goal_row_draws_on_the_header_s_one_panel_struck_through_in_emerald() {
    if !metal() {
        return;
    }
    let mut s = Stage::open(Some(GoalState {
        text: json!("Ship the session header's goal row"),
        achieved: true,
        summary: json!("One panel, one border."),
        set_at: json!(1.0),
        achieved_at: json!(2.0),
        ended_by: Some(claudius_core::sessions_db::GoalEndedBy::Achieved),
    }));
    s.away();
    let title = s.bounds("recap-banner-button");
    let edit = s.bounds("goal-banner-edit");
    let transcript = s.bounds("transcript");
    // The goal's line: the row's first 16 px, level with its buttons' top.
    let line = (edit.top(), edit.top() + px(16.));
    let strikes =
        s.cx.update_window(s.handle, |_, window, _| {
            let scale = window.scale_factor();
            window
                .painted_underlines()
                .into_iter()
                .filter(|u| {
                    let y = u.bounds.origin.y.as_f32() / scale;
                    y > f32::from(line.0) && y < f32::from(line.1)
                })
                .map(|u| (u.bounds, u.color))
                .collect::<Vec<_>>()
        })
        .expect("the window");
    let f = s.frame();

    // Down the header, 4 px in, to the transcript: runs of one colour.
    let x = f32::from(transcript.left()) + 4.;
    let top = f32::from(title.center().y) as i32;
    let mut runs: Vec<([u8; 3], i32)> = Vec::new();
    for y in top..f32::from(transcript.top()) as i32 + 2 {
        let p = f.at(x, y as f32);
        match runs.last_mut() {
            Some((c, n)) if off(*c, p) <= 1 => *n += 1,
            _ => runs.push((p, 1)),
        }
    }
    assert!(
        runs.len() >= 3,
        "the header, its border, what's under: {runs:?}"
    );
    let (panel, border) = (runs[0].0, runs[1].0);
    assert!(
        top + runs[0].1 > f32::from(edit.bottom()) as i32 + 8,
        "one surface under both rows: {runs:?} (the goal row's buttons end at {:?})",
        edit.bottom()
    );
    assert_eq!(runs[1].1, 1, "then one border: {runs:?}");
    assert!(off(border, panel) > 10, "the border shows: {runs:?}");

    // emerald-400 (Tailwind v4's `oklch(76.5% 0.177 163.223)`, clipped
    // to sRGB) at 40 %.
    let e = claudius_theme::tailwind::color("emerald-400").expect("a Tailwind step");
    let e = [e.r, e.g, e.b].map(|v| v.clamp(0., 1.));
    let emerald = e.map(|v| v * 255.);
    let [(bounds, color)] = strikes[..] else {
        panic!("one strike over the goal's line: {strikes:?}");
    };
    let rgba = gpui::Rgba::from(color);
    assert!(
        [rgba.r - e[0], rgba.g - e[1], rgba.b - e[2], rgba.a - 0.4]
            .iter()
            .all(|d| d.abs() < 0.01),
        "the strike is {rgba:?}, not emerald-400/40 ({e:?})"
    );
    // Its pixels: the colour drawn most along it (between glyphs only
    // the strike is), emerald-400/40 over the goal row's surface.
    let (x0, x1) = (
        bounds.origin.x.as_f32() as usize,
        (bounds.origin.x + bounds.size.width).as_f32() as usize,
    );
    let y = bounds.origin.y.as_f32() as usize;
    let surface = f.device(x0.saturating_sub(6), y);
    assert_eq!(surface, panel, "the goal row's surface is the header's");
    let mut counts = std::collections::HashMap::<[u8; 3], usize>::new();
    for x in x0..x1 {
        *counts.entry(f.device(x, y)).or_default() += 1;
    }
    let (strike, n) = counts.into_iter().max_by_key(|(_, n)| *n).unwrap();
    assert!(n * 3 > x1 - x0, "{n} of {} pixels", x1 - x0);
    let want: [u8; 3] = std::array::from_fn(|i| {
        (surface[i] as f32 + 0.4 * (emerald[i] - surface[i] as f32)).round() as u8
    });
    assert!(
        off(strike, want) <= 3,
        "the strike draws {strike:?}; emerald-400/40 over {surface:?} is {want:?}"
    );
}
