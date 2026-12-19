//! U36c2aa: the Git console's output (`GitConsole.tsx:378-380`, `<pre
//! className="mt-0.5 whitespace-pre-wrap break-words text-[11px]">`) uses a
//! wrapping [`SelectableTabText`] with `.break_words()`:
//! - tabs align at Chromium's 8-column stops (52.8 px at Geist Mono 11px)
//!   instead of CoreText's 28 px;
//! - wrapping with `break-words` breaks long unbroken tokens at the column
//!   edge and matches Blink's line breaks;
//! - a trailing `\n` does not produce an extra blank line (`whitespace-pre-wrap`);
//! - text selection and copy work across pieces, tabs, hard lines, blank lines,
//!   and soft-wrapped lines.
//!
//! macOS (CoreText).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_git::console::ConsoleStatus;
use claudius_git::data::GitData;
use claudius_git::fixture::FixtureGitData;
use claudius_git::page::Scope;
use claudius_git::selectable_tab_text::SelectableTabText;
use claudius_git::view::GitScreen;
use claudius_gpui_theme::tab_text::{TabTextLayout, tab_text};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    Render, SharedString, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window,
    WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::TextSelection;

/// Geist Mono 11px space advance (6.6 px) × 8 = Chromium's `tab-size: 8` stop.
const STOP_11PX: f32 = 52.8;
const LINE_H: f32 = 15.;

fn test_app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_git::view::bind(cx);
    });
    cx
}

/// Standalone host rendering a single wrapping `SelectableTabText` (with
/// `.break_words()`) inside a fixed-width `whitespace_normal` box styled like
/// the Git console (`font-mono text-[11px] leading-[15px]`), plus an optional
/// reference `TabText::break_words()` alongside it to verify 1:1 line-break
/// parity.
struct Harness {
    text: SharedString,
    width: f32,
    selectable_layout: Rc<RefCell<Option<TabTextLayout>>>,
    reference_layout: Rc<RefCell<Option<TabTextLayout>>>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sel = SelectableTabText::new("console-pre", self.text.clone())
            .document_order(1)
            .break_words();
        *self.selectable_layout.borrow_mut() = Some(sel.layout().clone());

        let reference = tab_text(self.text.clone()).break_words();
        *self.reference_layout.borrow_mut() = Some(reference.layout().clone());

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .font_family(fonts::MONO)
            .text_size(px(11.))
            .line_height(px(LINE_H))
            .child(
                div()
                    .debug_selector(|| "selectable-box".into())
                    .w(px(self.width))
                    .whitespace_normal()
                    .child(sel),
            )
            .child(
                div()
                    .debug_selector(|| "reference-box".into())
                    .w(px(self.width))
                    .whitespace_normal()
                    .child(reference),
            )
    }
}

struct Stage {
    cx: VisualTestContext,
    selectable_layout: Rc<RefCell<Option<TabTextLayout>>>,
    reference_layout: Rc<RefCell<Option<TabTextLayout>>>,
}

impl Stage {
    fn open(app: &mut TestAppContext, text: &str, width: f32) -> Self {
        let selectable_layout: Rc<RefCell<Option<TabTextLayout>>> = Rc::default();
        let reference_layout: Rc<RefCell<Option<TabTextLayout>>> = Rc::default();
        let s_slot = selectable_layout.clone();
        let r_slot = reference_layout.clone();
        let owned: SharedString = text.to_owned().into();
        let (handle, _) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|_| Harness {
                        text: owned,
                        width,
                        selectable_layout: s_slot,
                        reference_layout: r_slot,
                    })
                })
            })
            .expect("open window");
        let cx = VisualTestContext::from_window(handle, app);
        cx.simulate_resize(size(px((width + 80.).max(400.)), px(600.)));
        let mut stage = Self {
            cx,
            selectable_layout,
            reference_layout,
        };
        stage.settle();
        stage
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.refresh().ok();
        }
    }

    fn layout(&self) -> TabTextLayout {
        self.selectable_layout
            .borrow()
            .clone()
            .expect("selectable layout")
    }

    fn reference(&self) -> TabTextLayout {
        self.reference_layout
            .borrow()
            .clone()
            .expect("reference layout")
    }

    fn bounds(&mut self, name: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("no bounds for {name}"))
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseMoveEvent {
            position: point(from.x + px(3.), from.y),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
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
            click_count: 1,
        });
        self.settle();
    }

    fn double_click(&mut self, at: Point<Pixels>) {
        for clicks in [1, 2] {
            self.cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: clicks,
                first_mouse: false,
            });
            self.cx.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: clicks,
            });
        }
        self.settle();
    }

    fn selected(&mut self) -> String {
        self.cx.update(TextSelection::selected_text)
    }
}

