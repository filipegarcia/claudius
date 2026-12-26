//! U21c2: the composer follows Settings → Chat size as the transcript
//! does, from the same two values. Its column is `--chat-col`
//! (`max-w-[var(--chat-col)]`, PromptInput.tsx:1971); its text is
//! `--chat-text` at `leading-[1.7]` (:2243-2246), its footer row
//! `calc(var(--chat-text) * 0.79)` (:2371).
//!
//! A headless GPUI window has no computed style: the text size is read off
//! the empty input's one line, which is 1.7 x `--chat-text` tall.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::view::{
    EDITOR_LEADING, EDITOR_MAX_PX, EDITOR_PAD_X, editor_capped, editor_font, editor_line,
    editor_rows,
};
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::ThemeName;
use claudius_theme::chat::ChatSize;
use gpui::{
    Bounds, Entity, Modifiers, Pixels, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
    TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;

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

fn open(app: &mut TestAppContext, width: f32) -> (Entity<ComposerView>, &mut VisualTestContext) {
    let fx = FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
    let target: Arc<dyn ComposerTarget> = fx;
    let (view, cx) =
        app.add_window_view(|window, cx| ComposerView::new(target, ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(width), px(600.)));
    view.update_in(cx, |v, window, cx| v.set_session(Some("s1"), window, cx));
    settle(cx);
    (view, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn set_size(view: &Entity<ComposerView>, cx: &mut VisualTestContext, size: ChatSize) {
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_chat_size(size, cx)));
    settle(cx);
}

fn size_of(col_rem: Option<f64>, text_px: Option<f64>) -> ChatSize {
    ChatSize {
        col_rem,
        col_full: false,
        text_px,
    }
}

fn text(px: f64) -> ChatSize {
    size_of(None, Some(px))
}

/// `max-w-[var(--chat-col)]` (PromptInput.tsx:1971): 48rem by default,
/// the saved width in rem, and the stylesheet's fluid
/// `clamp(60rem, 32rem + 30vw, 96rem)` from a 1536 px window
/// (globals.css:152-155), which a saved width still overrides.
#[test]
fn the_composer_s_column_is_the_chat_column() {
    let mut app = app();
    let (view, cx) = open(&mut app, 1400.);
    assert_eq!(cx.read(|cx| view.read(cx).chat_size()), ChatSize::default());
    assert_eq!(bounds(cx, "composer-frame").size.width, px(768.));

    // The view asks for a new frame once per new size.
    let notified = Rc::new(Cell::new(0));
    let n = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| n.set(n.get() + 1)));
    for (rem, wide) in [(40., 640.), (36., 576.)] {
        let size = size_of(Some(rem), None);
        set_size(&view, cx, size);
        assert_eq!(cx.read(|cx| view.read(cx).chat_size()), size);
        assert_eq!(bounds(cx, "composer-frame").size.width, px(wide));
        assert_eq!(bounds(cx, "composer-footer").size.width, px(wide));
    }
    assert_eq!(notified.get(), 2);
    set_size(&view, cx, size_of(Some(36.), None));
    assert_eq!(notified.get(), 2, "the same size again changes nothing");
    // The text size leaves the column alone.
    set_size(&view, cx, text(20.));
    assert_eq!(bounds(cx, "composer-frame").size.width, px(768.));

    let mut app = self::app();
    let (view, cx) = open(&mut app, 2000.);
    assert_eq!(bounds(cx, "composer-frame").size.width, px(1112.));
    set_size(&view, cx, size_of(Some(40.), None));
    assert_eq!(bounds(cx, "composer-frame").size.width, px(640.));
}

/// The footer row is `calc(var(--chat-text) * 0.79)` (PromptInput.tsx:2371)
/// at the window's default line height (1.618), so its height says which
/// `--chat-text` the composer read: 14 px by default, the saved size, and
/// 19.6 px in a 2000 px window with nothing saved.
#[test]
fn the_composer_s_footer_text_follows_the_chat_size() {
    let footer = |cx: &mut VisualTestContext| f32::from(bounds(cx, "composer-footer").size.height);
    let line = |chat_text: f32| chat_text * 0.79 * 1.618;
    let mut app = app();
    let (view, cx) = open(&mut app, 1400.);
    for (size, chat_text) in [
        (ChatSize::default(), 14.),
        (text(20.), 20.),
        (text(13.), 13.),
        (text(48.), 48.),
    ] {
        set_size(&view, cx, size);
        let h = footer(cx);
        assert!(
            (h - line(chat_text)).abs() < 0.75,
            "at {chat_text} px the footer is {h} px, not {}",
            line(chat_text)
        );
    }
    // The sizes are told apart: 13 and 14 px are 1.3 px apart.
    assert!(line(14.) - line(13.) > 0.75 + 0.5);

    let mut app = self::app();
    let (_, cx) = open(&mut app, 2000.);
    let h = footer(cx);
    assert!((h - line(19.6)).abs() < 0.75, "fluid: {h} px");
}

