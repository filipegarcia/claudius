//! U36c2y: [`SelectableTabText`] takes part in the window's selection through
//! one run per visual line, laid out by GPUI, whose tabs sit at Chromium's
//! `tab-size: 8` stops since U36c2r. So, as in the browser:
//! - a triple click on a diff line with a tab selects the line, not the text
//!   between two tabs;
//! - a triple click on a soft-wrapped line of the Git console's output
//!   selects the whole hard line, not the visual line under it (U36c2y1);
//! - a double click on a tab's blank span selects the tab;
//! - in the Git console, a triple click takes in the line's `\n`, the
//!   output's last line too (U36c2y3), and a double click on a word that
//!   `break-words` split across visual lines selects the whole word from
//!   either part (U36c2y3a), as `rust/scripts/git-console-selection.test.mjs`
//!   records them in headless Chromium;
//! - a drag's end inside a tab takes it in past the middle of Chromium's tab,
//!   not of CoreText's 28 px one.
//!
//! The diff's cell is `whitespace-pre font-mono text-[12px] leading-5`
//! (DiffViewer.tsx:105): Geist Mono 12px, a 7.2 px space, a 57.6 px stop.
//!
//! macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_git::selectable_tab_text::SelectableTabText;
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Bounds, Context, InteractiveElement as _, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    SharedString, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window,
    WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::TextSelection;

const SPACE: f32 = 7.2;
const STOP: f32 = 8. * SPACE;
const LINE_H: f32 = 20.;

fn test_app() -> TestAppContext {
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

/// The text in a box styled as the diff's cell: whole lines
/// (`whitespace_nowrap`), or wrapped at `width` (`whitespace_normal`, as the
/// Git console's `pre-wrap`), with `break_words` as the console's
/// `break-words`.
struct Host {
    text: SharedString,
    wrap_at: Option<f32>,
    break_words: bool,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let cell = div().debug_selector(|| "cell".into());
        let cell = match self.wrap_at {
            Some(width) => cell.w(px(width)).whitespace_normal(),
            None => cell.whitespace_nowrap(),
        };
        div()
            .size_full()
            .font_family(fonts::MONO)
            .text_size(px(12.))
            .line_height(px(LINE_H))
            .child(cell.child({
                let text = SelectableTabText::new("cell-text", self.text.clone()).document_order(1);
                if self.break_words {
                    text.break_words()
                } else {
                    text
                }
            }))
    }
}

struct Stage {
    cx: VisualTestContext,
    cell: Bounds<Pixels>,
}

impl Stage {
    fn open(text: &str, wrap_at: Option<f32>) -> Self {
        Self::open_with(text, wrap_at, false)
    }

    fn open_with(text: &str, wrap_at: Option<f32>, break_words: bool) -> Self {
        let app = test_app();
        let text: SharedString = text.to_owned().into();
        let (handle, _) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|_| Host {
                        text,
                        wrap_at,
                        break_words,
                    })
                })
            })
            .expect("open window");
        let mut cx = VisualTestContext::from_window(handle, &app);
        cx.simulate_resize(size(px(600.), px(400.)));
        settle(&mut cx);
        let cell = cx.debug_bounds("cell").expect("the cell's bounds");
        Self { cx, cell }
    }

    /// A point on visual line `row`, `x` px from the cell's left edge.
    fn at(&self, row: usize, x: f32) -> Point<Pixels> {
        point(
            self.cell.left() + px(x),
            self.cell.top() + px(row as f32 * LINE_H + LINE_H / 2.),
        )
    }

    fn click(&mut self, at: Point<Pixels>, times: usize) {
        for click_count in 1..=times {
            self.cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count,
                first_mouse: false,
            });
            self.cx.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count,
            });
        }
        settle(&mut self.cx);
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        for position in [point(from.x + px(3.), from.y), to] {
            self.cx.simulate_event(MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            });
        }
        self.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::none(),
            click_count: 1,
        });
        settle(&mut self.cx);
    }

    /// Two clicks at `at`, the second held and dragged to `to`: the
    /// selection grows by words from the word the two clicks picked.
    fn double_click_drag(&mut self, at: Point<Pixels>, to: Point<Pixels>) {
        self.multi_click_drag(at, to, 2);
    }

    /// `times` clicks at `at`, the last held and dragged to `to`: the
    /// selection grows by the unit the clicks picked (words for two, lines
    /// for three).
    fn multi_click_drag(&mut self, at: Point<Pixels>, to: Point<Pixels>, times: usize) {
        self.click(at, times - 1);
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: times,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        });
        self.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::none(),
            click_count: times,
        });
        settle(&mut self.cx);
    }

    fn selected(&mut self) -> String {
        self.cx.update(TextSelection::selected_text)
    }

    fn has_selection(&mut self) -> bool {
        self.cx.update(TextSelection::has_selection)
    }

    fn clear(&mut self) {
        self.cx.update(TextSelection::clear);
        settle(&mut self.cx);
    }
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.refresh().ok();
    }
}

