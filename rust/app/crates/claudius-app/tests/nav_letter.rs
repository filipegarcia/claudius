//! The nav rail's letter while Claude works (`AnimatedGlyph`,
//! SideNav.tsx:122-160), by what it costs: the glyph pictures it adds to
//! GPUI's cache, which never lets one go, and the window's draws (GF947).
//! Nothing here forces a draw: the clock moves, the frames the window asked
//! for are given, and what follows is counted.
//! macOS (CoreText).

#![cfg(target_os = "macos")]

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_app::data::{ActiveSessionState, LiveStatus, ShellChange, ShellData};
use claudius_app::fixture::FixtureShellData;
use claudius_app::motion::{GLYPH_STEP, OLD_ITALIC};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Context, DevicePixels, Entity, Font, FontId, FontMetrics, FontRun,
    GlyphId, Hsla, IntoElement, LineLayout, MissingGlyphSink, ParentElement as _, Pixels,
    PlatformTextSystem, Render, RenderGlyphParams, Result, Size, Styled as _, TestAppContext,
    TestDispatcher, TextRenderingMode, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

/// CoreText, noting each picture made of an Old Italic letter.
struct Counting {
    inner: AppleTextSystem,
    letters: Mutex<Vec<(FontId, GlyphId)>>,
    pictures: Mutex<Vec<(GlyphId, Pixels)>>,
}

impl Counting {
    fn pictures(&self) -> Vec<(GlyphId, Pixels)> {
        self.pictures.lock().unwrap().clone()
    }
}

impl PlatformTextSystem for Counting {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.inner.add_fonts(fonts)
    }
    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.inner.set_missing_glyph_sink(sink)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.inner.all_font_names()
    }
    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        self.inner.font_id(descriptor)
    }
    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.inner.prewarm_fonts(font_ids)
    }
    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.inner.font_metrics(font_id)
    }
    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        self.inner.typographic_bounds(font_id, glyph_id)
    }
    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        self.inner.advance(font_id, glyph_id)
    }
    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.inner.glyph_for_char(font_id, ch)
    }
    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.inner.glyph_raster_bounds(params)
    }
    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        let letter = (params.font_id, params.glyph_id);
        if self.letters.lock().unwrap().contains(&letter) {
            let picture = (params.glyph_id, params.font_size);
            self.pictures.lock().unwrap().push(picture);
        }
        self.inner.rasterize_glyph(params, raster_bounds)
    }
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let line = self.inner.layout_line(text, font_size, runs);
        if OLD_ITALIC.contains(&text) {
            let mut letters = self.letters.lock().unwrap();
            for run in &line.runs {
                for glyph in &run.glyphs {
                    let letter = (run.font_id, glyph.id);
                    if !letters.contains(&letter) {
                        letters.push(letter);
                    }
                }
            }
        }
        line
    }
    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.inner.recommended_rendering_mode(font_id, font_size)
    }
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.inner.glyph_dilation_for_color(color)
    }
}

/// The window's root: it renders once per draw of the window.
struct Host {
    shell: Entity<Shell>,
    draws: Rc<Cell<usize>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.draws.set(self.draws.get() + 1);
        div().size_full().child(self.shell.clone())
    }
}

struct Ui<'a> {
    cx: &'a mut VisualTestContext,
    data: Arc<FixtureShellData>,
    shell: Entity<Shell>,
    text: Arc<Counting>,
    draws: Rc<Cell<usize>>,
}

fn app() -> (Arc<Counting>, TestAppContext) {
    let text = Arc::new(Counting {
        inner: AppleTextSystem::new(),
        letters: Mutex::default(),
        pictures: Mutex::default(),
    });
    let cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text.clone());
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    (text, cx)
}

/// The shell over the fixture, no tab's dot pulsing.
fn open(text: Arc<Counting>, app: &mut TestAppContext) -> Ui<'_> {
    let data = Arc::new(FixtureShellData::builtin());
    let draws = Rc::new(Cell::new(0));
    let (of, count) = (data.clone() as Arc<dyn ShellData>, draws.clone());
    let (host, cx) = app.add_window_view(|window, cx| Host {
        shell: cx.new(|cx| Shell::new(of, Appearance::Fixed(ThemeName::Dark), window, cx)),
        draws: count,
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.run_until_parked();
    let shell = cx.read(|cx| host.read(cx).shell.clone());
    let mut ui = Ui {
        cx,
        data,
        shell,
        text,
        draws,
    };
    ui.change(|f| {
        for s in &mut f.sessions {
            s.status = Some(LiveStatus::Idle);
        }
    });
    ui.run(Duration::from_secs(1), &[8]);
    ui
}

impl Ui<'_> {
    fn change(&mut self, f: impl FnOnce(&mut claudius_app::fixture::Fixture)) {
        let workspace_id = W1.into();
        self.data.change(ShellChange::Sessions { workspace_id }, f);
        self.cx.run_until_parked();
    }

    /// The bound session starts or ends a turn.
    fn work(&mut self, pending: bool) {
        self.change(|f| {
            f.active_session.insert(
                W1.into(),
                ActiveSessionState {
                    ready: true,
                    pending,
                    has_error: false,
                    needs_input: false,
                },
            );
        });
    }

    /// `time` passes on a display whose frames come `every` so many
    /// milliseconds, in turn. A frame only reaches a window that asked.
    fn run(&mut self, time: Duration, every: &[u64]) {
        let mut left = time;
        for ms in every.iter().cycle() {
            if left.is_zero() {
                return;
            }
            let step = Duration::from_millis(*ms).min(left);
            left -= step;
            self.cx.executor().advance_clock(step);
            self.cx.run_until_parked();
            self.cx.update(|window, cx| window.simulate_next_frame(cx));
            self.cx.run_until_parked();
        }
    }

    fn letter(&self) -> (usize, bool) {
        self.cx.read(|cx| self.shell.read(cx).glyph())
    }
}

