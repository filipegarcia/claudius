//! U21c2t: where the plan editor's and the feedback boxes' text goes, against
//! headless Chromium (`rust/scripts/plan-editor-clip.test.mjs`, its fourth
//! test): the plan editor at its 1280 x 800 place (PlanOverlay.tsx:142, 1022
//! x 440) and the plan card's and the permission card's feedback boxes
//! (U43a1), filled with long text and scrolled.
//!
//! Chromium: the editor's rows are 19.5 px apart (`leading-relaxed`); its
//! text is 16 px in (`px-4 py-4`) and scrolls through that padding to the
//! box's edges, where the box clips it, so the scroll range is the rows and
//! both paddings less the box (762 px for sixty rows); the scrollbar is
//! macOS's overlay bar at the box's right edge and takes no width, so the
//! text wraps at the box less its padding (990 px: 137 `M`s of 7.2 px). The
//! feedback boxes do the same inside their 1 px border with `p-2`: 16 px
//! rows, the text scrolling to the border (288 px for twenty rows), wrapping
//! 18 px inside the box (93, 55 and 39 `M`s in the 982, 586 and 426 px
//! boxes).
//!
//! Natively the editor's rows were 20 px apart (GPUI rounds a line height to
//! a whole pixel), and both kinds of box padded the text partly outside the
//! input (the editor 4 / 6 px of the 16, the feedback boxes 0 / 6 of the 8):
//! the input clipped its text, and drew its scrollbar, that far inside the
//! box, laid out no rows in its own padding, and wrapped 10 px short of its
//! text area (gpui-base's `RIGHT_MARGIN`).
//!
//! macOS (the CoreText text system; the pixels through the headless Metal
//! renderer, skipped without one).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::icons::IconAssets;
use claudius_gpui_theme::{ThemeName, fonts};
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
    ParentElement as _, Pixels, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use gpui_kit::base::ScrollbarHandle as _;
use gpui_kit::base::input::EditorScrollbarContext;
use gpui_kit::component::input::TextareaState;
use serde_json::{Value, json};

/// The editor's text: sixty rows of capitals (Chromium's).
const EDIT_LINES: usize = 60;
const EDIT_ROW: usize = 24;
fn edit_text() -> String {
    vec!["M".repeat(EDIT_ROW); EDIT_LINES].join("\n")
}

/// A feedback box's text: twenty short rows.
const FEEDBACK_LINES: usize = 20;
const FEEDBACK_ROW: usize = 12;
fn feedback_text() -> String {
    vec!["M".repeat(FEEDBACK_ROW); FEEDBACK_LINES].join("\n")
}

/// The editor: its padding and rows.
const EDIT_INSET: f32 = 16.;
const EDIT_LINE: f32 = 19.5;
/// A feedback box: its border, padding and rows.
const BORDER: f32 = 1.;
const PAD: f32 = 8.;
const FEEDBACK_LINE: f32 = 16.;

struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // The app's root sets the page's Geist (claudius-app's `ui.rs`).
        div()
            .size_full()
            .relative()
            .font_family(fonts::SANS)
            .child(self.prompts.overlays.clone())
    }
}

/// Which box.
#[derive(Clone, Copy, Debug)]
enum Field {
    Editor,
    PlanFeedback,
    DenyFeedback,
}

impl Field {
    fn target(self) -> Arc<dyn PromptTarget> {
        // `disableAutoMode: true`: the plan note on one line, as in
        // Chromium's page (the boxes are measured from their own edges).
        let t = FixturePrompts::with("s1", true, None);
        t.update(|s| s.permission_mode = Some(json!("plan")));
        let event: Value = match self {
            Field::Editor | Field::PlanFeedback => samples::plan("plan-1"),
            Field::DenyFeedback => samples::permission_bash("p1"),
        };
        t.event(event);
        t
    }