/// The draft is typed at `--chat-text` (PromptInput.tsx:2243-2246): the
/// same long line, typed at a larger size, wraps into more rows and the
/// box grows with them.
#[test]
fn the_composer_s_draft_wraps_at_the_chat_size() {
    let draft = "Move the settings reader into its own module. ".repeat(6);
    let mut heights = Vec::new();
    for size in [ChatSize::default(), text(20.), text(30.)] {
        let mut app = app();
        let (view, cx) = open(&mut app, 1400.);
        set_size(&view, cx, size);
        view.update_in(cx, |v, window, cx| v.inject(draft.trim_end(), window, cx));
        settle(cx);
        heights.push(bounds(cx, "composer-input").size.height);
    }
    assert!(
        heights[0] < heights[1] && heights[1] < heights[2],
        "at 14, 20 and 30 px: {heights:?}"
    );
}

/// The text area's height, and the height `rows` line boxes of
/// `leading-[1.7]` take at a font size: GPUI rounds a line height to a
/// whole pixel, and the text area has no padding above or below its rows,
/// as a `<textarea>` (U21c2f).
fn input(cx: &mut VisualTestContext) -> f32 {
    f32::from(bounds(cx, "composer-input").size.height)
}

fn rows_px(rows: usize, font: f32) -> f32 {
    rows as f32 * (font * EDITOR_LEADING).round()
}

fn draft(view: &Entity<ComposerView>, cx: &mut VisualTestContext, text: &str) {
    view.update_in(cx, |v, window, cx| v.inject(text, window, cx));
    settle(cx);
}

const LONG: &str = "Move the settings reader into its own module. ";

/// U21c2e (2): `leading-[1.7]` (PromptInput.tsx:2243) is a ratio of the
/// text area's own font size, so its rows spread with the Chat size: one
/// row, three rows, and so the pitch between them, at 14, 20, 13 and
/// 48 px, and at the fluid 19.6 px of a 2000 px window. (They stayed
/// 20 px apart: gpui-component's own 1.25rem line height won over the
/// one set on the parent.)
#[test]
fn the_text_area_s_rows_are_1_7_of_the_chat_text() {
    let mut app = app();
    let (view, cx) = open(&mut app, 1400.);
    for (size, font) in [
        (ChatSize::default(), 14.),
        (text(20.), 20.),
        (text(13.), 13.),
        (text(48.), 48.),
    ] {
        set_size(&view, cx, size);
        draft(&view, cx, "");
        let one = input(cx);
        assert_eq!(one, rows_px(1, font), "one row at {font} px");
        draft(&view, cx, "one\ntwo\nthree");
        let three = input(cx);
        assert_eq!(three, rows_px(3, font), "three rows at {font} px");
        let pitch = (three - one) / 2.;
        assert!(
            (pitch - font * EDITOR_LEADING).abs() <= 0.5,
            "at {font} px the rows are {pitch} px apart"
        );
        assert_eq!(pitch, editor_line(font));
    }
    // The sizes are told apart, and none is the old fixed 20 px row.
    assert_eq!(
        [14., 20., 13., 48., 19.6].map(editor_line),
        [24., 34., 22., 82., 33.]
    );

    let mut app = self::app();
    let (view, cx) = open(&mut app, 2000.);
    draft(&view, cx, "one\ntwo\nthree");
    assert_eq!(input(cx), rows_px(3, 19.6), "fluid");
}

