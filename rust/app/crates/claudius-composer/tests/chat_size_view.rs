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
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::ThemeName;
use claudius_theme::chat::ChatSize;
use gpui::{Bounds, Entity, Pixels, TestAppContext, TestDispatcher, VisualTestContext, px, size};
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
    ChatSize { col_rem, text_px }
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
/// box grows with them. (The size is set before the draft: the text area
/// wraps again only when its text changes, see U21c2e.)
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