#[test]
fn a_triple_click_on_a_diff_line_with_tabs_selects_the_line() {
    let mut stage = Stage::open("ab\tcd\tef\nx\ty", None);
    // On "ef", past the second stop: the line, not "ef".
    stage.click(stage.at(0, 2. * STOP + SPACE), 3);
    assert_eq!(stage.selected(), "ab\tcd\tef");
    // Inside the first tab's blank span.
    stage.clear();
    stage.click(stage.at(0, 30.), 3);
    assert_eq!(stage.selected(), "ab\tcd\tef");
    // The second line, past its end: that line.
    stage.clear();
    stage.click(stage.at(1, STOP + 4. * SPACE), 3);
    assert_eq!(stage.selected(), "x\ty");
}

#[test]
fn a_double_click_on_a_tab_s_blank_span_selects_the_tab() {
    let mut stage = Stage::open("ab\tcd", None);
    // "ab" ends at 14.4 px, the tab at Chromium's 57.6 px stop. CoreText's
    // tab would end at 28 px, so 40 px is past it.
    // The kit's copy drops a selection of only whitespace, so the tab is
    // selected but copies as nothing.
    stage.click(stage.at(0, 40.), 2);
    assert!(stage.has_selection());
    assert_eq!(stage.selected(), "");
    // Held and dragged onto "cd", the selection grows by words from the tab.
    stage.clear();
    stage.double_click_drag(stage.at(0, 40.), stage.at(0, STOP + SPACE));
    assert_eq!(stage.selected(), "\tcd");
    // Or back onto "ab".
    stage.clear();
    stage.double_click_drag(stage.at(0, 40.), stage.at(0, SPACE));
    assert_eq!(stage.selected(), "ab\t");
    // The word after the tab, at the stop.
    stage.clear();
    stage.click(stage.at(0, STOP + SPACE / 2.), 2);
    assert_eq!(stage.selected(), "cd");
    // Two tabs in a row are one run of whitespace.
    let mut stage = Stage::open("ab\t\tcd", None);
    stage.double_click_drag(stage.at(0, STOP + 10.), stage.at(0, 2. * STOP + SPACE));
    assert_eq!(stage.selected(), "\t\tcd");
}

#[test]
fn a_drag_s_end_takes_a_tab_in_past_the_middle_of_chromium_s_tab() {
    // The tab spans 14.4..57.6 px: its middle is 36 px. CoreText's spans
    // 14.4..28 px, with its middle at 21.2 px.
    let middle = (2. * SPACE + STOP) / 2.;
    let mut stage = Stage::open("ab\tcd", None);
    stage.drag(stage.at(0, 1.), stage.at(0, middle - 6.));
    assert_eq!(stage.selected(), "ab");
    stage.clear();
    stage.drag(stage.at(0, 1.), stage.at(0, middle + 6.));
    assert_eq!(stage.selected(), "ab\t");
    // From the end back into the tab.
    stage.clear();
    stage.drag(
        stage.at(0, STOP + 2. * SPACE + 1.),
        stage.at(0, middle + 6.),
    );
    assert_eq!(stage.selected(), "cd");
    stage.clear();
    stage.drag(
        stage.at(0, STOP + 2. * SPACE + 1.),
        stage.at(0, middle - 6.),
    );
    assert_eq!(stage.selected(), "\tcd");
}

#[test]
fn a_tab_on_a_wrapped_line_counts_from_that_line_s_start() {
    // 120 px fits 16 columns: "aaaa bbbbbbbbbb " stays on the first visual
    // line and "c\td" wraps to the second, where the tab's stop is 57.6 px
    // from that line's start (not from the hard line's).
    let mut stage = Stage::open("aaaa bbbbbbbbbb c\td", Some(120.));
    stage.click(stage.at(1, STOP + SPACE / 2.), 2);
    assert_eq!(stage.selected(), "d");
    stage.clear();
    stage.double_click_drag(stage.at(1, 30.), stage.at(1, STOP + SPACE / 2.));
    assert_eq!(stage.selected(), "\td");
}

