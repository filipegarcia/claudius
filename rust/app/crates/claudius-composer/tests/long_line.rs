//! GP34: a key in a long line of an input measures and shapes only what is
//! near it, and the line breaks where a full wrap breaks it.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Context, DevicePixels, Entity, EntityInputHandler as _, Font, FontId,
    FontMetrics, FontRun, GlyphId, Hsla, IntoElement, LineLayout, ParentElement as _, Pixels,
    PlatformTextSystem, Render, RenderGlyphParams, Result, Size, Styled as _, TestAppContext,
    TestDispatcher, TextRenderingMode, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::input::DisplayPoint;
use gpui_kit::component::input::{Textarea, TextareaState};

/// CoreText, counting the lines it lays out.
struct Counting {
    inner: AppleTextSystem,
    lines: Arc<AtomicUsize>,
}

impl PlatformTextSystem for Counting {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.inner.add_fonts(fonts)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.inner.all_font_names()
    }
    fn font_id(&self, font: &Font) -> Result<FontId> {
        self.inner.font_id(font)
    }
    fn font_metrics(&self, id: FontId) -> FontMetrics {
        self.inner.font_metrics(id)
    }
    fn typographic_bounds(&self, id: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        self.inner.typographic_bounds(id, glyph)
    }
    fn advance(&self, id: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        self.inner.advance(id, glyph)
    }
    fn glyph_for_char(&self, id: FontId, ch: char) -> Option<GlyphId> {
        self.inner.glyph_for_char(id, ch)
    }
    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.inner.glyph_raster_bounds(params)
    }
    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.inner.rasterize_glyph(params, bounds)
    }
    fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.lines.fetch_add(1, Ordering::Relaxed);
        self.inner.layout_line(text, size, runs)
    }
    fn recommended_rendering_mode(&self, id: FontId, size: Pixels) -> TextRenderingMode {
        self.inner.recommended_rendering_mode(id, size)
    }
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.inner.glyph_dilation_for_color(color)
    }
}

/// Two inputs of one width: the one typed in, and the one that wraps each
/// text whole.
struct Host {
    typed: Entity<TextareaState>,
    whole: Entity<TextareaState>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let input = |state| {
            div()
                .w(px(300.))
                .h(px(200.))
                .child(Textarea::new(state).h_full())
        };
        div().child(input(&self.typed)).child(input(&self.whole))
    }
}

fn app(lines: &Arc<AtomicUsize>) -> TestAppContext {
    let text = Counting {
        inner: AppleTextSystem::new(),
        lines: lines.clone(),
    };
    let cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, Arc::new(text));
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

type Inputs = (Entity<TextareaState>, Entity<TextareaState>);

fn open(app: &mut TestAppContext) -> (Inputs, &mut VisualTestContext) {
    let (host, cx) = app.add_window_view(|window, cx| Host {
        typed: cx.new(|cx| TextareaState::new(window, cx)),
        whole: cx.new(|cx| TextareaState::new(window, cx)),
    });
    cx.simulate_resize(size(px(400.), px(500.)));
    draw(cx);
    let inputs = cx.read(|cx| (host.read(cx).typed.clone(), host.read(cx).whole.clone()));
    (inputs, cx)
}

fn rows(input: &Entity<TextareaState>, cx: &mut VisualTestContext) -> Vec<(usize, usize)> {
    cx.read(|cx| {
        let map = input.read(cx).display_map();
        (0..map.display_row_count())
            .map(|row| {
                let at = map.display_pos_to_buffer_pos(DisplayPoint::new(row, 0));
                (at.line, at.col)
            })
            .collect()
    })
}

#[test]
fn a_key_in_a_long_line_shapes_only_what_is_near_it() {
    let lines = Arc::new(AtomicUsize::new(0));
    let mut app = app(&lines);
    let ((input, _), cx) = open(&mut app);
    // No two rows alike: a text measured once is known.
    let text: String = (0..6_000).map(|i| format!("word{i} ")).collect();
    assert!(text.len() > 50_000);
    input.update_in(cx, |s, window, cx| s.set_value(text.clone(), window, cx));
    draw(cx);
    assert!(rows(&input, cx).len() > 1_000);

    // Elsewhere the rows after the edit may shift before they line up again.
    for (at, limit) in [(text.len(), 50), (text.len() / 2, 500), (0, 500)] {
        input.update_in(cx, |s, window, cx| {
            s.set_selected_range(at..at, cx);
            s.focus(window, cx);
        });
        for _ in 0..3 {
            draw(cx);
        }
        for key in ["x", "y"] {
            lines.store(0, Ordering::Relaxed);
            input.update_in(cx, |s, window, cx| s.insert(key, window, cx));
            draw(cx);
            let shaped = lines.load(Ordering::Relaxed);
            assert!(shaped <= limit, "{shaped} lines laid out for {key} at {at}");
        }
    }
    let typed = cx.read(|cx| input.read(cx).value().len());
    assert_eq!(typed, text.len() + 6);
}