    fn selector(self) -> &'static str {
        match self {
            Field::Editor => "plan-overlay-editor",
            Field::PlanFeedback => "plan-feedback",
            Field::DenyFeedback => "permission-deny-feedback",
        }
    }

    /// Shows the box: "Edit" opens the editor, "Deny…" the deny panel.
    fn show(self, host: &Entity<Host>, window: &mut Window, cx: &mut gpui::App) {
        let overlays = host.read(cx).prompts.overlays.read(cx);
        match self {
            Field::Editor => {
                let plan = overlays.plan().cloned().expect("the plan");
                plan.update(cx, |v, cx| v.edit(window, cx));
            }
            Field::PlanFeedback => {}
            Field::DenyFeedback => {
                let card = overlays.permission().cloned().expect("the card");
                card.update(cx, |v, cx| v.toggle_deny(window, cx));
            }
        }
    }

    fn input(self, host: &Entity<Host>, cx: &gpui::App) -> Entity<TextareaState> {
        let overlays = host.read(cx).prompts.overlays.read(cx);
        match self {
            Field::Editor => overlays.plan().expect("the plan").read(cx).editor(),
            Field::PlanFeedback => overlays.plan().expect("the plan").read(cx).feedback_input(),
            Field::DenyFeedback => overlays
                .permission()
                .expect("the card")
                .read(cx)
                .feedback_input(),
        }
        .expect("the box's input")
    }

    /// The text's inset from the box's outer edges, the row pitch and the
    /// box's border.
    fn metrics(self) -> (f32, f32, f32) {
        match self {
            Field::Editor => (EDIT_INSET, EDIT_LINE, 0.),
            _ => (BORDER + PAD, FEEDBACK_LINE, BORDER),
        }
    }

    fn text(self) -> (String, usize, usize) {
        match self {
            Field::Editor => (edit_text(), EDIT_LINES, EDIT_ROW),
            _ => (feedback_text(), FEEDBACK_LINES, FEEDBACK_ROW),
        }
    }
}

// ---- layout (CoreText) ------------------------------------------------------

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
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// `field` shown in a `w` x `h` window, its input reporting where its
/// scrollbar's viewport is drawn.
struct Open<'a> {
    cx: &'a mut VisualTestContext,
    input: Entity<TextareaState>,
    scrollbar: Rc<Cell<Option<Bounds<Pixels>>>>,
    field: Field,
}

fn open(app: &mut TestAppContext, field: Field, (w, h): (f32, f32)) -> Open<'_> {
    let target = field.target();
    let (host, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Light, cx),
    });
    cx.simulate_resize(size(px(w), px(h)));
    settle(cx);
    cx.update(|window, cx| field.show(&host, window, cx));
    settle(cx);
    let input = cx.read(|cx| field.input(&host, cx));
    let scrollbar = Rc::new(Cell::new(None));
    let seen = scrollbar.clone();
    cx.update(|_, cx| {
        input.update(cx, |s, _| {
            s.set_scrollbar_renderer(Some(Rc::new(
                move |bar: EditorScrollbarContext, _: &mut Window, _: &mut gpui::App| {
                    seen.set(Some(bar.viewport_bounds()));
                    div().into_any_element()
                },
            )));
        });
    });
    Open {
        cx,
        input,
        scrollbar,
        field,
    }
}

impl Open<'_> {
    fn set_value(&mut self, text: &str) {
        let input = self.input.clone();
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            input.update(cx, |s, cx| s.set_value(text, window, cx));
        });
        settle(self.cx);
    }

    fn scroll_to(&mut self, y: f32) {
        let input = self.input.clone();
        self.cx.update(|_, cx| {
            input.update(cx, |s, cx| s.set_scroll_offset(point(px(0.), px(-y)), cx));
        });
        settle(self.cx);
    }

    fn box_(&mut self) -> Bounds<Pixels> {
        let selector = self.field.selector();
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    }

    /// The character at `offset`'s box, when its row is laid out.
    fn char_at(&mut self, offset: usize) -> Option<Bounds<Pixels>> {
        let input = self.input.clone();
        self.cx
            .read(|cx| input.read(cx).range_to_bounds(&(offset..offset + 1)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&TextareaState) -> R) -> R {
        let input = self.input.clone();
        self.cx.read(|cx| f(input.read(cx)))
    }
}

/// Each box at the window Chromium measured it in, its width there, and how
/// many `M`s fit on one of its rows.
const FIELDS: &[(Field, (f32, f32), f32, usize)] = &[
    (Field::Editor, (1280., 800.), 1022., 137),
    // The plan card with the short sample plan: its body doesn't scroll.
    (Field::PlanFeedback, (1280., 800.), 990., 94),
    (Field::DenyFeedback, (1280., 800.), 586., 55),
    (Field::DenyFeedback, (500., 700.), 426., 39),
];

/// The rows: the editor's 19.5 px apart (Chromium's `leading-relaxed`;
/// natively they were 20), the feedback boxes' 16, from the text's inset.
#[test]
fn the_rows_are_chromium_s() {
    for &(field, window, width, _) in FIELDS {
        let mut app = app();
        let mut o = open(&mut app, field, window);
        let (text, _, row) = field.text();
        o.set_value(&text);
        let (inset, line, _) = field.metrics();
        let at = format!("{field:?} {window:?}");
        assert_eq!(o.read(|s| s.line_height()), Some(px(line)), "{at}");
        assert_eq!(o.box_().size.width, px(width), "{at}");
        let top = o.box_().top();
        for r in 0..3 {
            let c = o.char_at(r * (row + 1)).expect("a row at the top");
            assert_eq!(c.top() - top, px(inset + line * r as f32), "{at}: row {r}");
        }
    }
}