#[test]
fn a_triple_click_on_a_soft_wrapped_line_selects_the_whole_hard_line() {
    // At 120 px (16 columns): "one", then "aaaa bbbbbbbbbb " and "c\td" (one
    // hard line on two visual lines), then "two".
    let text = "one\naaaa bbbbbbbbbb c\td\ntwo";
    let mut stage = Stage::open(text, Some(120.));
    // On its second visual line, as on its first: the hard line, up to its
    // `\n` (U36c2y1; the visual line gave "c\td").
    stage.click(stage.at(2, 30.), 3);
    assert_eq!(stage.selected(), "aaaa bbbbbbbbbb c\td");
    stage.clear();
    stage.click(stage.at(1, 3. * SPACE), 3);
    assert_eq!(stage.selected(), "aaaa bbbbbbbbbb c\td");
    // Past the end of its last visual line.
    stage.clear();
    stage.click(stage.at(2, 100.), 3);
    assert_eq!(stage.selected(), "aaaa bbbbbbbbbb c\td");
    // The lines around it stay their own.
    stage.clear();
    stage.click(stage.at(0, SPACE), 3);
    assert_eq!(stage.selected(), "one");
    stage.clear();
    stage.click(stage.at(3, SPACE), 3);
    assert_eq!(stage.selected(), "two");
    // Held and dragged onto the wrapped line's second visual line, the
    // selection grows by whole hard lines.
    stage.clear();
    stage.multi_click_drag(stage.at(0, SPACE), stage.at(2, SPACE), 3);
    assert_eq!(stage.selected(), "one\naaaa bbbbbbbbbb c\td");
    stage.clear();
    stage.multi_click_drag(stage.at(3, SPACE), stage.at(2, SPACE), 3);
    assert_eq!(stage.selected(), "aaaa bbbbbbbbbb c\td\ntwo");
    // Dragged within it, the hard line stands.
    stage.clear();
    stage.multi_click_drag(stage.at(1, SPACE), stage.at(2, SPACE), 3);
    assert_eq!(stage.selected(), "aaaa bbbbbbbbbb c\td");
}

#[test]
fn a_triple_click_on_a_word_broken_across_lines_selects_the_whole_hard_line() {
    // The console's `break-words`: a 40-letter word breaks every 16 columns
    // at 120 px, onto three visual lines.
    let word = "abcdefghijklmnopqrstuvwxyz0123456789ABCD";
    let mut stage = Stage::open_with(&format!("{word}\nnext"), Some(120.), true);
    stage.click(stage.at(2, SPACE), 3);
    assert_eq!(stage.selected(), format!("{word}\n"));
    stage.clear();
    stage.click(stage.at(1, 5. * SPACE), 3);
    assert_eq!(stage.selected(), format!("{word}\n"));
    // The next hard line stays its own, with its line break: the console's
    // next entry or prompt follows it (U36c2y3).
    stage.clear();
    stage.click(stage.at(3, SPACE), 3);
    assert_eq!(stage.selected(), "next\n");
}

#[test]
fn console_triple_click_takes_in_every_line_break_the_last_one_too() {
    // As the console keeps it: no trailing `\n` (`js_trim_end`).
    let mut stage = Stage::open_with("short\nsecond\nlast", Some(120.), true);
    // Chromium's paragraph runs on to the next one's start: the next line,
    // or after the output's last line, the next entry or the prompt.
    for (row, expected) in ["short\n", "second\n", "last\n"].into_iter().enumerate() {
        stage.click(stage.at(row, SPACE), 3);
        assert_eq!(stage.selected(), expected);
        stage.clear();
        // Past the line's end, too.
        stage.click(stage.at(row, 100.), 3);
        assert_eq!(stage.selected(), expected);
        stage.clear();
    }
    // Held and dragged up, from the last line: the lines and the last break.
    stage.multi_click_drag(stage.at(2, SPACE), stage.at(1, SPACE), 3);
    assert_eq!(stage.selected(), "second\nlast\n");
    // A drag keeps to what it covers: no break at its end, past the last
    // line's end or below the text.
    stage.clear();
    stage.drag(stage.at(0, 0.), stage.at(0, 5. * SPACE));
    assert_eq!(stage.selected(), "short");
    stage.clear();
    stage.drag(stage.at(2, 0.), stage.at(2, 100.));
    assert_eq!(stage.selected(), "last");
    stage.clear();
    stage.drag(stage.at(1, 0.), stage.at(4, SPACE));
    assert_eq!(stage.selected(), "second\nlast");
    // A blank line between two: selected, though the kit's copy drops a
    // selection of only whitespace (Chromium copies "\n").
    let mut stage = Stage::open_with("a\n\nb", Some(120.), true);
    stage.click(stage.at(1, SPACE), 3);
    assert!(stage.has_selection());
    assert_eq!(stage.selected(), "");
    stage.clear();
    stage.multi_click_drag(stage.at(1, SPACE), stage.at(2, SPACE), 3);
    assert_eq!(stage.selected(), "\nb\n");
}