fn near(got: f32, want: f32, by: f32) -> bool {
    (got - want).abs() <= by
}

#[test]
fn tabbed_git_status_aligns_at_chromium_8_column_stops_and_drops_trailing_newline() {
    let mut app = test_app();
    let status = concat!(
        "On branch main\n",
        "Changes not staged for commit:\n",
        "\tmodified:   src/lib.rs\n",
        "        modified:   src/lib.rs\n",
    );
    let mut stage = Stage::open(&mut app, status, 600.);
    let layout = stage.layout();

    // Trailing `\n` makes no extra blank line: 4 visual lines, not 5.
    assert_eq!(layout.line_count(), Some(4));
    assert_eq!(
        f32::from(stage.bounds("selectable-box").size.height),
        4. * LINE_H
    );

    // `\tmodified:` aligns at Chromium's 8-column tab stop (~52.8 px at 11px
    // Geist Mono), matching 8 spaces — not CoreText's 28 px.
    let after_tab = layout.x_for(2, 1).expect("x after tab");
    let after_eight_spaces = layout.x_for(3, 8).expect("x after 8 spaces");
    assert!(
        near(after_tab, after_eight_spaces, 0.5),
        "after tab {after_tab} vs 8 spaces {after_eight_spaces}"
    );
    assert!(
        near(after_tab, STOP_11PX, 0.6),
        "after tab {after_tab}, expected Chromium's {STOP_11PX} (not CoreText's 28)"
    );

    // Double-clicking "modified" at Chromium's tab stop selects "modified".
    let box_bounds = stage.bounds("selectable-box");
    let row2_y = box_bounds.top() + px(2. * LINE_H + LINE_H / 2.);
    stage.double_click(point(box_bounds.left() + px(after_tab + 14.), row2_y));
    assert_eq!(stage.selected(), "modified");

    // Dragging across lines preserves hard `\n` and `\t`.
    let row0_y = box_bounds.top() + px(LINE_H / 2.);
    let row2_end_x = layout.line_width(2).expect("row 2 width");
    stage.drag(
        point(box_bounds.left() + px(1.), row0_y),
        point(box_bounds.left() + px(row2_end_x + 4.), row2_y),
    );
    assert_eq!(
        stage.selected(),
        "On branch main\nChanges not staged for commit:\n\tmodified:   src/lib.rs"
    );
}