/// The text wraps at the box less its padding, as the textarea: the most
/// `M`s Chromium fits on a row stay on it, one more starts the next row.
/// (Natively the input kept gpui-base's 10 px `RIGHT_MARGIN` clear, one `M`
/// fewer.)
#[test]
fn the_text_wraps_at_the_box_less_its_padding() {
    for &(field, window, _, fits) in FIELDS {
        let mut app = app();
        let mut o = open(&mut app, field, window);
        let (_, line, _) = field.metrics();
        let at = format!("{field:?} {window:?}: {fits} Ms");
        o.set_value(&"M".repeat(fits));
        let first = o.char_at(0).expect("the first M");
        let last = o.char_at(fits - 1).expect("the last M");
        assert_eq!(last.top(), first.top(), "{at} on one row");
        o.set_value(&"M".repeat(fits + 1));
        let next = o.char_at(fits).expect("the next M");
        assert_eq!(next.top(), first.top() + px(line), "{at}, one more wraps");
        assert_eq!(next.left(), first.left(), "{at}, one more wraps");
    }
}

/// Scrolled, the text runs to the box's edges (the border's inside): the
/// scroll range is the rows and both paddings less the box, the bottom
/// padding shows under the last row at the end, a row in the top padding
/// is laid out (so painted) while it shows there, and the scrollbar's
/// viewport runs to the box's top, bottom and right edges, so its bar runs
/// down the box's right edge.
#[test]
fn the_text_scrolls_to_the_box_s_edges() {
    for &(field, window, ..) in FIELDS {
        let mut app = app();
        let mut o = open(&mut app, field, window);
        let (text, lines, row) = field.text();
        o.set_value(&text);
        let (inset, line, border) = field.metrics();
        let b = o.box_();
        let at = format!("{field:?} {window:?}");
        let height = f32::from(b.size.height) - 2. * border;
        // Chromium: 762 px for the editor's sixty rows, 288 for a box's
        // twenty.
        let range = lines as f32 * line + 2. * (inset - border) - height;
        assert_eq!(
            range,
            match field {
                Field::Editor => 762.,
                _ => 288.,
            },
            "{at}"
        );
        o.scroll_to(100_000.);
        assert_eq!(o.read(|s| s.scroll_offset().y), px(-range), "{at}");
        let last = o.char_at(text.len() - 1).expect("the last row");
        assert_eq!(b.bottom() - last.bottom(), px(inset), "{at}: the end");

        // A row in the top padding: scrolled 4 px past five rows, row 4
        // ends inside the padding, above the rows the input's own height
        // shows.
        let y = 5. * line + 4.;
        o.scroll_to(y);
        let shown = o.read(|s| s.visible_row_range()).expect("laid out");
        assert!(shown.start <= 4, "{at}: rows {shown:?} at {y}");
        let r4 = o.char_at(4 * (row + 1)).expect("row 4 is laid out");
        let r4_top = f32::from(r4.top() - b.top());
        assert_eq!(r4_top, inset + 4. * line - y, "{at}: row 4");
        assert!(r4_top + line > border && r4_top + line <= inset, "{at}");

        let bar = o.scrollbar.get().expect("the scrollbar is drawn");
        let edges = |b: Bounds<Pixels>| [b.top(), b.right(), b.bottom()];
        let border = px(border);
        assert_eq!(
            edges(bar),
            [b.top() + border, b.right() - border, b.bottom() - border],
            "{at}: the scrollbar's viewport {bar:?}"
        );
    }
}

// ---- pixels (headless Metal) -------------------------------------------------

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
    host: Entity<Host>,
    field: Field,
    window: (f32, f32),
}