#[test]
fn console_double_click_selects_a_word_broken_across_visual_lines_whole() {
    // The console's `break-words`: at 120 px (16 columns) "go " stays on the
    // first visual line and the 40-letter word breaks over the next three,
    // its last part followed by " end".
    let word = "abcdefghijklmnopqrstuvwxyz0123456789ABCD";
    let mut stage = Stage::open_with(&format!("go {word} end\nnext"), Some(120.), true);
    // From any of its parts, at either end of a part: the whole word, as
    // Chromium selects it (U36c2y3a; the kit took the clicked part).
    for (row, x) in [
        (1, SPACE / 2.),
        (1, 15.5 * SPACE),
        (2, SPACE / 2.),
        (2, 8. * SPACE),
        (2, 15.5 * SPACE),
        (3, SPACE / 2.),
        (3, 7.5 * SPACE),
    ] {
        stage.click(stage.at(row, x), 2);
        assert_eq!(stage.selected(), word, "row {row}, x {x}");
        stage.clear();
    }
    // The words around it stay their own.
    stage.click(stage.at(0, SPACE), 2);
    assert_eq!(stage.selected(), "go");
    stage.clear();
    stage.click(stage.at(3, 10. * SPACE), 2);
    assert_eq!(stage.selected(), "end");
    stage.clear();
    stage.click(stage.at(4, SPACE), 2);
    assert_eq!(stage.selected(), "next");
    // Held and dragged, the selection grows by whole words from it, and onto
    // it from another word.
    stage.clear();
    stage.double_click_drag(stage.at(2, 4. * SPACE), stage.at(3, 10. * SPACE));
    assert_eq!(stage.selected(), format!("{word} end"));
    stage.clear();
    stage.double_click_drag(stage.at(3, 10. * SPACE), stage.at(2, 4. * SPACE));
    assert_eq!(stage.selected(), format!("{word} end"));
    stage.clear();
    stage.double_click_drag(stage.at(0, SPACE), stage.at(3, 2. * SPACE));
    assert_eq!(stage.selected(), format!("go {word}"));
}

#[test]
fn console_double_click_keeps_tabs_spaces_and_a_soft_wrap_s_words_apart() {
    // At 120 px (16 columns): "aaaa bbbbbbbbbb " (its trailing space hangs)
    // and "c\td" are one hard line on two visual lines, broken at a space.
    let mut stage = Stage::open_with("aaaa bbbbbbbbbb c\td", Some(120.), true);
    // The words either side of the wrap are not joined.
    stage.click(stage.at(0, 8. * SPACE), 2);
    assert_eq!(stage.selected(), "bbbbbbbbbb");
    stage.clear();
    stage.click(stage.at(1, SPACE / 2.), 2);
    assert_eq!(stage.selected(), "c");
    // A blank selects itself (the kit's copy drops a selection of only
    // whitespace), and a double-click drag grows from it by words: the
    // space between two words, the hanging space, the tab.
    for (from, to, expected) in [
        (
            stage.at(0, 4.5 * SPACE),
            stage.at(0, 8. * SPACE),
            " bbbbbbbbbb",
        ),
        (stage.at(0, 15.5 * SPACE), stage.at(1, SPACE / 2.), " c"),
        (stage.at(1, 30.), stage.at(1, STOP + SPACE / 2.), "\td"),
    ] {
        stage.clear();
        stage.click(from, 2);
        assert!(stage.has_selection());
        assert_eq!(stage.selected(), "");
        stage.clear();
        stage.double_click_drag(from, to);
        assert_eq!(stage.selected(), expected);
    }
}