#[test]
fn edits_break_a_line_where_a_full_wrap_does() {
    const PARTS: [&str; 20] = [
        "word ",
        "a",
        " ",
        "  ",
        "-",
        "/usr/local/",
        "世界",
        "，",
        "\"",
        ")",
        "(",
        "1.5",
        "é",
        "👩\u{200d}💻",
        "🇵🇹",
        "\u{301}",
        "averyveryveryveryveryveryveryverylongword",
        "\t",
        "fi",
        "\n",
    ];
    let mut app = app(&Arc::default());
    let ((typed, whole), cx) = open(&mut app);
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut roll = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for indent in ["", "    "] {
        let mut text = String::from(indent);
        for _ in 0..200 {
            // No line break to start with.
            text.push_str(PARTS[roll(PARTS.len() - 1)]);
        }
        typed.update_in(cx, |s, window, cx| s.set_value(text.clone(), window, cx));
        draw(cx);
        for step in 0..200 {
            let mut at = [roll(text.len() + 1), roll(text.len() + 1)];
            // Mostly small edits, at times a large one.
            if step % 20 != 0 {
                at[1] = (at[0] + roll(4)).min(text.len());
            }
            at.sort_unstable();
            let [start, end] =
                at.map(|i| (0..=i).rev().find(|i| text.is_char_boundary(*i)).unwrap());
            let mut new = String::new();
            for _ in 0..roll(3) {
                new.push_str(PARTS[roll(PARTS.len())]);
            }
            if text.len() < 1_500 {
                new.push_str(&"more words ".repeat(roll(3)));
            }
            typed.update_in(cx, |s, window, cx| {
                s.set_selected_range(start..end, cx);
                // Every fifth is composed: marked, changed, then put in.
                if step % 5 == 0 {
                    s.replace_and_mark_text_in_range(None, "に", None, window, cx);
                    s.replace_and_mark_text_in_range(None, "にほん go", None, window, cx);
                }
                s.replace_text_in_range(None, &new, window, cx);
            });
            text.replace_range(start..end, &new);
            if step % 7 == 0 {
                let after = text.clone();
                typed.update_in(cx, |s, window, cx| s.focus(window, cx));
                cx.simulate_keystrokes("cmd-z");
                text = cx.read(|cx| typed.read(cx).value().to_string());
                assert_ne!(text, after, "step {step}: undone");
            }
            whole.update_in(cx, |s, window, cx| s.set_value(text.clone(), window, cx));
            assert_eq!(cx.read(|cx| typed.read(cx).value().to_string()), text);
            assert_eq!(
                rows(&typed, cx),
                rows(&whole, cx),
                "step {step}: {new:?} for {start}..{end} in {text:?}"
            );
        }
    }
}

#[test]
fn a_page_down_in_a_long_line_keeps_the_column() {
    let mut app = app(&Arc::default());
    let ((input, _), cx) = open(&mut app);
    let text: String = (0..6_000).map(|i| format!("word{i} ")).collect();
    input.update_in(cx, |s, window, cx| {
        s.set_value(text, window, cx);
        s.focus(window, cx);
    });
    draw(cx);
    let row = rows(&input, cx)[2].1;
    input.update_in(cx, |s, _, cx| s.set_selected_range(row + 9..row + 9, cx));
    draw(cx);
    let caret = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let s = input.read(cx);
            let at = s.selected_range().start;
            (at, f32::from(s.range_to_bounds(&(at..at)).unwrap().left()))
        })
    };
    let (mut at, x) = caret(cx);
    for key in ["pagedown", "pagedown", "pageup", "pageup"] {
        cx.simulate_keystrokes(key);
        draw(cx);
        let (to, now) = caret(cx);
        assert_eq!(to > at, key == "pagedown", "{key}: {at} to {to}");
        assert!((now - x).abs() < 10., "{key}: {x} to {now}");
        at = to;
    }
}
