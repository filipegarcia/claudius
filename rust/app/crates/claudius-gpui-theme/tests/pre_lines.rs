//! A long text drawn by its visible lines (GF272): what it lays out, and that
//! its size, the selection and a screen reader's text are the whole text's.
//! macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::pre_lines::{lines_laid, lines_measured, pre_lines};
use claudius_gpui_theme::selectable::selectable;
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, Modifiers,
    MouseButton, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;

const LINE: f32 = 20.;

struct Page {
    focus: FocusHandle,
    scroll: ScrollHandle,
    text: SharedString,
    /// Drawn by the kit, all of it.
    whole: bool,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let text = self.text.clone();
        let text = if self.whole {
            selectable("text", text).into_any_element()
        } else {
            pre_lines("text", text).into_any_element()
        };
        div()
            .track_focus(&self.focus)
            .id("page")
            .size_full()
            .flex()
            .items_start()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .font_family(fonts::MONO)
            .text_size(px(12.))
            .line_height(px(LINE))
            .child(
                div()
                    .debug_selector(|| "text".into())
                    .flex_none()
                    .whitespace_nowrap()
                    .child(text),
            )
    }
}

struct Ui {
    cx: VisualTestContext,
    scroll: ScrollHandle,
}

impl Ui {
    fn open(text: &str, whole: bool) -> Self {
        let app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        let scroll = ScrollHandle::new();
        let page = (scroll.clone(), SharedString::from(text.to_owned()));
        let (handle, _) = app
            .update(|cx| {
                gpui_kit::init(cx);
                claudius_gpui_theme::init(ThemeName::Dark, cx);
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    let (scroll, text) = page;
                    cx.new(|_| Page {
                        focus,
                        scroll,
                        text,
                        whole,
                    })
                })
            })
            .unwrap();
        let cx = VisualTestContext::from_window(handle, &app);
        cx.simulate_resize(size(px(600.), px(400.)));
        let mut ui = Ui { cx, scroll };
        ui.draw();
        ui
    }

    fn draw(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    }

    /// How many lines one more draw lays out.
    fn laid(&mut self) -> usize {
        self.draw();
        let before = lines_laid();
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        lines_laid() - before
    }

    fn scroll_to(&mut self, line: usize) {
        let y = px(-(line as f32) * LINE);
        self.scroll.set_offset(point(px(0.), y));
        self.draw();
    }

    /// Drags between two points of the window, scrolled to a line at each.
    fn drag(&mut self, from: (usize, [f32; 2]), to: (usize, [f32; 2])) -> String {
        let at = |[x, y]: [f32; 2]| point(px(x), px(y));
        let (left, none) = (MouseButton::Left, Modifiers::none());
        self.scroll_to(from.0);
        self.cx.simulate_mouse_down(at(from.1), left, none);
        self.cx.simulate_mouse_move(at(from.1), left, none);
        self.scroll_to(to.0);
        self.cx.simulate_mouse_move(at(to.1), left, none);
        self.cx.simulate_mouse_up(at(to.1), left, none);
        self.copied()
    }

    fn clicks(&mut self, [x, y]: [f32; 2], count: usize) -> String {
        let position = point(px(x), px(y));
        for click_count in 1..=count {
            self.cx.simulate_event(gpui::MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count,
                ..Default::default()
            });
            self.cx.simulate_event(gpui::MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count,
                ..Default::default()
            });
        }
        self.copied()
    }

    fn copied(&mut self) -> String {
        self.draw();
        self.cx
            .write_to_clipboard(gpui::ClipboardItem::new_string("nothing".into()));
        self.cx.simulate_keystrokes("cmd-c");
        let copied = self.cx.read_from_clipboard().and_then(|c| c.text());
        copied.unwrap_or_default()
    }
}

fn text(lines: usize) -> String {
    let line = |i| format!("{{\"line\":{i},\"text\":\"some words of it\"}}");
    (0..lines).map(line).collect::<Vec<_>>().join("\n")
}

#[test]
fn only_the_lines_that_show_are_laid_out() {
    let text = text(5_000);
    let mut ui = Ui::open(&text, false);
    // 400 px of 20 px lines, and one cut at an edge.
    assert!((20..=21).contains(&ui.laid()), "{}", ui.laid());
    ui.scroll_to(3_000);
    assert!(ui.laid() <= 21);

    // A selection over 2,000 of them: its two ends too.
    let got = ui.drag((1_000, [1., 10.]), (3_000, [590., 10.]));
    assert!(ui.laid() <= 23, "{}", ui.laid());
    let want: Vec<&str> = text.lines().collect();
    assert!(got == want[1_000..=3_000].join("\n"), "{} bytes", got.len());
    // Its start and its end both off screen: still all of it.
    ui.scroll_to(4_500);
    assert!(ui.laid() <= 23);
    assert!(ui.copied() == got);
}

/// A dash in each line, as in most of a chat's: only the lines that can be the
/// widest are laid out to find it, once.
#[test]
fn a_dash_in_each_line_has_few_of_them_measured() {
    let line = |i: usize| format!("\u{2014} {}", "x".repeat(20 + i * 7919 % 1000));
    let text: Vec<String> = (0..5_000).map(line).collect();
    let before = lines_measured();
    let mut ui = Ui::open(&text.join("\n"), false);
    let measured = lines_measured() - before;
    assert!((1..=40).contains(&measured), "{measured}");
    ui.scroll_to(3_000);
    assert_eq!(lines_measured() - before, measured);
    assert!(ui.laid() <= 21);
}

#[test]
fn it_measures_and_copies_as_the_whole_text_does() {
    let wide = "\u{6f22}\u{5b57} ".repeat(60);
    let text = format!(
        "first line here\n\nthe {} longest in ASCII\n{wide}\nand \u{1f600} a last one",
        "x".repeat(90)
    );
    let mut ours = Ui::open(&text, false);
    let mut kits = Ui::open(&text, true);
    let sizes = [&mut ours, &mut kits].map(|ui| ui.cx.debug_bounds("text").unwrap().size);
    assert!(
        (sizes[0].width - sizes[1].width).abs() <= px(1.),
        "{sizes:?}"
    );
    assert_eq!(sizes[0].height, sizes[1].height);

    let y = |line: usize| line as f32 * LINE + 10.;
    for (from, to) in [
        ([30., y(0)], [80., y(0)]),
        ([80., y(0)], [30., y(0)]),
        ([30., y(0)], [200., y(2)]),
        ([200., y(2)], [30., y(0)]),
        ([1., y(2)], [90., y(4)]),
        ([20., y(3)], [500., y(3)]),
        ([1., y(0)], [590., y(4)]),
    ] {
        let got = ours.drag((0, from), (0, to));
        assert_eq!(got, kits.drag((0, from), (0, to)), "{from:?} to {to:?}");
    }
    for count in [2, 3] {
        let got = ours.clicks([50., y(0)], count);
        assert_eq!(got, kits.clicks([50., y(0)], count), "{count} clicks");
    }
}

#[test]
fn a_screen_reader_gets_all_of_it() {
    let text = text(300);
    let mut ui = Ui::open(&text, false);
    assert!(ui.cx.simulate_a11y_activation());
    ui.draw();
    // This page marks no text as content, so the texts placed are listed as
    // ones nobody reads: one text, not its lines.
    let placed = ui
        .cx
        .update(|window, _| window.a11y_unread_texts().to_vec());
    let placed: Vec<&str> = placed.iter().map(|t| t.text.as_ref()).collect();
    assert!(placed == [text.as_str()], "{} texts", placed.len());
}