#[test]
fn break_words_wraps_long_tokens_and_matches_blink_breaks() {
    let mut app = test_app();
    // 120 px at 6.6 px/char fits 18 chars per line.
    // Includes:
    // 1. A long unbroken token that must break at the column edge (`break-words`).
    // 2. A path with `/` that Blink does NOT break after `/` (unlike raw UAX #14),
    //    so the whole path moves to the next line and breaks at the column edge.
    let text = format!(
        "{}\nprefix /usr/local/share/claudius/long_file.rs\n",
        "x".repeat(45)
    );
    let mut stage = Stage::open(&mut app, &text, 120.);
    let layout = stage.layout();
    let reference = stage.reference();

    // Visual lines must match `TabText::break_words()` identically.
    assert_eq!(layout.lines(), reference.lines());
    assert_eq!(layout.text(), reference.text());

    let lines = layout.lines().expect("lines");
    // 45 'x's at 18 chars/line = 3 lines (18 + 18 + 9).
    // "prefix " on its own line, then "/usr/local/share/c", "laudius/long_file.", "rs" = 4 lines.
    assert_eq!(lines.len(), 7, "visual lines: {:?}", layout.text());
    assert_eq!(&text[lines[0].clone()], "x".repeat(18));
    assert_eq!(&text[lines[1].clone()], "x".repeat(18));
    assert_eq!(&text[lines[2].clone()], "x".repeat(9));
    // Blink does not break after `/`: "prefix " stays alone on row 3, and the
    // path starts on row 4 before breaking at the 18-char column edge.
    assert_eq!(&text[lines[3].clone()], "prefix ");
    assert_eq!(&text[lines[4].clone()], "/usr/local/share/c");

    // Every visual line fits inside the 120 px column.
    let box_bounds = stage.bounds("selectable-box");
    assert!(
        f32::from(box_bounds.size.width) <= 120.5,
        "wrapped box width {} exceeds 120",
        f32::from(box_bounds.size.width)
    );
    assert_eq!(f32::from(box_bounds.size.height), 7. * LINE_H);

    // Dragging across the soft-wrapped long token (row 0 -> row 1) copies a
    // contiguous run of 'x' with NO spurious newline at the soft wrap.
    let y0 = box_bounds.top() + px(LINE_H / 2.);
    let y1 = box_bounds.top() + px(LINE_H + LINE_H / 2.);
    stage.drag(
        point(box_bounds.left() + px(1.), y0),
        point(box_bounds.left() + px(4. * 6.6), y1),
    );
    let sel = stage.selected();
    assert!(
        !sel.contains('\n'),
        "soft wrap must not insert a newline: {sel:?}"
    );
    assert!(
        sel.len() >= 20 && sel.chars().all(|c| c == 'x'),
        "expected contiguous x's across soft wrap, got {sel:?}"
    );
}

#[test]
fn trailing_newline_produces_no_extra_line_but_blank_line_before_it_does() {
    let mut app = test_app();

    let mut one_trailing = Stage::open(&mut app, "first\nsecond\n", 400.);
    assert_eq!(one_trailing.layout().line_count(), Some(2));
    assert_eq!(
        f32::from(one_trailing.bounds("selectable-box").size.height),
        2. * LINE_H
    );

    let mut two_trailing = Stage::open(&mut app, "first\nsecond\n\n", 400.);
    assert_eq!(two_trailing.layout().line_count(), Some(3));
    assert_eq!(
        f32::from(two_trailing.bounds("selectable-box").size.height),
        3. * LINE_H
    );

    // Selection across a blank line preserves the empty line (`\n\n`).
    let mut blank_mid = Stage::open(&mut app, "alpha\n\nbeta\n", 400.);
    assert_eq!(blank_mid.layout().line_count(), Some(3));
    let b = blank_mid.bounds("selectable-box");
    blank_mid.drag(
        point(b.left() + px(1.), b.top() + px(LINE_H / 2.)),
        point(b.left() + px(60.), b.top() + px(2. * LINE_H + LINE_H / 2.)),
    );
    assert_eq!(blank_mid.selected(), "alpha\n\nbeta");
}

// ---- Full GitScreen console integration ------------------------------------

struct ConsoleUi {
    screen: Entity<GitScreen>,
    cx: VisualTestContext,
}