/// U21c2e (1): a draft already in the box when the Chat size changes is
/// laid out again at the new size, without a keystroke: its box is as
/// tall as the same draft typed after the change, in both directions.
#[test]
fn a_draft_in_the_box_is_fitted_again_when_the_chat_size_changes() {
    let long = LONG.repeat(6);
    let long = long.trim_end();
    // The reference: the size first, then the draft.
    let typed_at = |size: ChatSize| {
        let mut app = app();
        let (view, cx) = open(&mut app, 1400.);
        set_size(&view, cx, size);
        draft(&view, cx, long);
        input(cx)
    };
    let (at14, at20, at30) = (
        typed_at(ChatSize::default()),
        typed_at(text(20.)),
        typed_at(text(30.)),
    );
    assert!(at14 < at20 && at20 < at30, "{at14} {at20} {at30}");

    let mut app = app();
    let (view, cx) = open(&mut app, 1400.);
    draft(&view, cx, long);
    assert_eq!(input(cx), at14);
    set_size(&view, cx, text(20.));
    assert_eq!(input(cx), at20, "14 to 20 px, no keystroke");
    set_size(&view, cx, text(30.));
    assert_eq!(input(cx), at30, "20 to 30 px");
    set_size(&view, cx, ChatSize::default());
    assert_eq!(input(cx), at14, "back to automatic");
    // The draft is untouched.
    assert_eq!(
        cx.read(|cx| view.read(cx).editor().read(cx).value().to_string()),
        long
    );

    // The automatic size follows the window: a draft typed in a narrow
    // window is fitted again when the window crosses 1536 px (14 px to
    // the fluid 19.6 px), as one typed there.
    let wide = {
        let mut app = self::app();
        let (view, cx) = open(&mut app, 2000.);
        draft(&view, cx, long);
        input(cx)
    };
    let mut app = self::app();
    let (view, cx) = open(&mut app, 1400.);
    draft(&view, cx, long);
    cx.simulate_resize(size(px(2000.), px(600.)));
    settle(cx);
    assert_eq!(input(cx), wide, "1400 to 2000 px wide");
}

/// Bash mode types in mono at x0.93 (PromptInput.tsx:2244-2246), and its
/// line box is 1.7 of that. A long command that arrives in one edit (a
/// paste, a restored draft) is counted at the mono font it is drawn in,
/// not at the font the box had before the `!`.
#[test]
fn bash_mode_s_rows_follow_its_own_font() {
    assert_eq!(editor_font(20., false), 20.);
    assert!((editor_font(20., true) - 18.6).abs() < 1e-4);
    let mut app = app();
    let (view, cx) = open(&mut app, 1400.);
    set_size(&view, cx, text(20.));
    draft(&view, cx, "!ls");
    assert_eq!(input(cx), rows_px(1, 18.6));
    assert_ne!(rows_px(1, 18.6), rows_px(1, 20.));

    let command = format!("!{}", "grep -rn chat_size crates ".repeat(7));
    let command = command.trim_end();
    // The reference: already in bash mode, then the long command.
    draft(&view, cx, command);
    let fitted = input(cx);
    assert!(fitted > rows_px(1, 18.6), "the command wraps");

    let mut app = self::app();
    let (view, cx) = open(&mut app, 1400.);
    set_size(&view, cx, text(20.));
    draft(&view, cx, command);
    assert_eq!(input(cx), fitted, "typed in one edit from an empty box");
    // Leaving bash mode fits it again, at the sans font.
    let plain = &command[1..];
    let sans = {
        let mut app = self::app();
        let (view, cx) = open(&mut app, 1400.);
        set_size(&view, cx, text(20.));
        draft(&view, cx, "x");
        draft(&view, cx, plain);
        input(cx)
    };
    draft(&view, cx, plain);
    assert_eq!(input(cx), sans);
    // The cap is the bash font's: 10 rows of 32 px are the 320 px
    // exactly, where the sans 20 px has 9 whole rows of 34 px under it.
    let ten = format!("!{}", "line\n".repeat(10));
    draft(&view, cx, ten.trim_end());
    assert_eq!(input(cx), rows_px(10, 18.6));
    assert_eq!(input(cx), EDITOR_MAX_PX);
    assert_eq!(scroll_top(&view, cx), 0., "ten rows fit: nothing to scroll");
    let many = format!("!{}", "line\n".repeat(40));
    draft(&view, cx, many.trim_end());
    assert_eq!(input(cx), EDITOR_MAX_PX);
    assert_eq!(scroll_top(&view, cx), 40. * 32. - EDITOR_MAX_PX);
    assert_eq!((editor_rows(18.6), editor_rows(20.)), (10, 9));
    // Mono is the wider face: the command takes more rows than its text
    // in the sans font, so the two fits above are told apart.
    assert!(
        fitted / editor_line(18.6) > sans / editor_line(20.),
        "mono {fitted} px, sans {sans} px"
    );
}