impl Stage {
    /// `field` in the light palette, holding its long text, without the
    /// focus (no caret).
    fn new(field: Field, window: (f32, f32)) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Light, cx);
        });
        let target = field.target();
        let (handle, host) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(window.0), px(window.1)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_, cx| {
                        cx.new(|cx| Host {
                            prompts: ChatPrompts::new(target, ThemeName::Light, cx),
                        })
                    },
                )
            })
            .expect("the window");
        let mut s = Stage {
            cx,
            handle,
            host,
            field,
            window,
        };
        s.draw();
        let host = s.host.clone();
        let (text, ..) = field.text();
        s.cx.update_window(s.handle, |_, window, cx| {
            field.show(&host, window, cx);
        })
        .expect("the window");
        s.draw();
        s.cx.update_window(s.handle, |_, window, cx| {
            let input = field.input(&host, cx);
            input.update(cx, |s, cx| s.set_value(text, window, cx));
            window.blur(cx);
        })
        .expect("the window");
        s.draw();
        s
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

    fn scroll_to(&mut self, y: f32) {
        let (host, field) = (self.host.clone(), self.field);
        self.cx
            .update_window(self.handle, |_, _, cx| {
                let input = field.input(&host, cx);
                input.update(cx, |s, cx| s.set_scroll_offset(point(px(0.), px(-y)), cx));
            })
            .expect("the window");
        self.draw();
    }

    /// The device rows from `top` to `bottom` (window px) holding ink (a
    /// red channel under 128: the light palette's text, not its box or
    /// border colours) between window columns `x0` and `x1`, from `top`.
    fn ink_rows(&mut self, (x0, x1): (f32, f32), (top, bottom): (f32, f32)) -> (Vec<usize>, usize) {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        let scale = width as f32 / self.window.0;
        let raw = image.into_raw();
        let (x0, x1) = ((x0 * scale).round() as usize, (x1 * scale).round() as usize);
        let (y0, y1) = (
            (top * scale).round() as usize,
            (bottom * scale).round() as usize,
        );
        let rows = (y0..y1)
            .filter(|y| (x0..x1).any(|x| raw[(y * width + x) * 4] < 128))
            .map(|y| y - y0)
            .collect();
        (rows, y1 - y0)
    }
}

/// The first row of each run of rows.
fn run_starts(rows: &[usize]) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|&(i, &y)| i == 0 || rows[i - 1] + 1 != y)
        .map(|(_, &y)| y)
        .collect()
}

/// Where the layout puts `field`'s box (CoreText, as the stage).
fn box_of(field: Field, window: (f32, f32)) -> Bounds<Pixels> {
    let mut app = app();
    let mut o = open(&mut app, field, window);
    o.box_()
}

/// Read off the frames, as Chromium's 2x screenshots: the ink reaches the
/// box's edges (inside the border) at some scroll offset over every phase
/// of the row pitch (natively the input's clip kept it 6 px inside the
/// box: 12 device pixels), and the rows' ink at the top steps the
/// pitch.
#[test]
fn the_text_s_ink_reaches_the_box_s_edges() {
    if !metal() {
        return;
    }
    // Chromium's ink tops, in device pixels from the box's inner top: the
    // editor's rows step 40 and 38 (each row's text on a whole CSS pixel,
    // 39 a row), a box's 32.
    for (field, phases, from, chromium) in [
        (
            Field::Editor,
            39,
            390.,
            &[41_usize, 81, 119, 159, 197, 237][..],
        ),
        (Field::PlanFeedback, 32, 96., &[23, 55, 87][..]),
        (Field::DenyFeedback, 32, 96., &[23, 55, 87][..]),
    ] {
        let window = (1280., 800.);
        let b = box_of(field, window);
        let (inset, _, border) = field.metrics();
        // Eight characters from the text's left edge.
        let left = f32::from(b.left()) + inset;
        let cols = (left, left + 58.);
        let rows = (f32::from(b.top()) + border, f32::from(b.bottom()) - border);
        let mut s = Stage::new(field, window);
        let at = format!("{field:?}");

        let (ink, _) = s.ink_rows(cols, rows);
        let tops = run_starts(&ink);
        let tops = &tops[..chromium.len()];
        eprintln!("{at}: ink tops {tops:?}, Chromium {chromium:?}");
        let scale = s.cx.capture_screenshot(s.handle).expect("a frame").width() as f32 / window.0;
        if scale == 2. {
            for (got, want) in tops.iter().zip(chromium) {
                assert!(
                    got.abs_diff(*want) <= 1,
                    "{at}: ink tops {tops:?}, Chromium {chromium:?}"
                );
            }
        }
        // Every two rows two pitches down, at any scale.
        let pitch = field.metrics().1 * scale;
        for w in tops.windows(3) {
            assert_eq!((w[2] - w[0]) as f32, 2. * pitch, "{at}: ink tops {tops:?}");
        }

        let mut least = [usize::MAX; 2];
        for i in 0..phases {
            s.scroll_to(from + i as f32);
            let (ink, height) = s.ink_rows(cols, rows);
            let (first, last) = (ink[0], *ink.last().expect("ink"));
            least[0] = least[0].min(first);
            least[1] = least[1].min(height - 1 - last);
        }
        assert_eq!(
            least,
            [0, 0],
            "{at}: the ink's least distance from the box's top and bottom"
        );
    }
}