impl ConsoleUi {
    fn open(app: &mut TestAppContext, width: f32) -> Self {
        let data = FixtureGitData::demo();
        let git: Arc<dyn GitData> = Arc::new(data);
        let (handle, screen) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|cx| GitScreen::new(git, cx))
                })
            })
            .expect("open git screen");
        let mut cx = VisualTestContext::from_window(handle, app);
        cx.simulate_resize(size(px(width), px(700.)));
        let scope = Scope {
            id: "wks_console_test".into(),
            name: "claudius".into(),
            root_path: "/Users/demo/src/claudius".into(),
            commit_prefix: None,
        };
        cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync(Some(scope), ThemeName::Dark, cx));
        });
        let mut ui = Self { screen, cx };
        ui.settle();
        ui
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.refresh().ok();
        }
    }

    fn push_output(&mut self, command: &str, output: &str) {
        let screen = self.screen.clone();
        let command = command.to_owned();
        let output = output.to_owned();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        p.console.open = true;
                        p.console.push(command, ConsoleStatus::Ok, &output);
                        vec![]
                    },
                    cx,
                );
            });
        });
        self.settle();
    }

    fn bounds(&mut self, name: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("no bounds for {name}"))
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseMoveEvent {
            position: point(from.x + px(3.), from.y),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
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
            click_count: 1,
        });
        self.settle();
    }

    fn double_click(&mut self, at: Point<Pixels>) {
        for clicks in [1, 2] {
            self.cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: clicks,
                first_mouse: false,
            });
            self.cx.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: clicks,
            });
        }
        self.settle();
    }

    fn selected(&mut self) -> String {
        self.cx.update(TextSelection::selected_text)
    }
}

#[test]
fn git_console_output_uses_chromium_tabs_break_words_and_selection() {
    let mut app = test_app();
    let mut ui = ConsoleUi::open(&mut app, 640.);

    let status = "On branch main\n\tmodified:   src/view.rs\n";
    ui.push_output("git status", status);
    // Keep a literal trailing `\n` on the stored entry (`Console::push` trims
    // end whitespace) so we exercise `SelectableTabText`'s trailing-newline
    // handling directly inside `GitScreen`.
    {
        let screen = ui.screen.clone();
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        p.console.entries[0].output = status.to_owned();
                        vec![]
                    },
                    cx,
                );
            });
        });
        ui.settle();
    }

    let out0 = ui.bounds("git-console-output-0");
    // Trailing `\n` does not produce a 3rd line.
    assert_eq!(
        f32::from(out0.size.height),
        2. * LINE_H,
        "git-console-output-0 height should be 2 lines (30 px), got {:?}",
        out0.size.height
    );

    // Double-clicking "modified" on line 1 at Chromium's 8-column tab stop
    // (~52.8 px) selects "modified".
    let line1_y = out0.top() + px(LINE_H + LINE_H / 2.);
    ui.double_click(point(out0.left() + px(STOP_11PX + 14.), line1_y));
    assert_eq!(ui.selected(), "modified");

    // Dragging across both lines selects and copies with `\n` and `\t` intact.
    ui.drag(
        point(out0.left() + px(1.), out0.top() + px(LINE_H / 2.)),
        point(out0.right() - px(2.), line1_y),
    );
    assert_eq!(ui.selected(), "On branch main\n\tmodified:   src/view.rs");
    ui.cx.simulate_keystrokes("cmd-c");
    ui.settle();
    assert_eq!(
        ui.cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .as_deref(),
        Some("On branch main\n\tmodified:   src/view.rs")
    );

    // A long unbroken token wraps inside the console body (`break-words`).
    let long = "z".repeat(220);
    ui.push_output("echo long", &long);
    let body = ui.bounds("git-console-body");
    let out1 = ui.bounds("git-console-output-1");
    assert!(
        out1.right() <= body.right(),
        "wrapped console output {out1:?} overflows body {body:?}"
    );
    assert!(
        f32::from(out1.size.height) >= 2. * LINE_H,
        "long token should wrap onto multiple lines, got {:?}",
        out1.size.height
    );
    // Dragging across the soft wrap in the console selects contiguous 'z's.
    ui.drag(
        point(out1.left() + px(1.), out1.top() + px(LINE_H / 2.)),
        point(out1.left() + px(40.), out1.top() + px(LINE_H + LINE_H / 2.)),
    );
    let wrapped_sel = ui.selected();
    assert!(
        !wrapped_sel.contains('\n')
            && wrapped_sel.len() > 20
            && wrapped_sel.chars().all(|c| c == 'z'),
        "expected contiguous z's across console soft wrap, got {wrapped_sel:?}"
    );
}