/// How far the text area scrolls down, in px (`scrollHeight -
/// clientHeight`): where a long wheel turn over it leaves it, the text
/// area's `scrollTop` then. The wheel is turned back up after.
fn scroll_top(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> f32 {
    let top = |cx: &mut VisualTestContext| {
        -f32::from(cx.read(|cx| view.read(cx).editor().read(cx).scroll_offset().y))
    };
    let wheel = |cx: &mut VisualTestContext, dy: f32| {
        let at = bounds(cx, "composer-input").center();
        cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        settle(cx);
    };
    wheel(cx, -100_000.);
    let end = top(cx);
    wheel(cx, 100_000.);
    assert_eq!(top(cx), 0., "and back to the first row");
    end
}

fn lines(n: usize) -> String {
    "line\n".repeat(n).trim_end().to_owned()
}

/// U21c2f: a `<textarea rows={1}>` with no padding (PromptInput.tsx:2221,
/// :2242) is one line box tall, 24 px at the default 14 px, in a frame of
/// `py-2` around the 32 px send button: 48 px and its border. (The box was
/// 40 px and the frame 56: gpui-component's medium input pads its rows by
/// 8 px above and below.) The text starts at the slot's left edge.
#[test]
fn the_one_row_text_area_has_no_padding() {
    let mut app = app();
    let (view, cx) = open(&mut app, 1400.);
    assert_eq!(input(cx), 24.);
    assert_eq!(input(cx), editor_line(14.));
    let frame = bounds(cx, "composer-frame");
    assert_eq!(frame.size.height, px(FRAME_ONE_ROW));
    // The 32 px send button is what holds the frame open, the one row
    // sitting on its bottom edge (`items-end`).
    let send = bounds(cx, "composer-send");
    let slot = bounds(cx, "composer-input");
    assert_eq!(send.size.height, px(32.));
    assert_eq!(slot.bottom(), send.bottom());
    assert_eq!(slot.top() - send.top(), px(8.));

    // The rows' text starts at the slot's edge and is as wide as the slot:
    // the input's own side padding hangs outside it.
    draft(&view, cx, "one\ntwo");
    let slot = bounds(cx, "composer-input");
    let text = cx
        .read(|cx| view.read(cx).editor().read(cx).text_bounds())
        .expect("the text is laid out");
    assert_eq!(text.left(), slot.left());
    assert_eq!(text.size.width, slot.size.width);
    assert_eq!(text.top(), slot.top());
    assert_eq!(text.size.height, slot.size.height);
    assert_eq!(EDITOR_PAD_X, 4.);

    // Two and three rows add a line box each to the frame, once the box is
    // taller than the button.
    assert_eq!(input(cx), 48.);
    let two = bounds(cx, "composer-frame").size.height;
    assert_eq!(two, px(FRAME_ONE_ROW + 16.));
    draft(&view, cx, "one\ntwo\nthree");
    assert_eq!(bounds(cx, "composer-frame").size.height, two + px(24.));
}

/// The frame around a one-row box: `py-2` and the 32 px send button, and
/// its 1 px border above and below.
const FRAME_ONE_ROW: f32 = 50.;

/// `Math.min(el.scrollHeight, DEFAULT_MAX_PX)` (PromptInput.tsx:426,
/// :847): the box grows by whole rows to 320 px, is 320 px exactly for
/// any draft taller than that, and scrolls: 13 rows of 24 px are 312 px at
/// the default 14 px and the 14th makes it 320, the last row cut mid-line
/// (U21c2f; it stopped at the last whole row under the cap).
#[test]
fn the_text_area_stops_growing_at_the_ts_s_320_px() {
    assert_eq!(EDITOR_MAX_PX, 320.);
    assert_eq!(
        [13., 14., 20., 19.6, 48.].map(editor_rows),
        [14, 13, 9, 9, 3]
    );
    // A whole row always, and rows that fit exactly are not capped.
    assert_eq!(editor_rows(200.), 1);
    assert_eq!(editor_line(19.), 32.);
    assert_eq!(editor_rows(19.), 10, "10 x 32 is 320 exactly");
    assert!(!editor_capped(10, 19.) && editor_capped(11, 19.));
    assert!(!editor_capped(13, 14.) && editor_capped(14, 14.));
    assert!(!editor_capped(0, 14.) && !editor_capped(1, 14.));
    assert_eq!(editor_rows(0.), 13);

    for (size, font) in [
        (ChatSize::default(), 14.),
        (text(20.), 20.),
        (text(48.), 48.),
    ] {
        let mut app = app();
        let (view, cx) = open(&mut app, 1400.);
        set_size(&view, cx, size);
        let (whole, line) = (editor_rows(font), editor_line(font));
        // The last whole row under the cap: the box is its rows, and
        // nothing scrolls.
        draft(&view, cx, &lines(whole));
        assert_eq!(input(cx), rows_px(whole, font), "at {font} px");
        assert!(input(cx) < EDITOR_MAX_PX);
        assert_eq!(scroll_top(&view, cx), 0.);
        // One row more: 320 px exactly, scrolled to the caret at the end
        // by the part of a row that does not fit.
        draft(&view, cx, &lines(whole + 1));
        assert_eq!(input(cx), EDITOR_MAX_PX, "at {font} px");
        let over = (whole + 1) as f32 * line - EDITOR_MAX_PX;
        assert!(over > 0. && over < line, "mid-row: {over} of {line}");
        assert_eq!(scroll_top(&view, cx), over, "at {font} px");
        // 40 rows: still 320 px, and `scrollHeight - clientHeight` to
        // scroll.
        draft(&view, cx, &lines(40));
        assert_eq!(input(cx), EDITOR_MAX_PX);
        assert_eq!(scroll_top(&view, cx), 40. * line - EDITOR_MAX_PX);
        // The frame is the box and `py-2`, and its border.
        assert_eq!(
            bounds(cx, "composer-frame").size.height,
            px(EDITOR_MAX_PX + FRAME_ONE_ROW - 32.)
        );
        // Back under the cap, the box is its rows again.
        draft(&view, cx, &lines(2));
        assert_eq!(input(cx), rows_px(2, font));
    }
    // The cap follows a size change with the draft in the box: 13 rows
    // are 312 px at 14 px, and over the cap at 48 px (three rows fit).
    let mut app = app();
    let (view, cx) = open(&mut app, 1400.);
    draft(&view, cx, &lines(13));
    assert_eq!(input(cx), rows_px(13, 14.));
    set_size(&view, cx, text(48.));
    assert_eq!(input(cx), EDITOR_MAX_PX);
    set_size(&view, cx, ChatSize::default());
    assert_eq!(input(cx), rows_px(13, 14.));
    draft(&view, cx, &lines(3));
    set_size(&view, cx, text(48.));
    assert_eq!(input(cx), rows_px(3, 48.));
}

/// A narrower window wraps a draft into more rows. When that takes it over
/// the 320 px from the last whole row under it, the box's own row count
/// does not change (13 rows either way), so gpui-component asks for no new
/// frame: the composer does, and the next frame draws the 320 px. And back.
#[test]
fn a_draft_that_a_narrower_window_wraps_over_the_cap_is_capped() {
    let mut app = app();
    let (view, cx) = open(&mut app, 1400.);
    // 12 short rows and one that fills most of the 768 px column.
    let long = format!("{}\n{}", lines(12), LONG.repeat(2).trim_end());
    draft(&view, cx, &long);
    assert_eq!(input(cx), rows_px(13, 14.));

    let notified = Rc::new(Cell::new(0));
    let n = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| n.set(n.get() + 1)));
    let draw = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    };
    cx.simulate_resize(size(px(420.), px(600.)));
    draw(cx);
    assert_eq!(notified.get(), 1, "the frame that wrapped it asks for one");
    draw(cx);
    assert_eq!(input(cx), EDITOR_MAX_PX);
    draw(cx);
    assert_eq!(notified.get(), 1, "and no frame after that");

    cx.simulate_resize(size(px(1400.), px(600.)));
    draw(cx);
    assert_eq!(notified.get(), 2);
    draw(cx);
    assert_eq!(input(cx), rows_px(13, 14.));
    draw(cx);
    assert_eq!(notified.get(), 2);
}