#[test]
fn a_second_pass_through_the_letters_makes_no_picture() {
    let (text, mut app) = app();
    let mut ui = open(text, &mut app);
    let pass = GLYPH_STEP * OLD_ITALIC.len() as u32;
    ui.work(true);
    let first = ui.letter();
    assert!(first.1);
    ui.run(pass, &[8]);
    assert_eq!(ui.letter(), first, "through all of them");
    let made = ui.text.pictures();
    for letter in ui.text.letters.lock().unwrap().iter() {
        let sizes = made.iter().filter(|(g, _)| *g == letter.1).count();
        assert!(sizes > 1, "each letter grows as it fades in: {letter:?}");
    }
    assert_eq!(ui.text.letters.lock().unwrap().len(), OLD_ITALIC.len());
    // Again, on displays that are slower, faster and uneven.
    for every in [&[5, 11, 17, 7, 23][..], &[16], &[33, 9]] {
        ui.run(pass, every);
        let now = ui.text.pictures();
        assert_eq!(now.len(), made.len(), "{every:?}: {:?}", &now[made.len()..]);
    }
    // Nor does the letter at rest have a size of its own.
    ui.work(false);
    ui.run(Duration::from_secs(1), &[8]);
    assert_eq!(ui.text.pictures().len(), made.len());
}

#[test]
fn a_letter_takes_five_draws() {
    let (text, mut app) = app();
    let mut ui = open(text, &mut app);
    let count = |ui: &mut Ui, steps: u32| {
        let before = ui.draws.get();
        ui.run(GLYPH_STEP * steps, &[8]);
        ui.draws.get() - before
    };
    let still = count(&mut ui, 10);
    ui.work(true);
    ui.run(GLYPH_STEP / 2, &[8]);
    let drawn = count(&mut ui, 10);
    // The bound session's tab has a pulsing dot meanwhile, which draws
    // nothing (GF836). (Its place in the strip is the fixture's.)
    let pulsing = |ui: &mut Ui| {
        ["tab-dot-0-pulse", "tab-dot-1-pulse", "tab-dot-2-pulse"]
            .into_iter()
            .chain(["tab-dot-3-pulse", "tab-dot-4-pulse", "tab-dot-5-pulse"])
            .filter(|s| ui.cx.debug_bounds(s).is_some())
            .count()
    };
    assert_eq!(pulsing(&mut ui), 1);
    // A letter: the step itself, then four for its fade.
    assert_eq!(still, 0);
    assert!(drawn <= 50, "{drawn} draws");
}

/// GF836: a pulsing dot changes the finished picture and draws nothing, so
/// what is left of a turn's draws is the letter's. Each dot used to draw the
/// whole window 30 times a second on a timer of its own.
#[test]
fn pulsing_dots_draw_nothing() {
    let (text, mut app) = app();
    let mut ui = open(text, &mut app);
    let dots = |ui: &mut Ui| {
        ["tab-dot-0-pulse", "tab-dot-1-pulse", "tab-dot-2-pulse"]
            .into_iter()
            .chain(["tab-dot-3-pulse", "tab-dot-4-pulse", "tab-dot-5-pulse"])
            .filter(|s| ui.cx.debug_bounds(s).is_some())
            .count()
    };
    let count = |ui: &mut Ui, seconds: u64| {
        ui.run(Duration::from_millis(500), &[8]);
        let before = ui.draws.get();
        ui.run(Duration::from_secs(seconds), &[8]);
        ui.draws.get() - before
    };
    // Tabs that wait for an answer, no turn of the page's own.
    ui.change(|f| {
        for s in &mut f.sessions {
            s.status = Some(LiveStatus::NeedsInput);
        }
    });
    assert!(dots(&mut ui) >= 3, "{} dots", dots(&mut ui));
    let waiting = count(&mut ui, 10);
    // And with a turn: the letter's steps and their fades.
    ui.work(true);
    let working = count(&mut ui, 10);
    assert!(
        waiting == 0 && working <= 150,
        "in 10 s {waiting} draws while waiting, {working} during a turn"
    );
}
