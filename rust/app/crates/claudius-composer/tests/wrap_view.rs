//! U36c2k2: the composer soft-wraps a line where Chromium's `<textarea>`
//! does: after a space or a hyphen, and never after the `/` of a path or a
//! URL (`tests/fixtures/composer_wrap_golden.json`, recorded in headless
//! Chromium by `rust/scripts/composer-wrap-golden.mjs`: PromptInput.tsx's
//! text area at 14 px Geist, or Geist Mono at 0.93 of it in bash mode).
//!
//! gpui-base's input wrapped by `unicode_linebreak` (UAX #14 alone), which
//! breaks after a `/` before a letter: "Please read src/" | "view.rs" where
//! Chromium moves the path whole, "Please read " | "src/view.rs". It now
//! asks the vendored gpui-pre's `LineWrapper::break_opportunities`, Blink's
//! rule (U36c2k), as every other wrapped text in the app does.
//!
//! The comparison is about where a line may break, so each case is laid out
//! at the width Chromium's was: the composer's column is set so that its
//! input wraps at the case's width. (The input wraps gpui-base's
//! `RIGHT_MARGIN` short of its text area, where a `<textarea>` wraps at its
//! own width; the column is set to make up for it.)
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::{ThemeName, fonts};
use claudius_theme::chat::ChatSize;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::input::DisplayPoint;
use serde_json::Value;

/// gpui-base's `RIGHT_MARGIN` (`src/input/base/element.rs`): the input
/// wraps this much short of its text area unless it has a caller padding,
/// which the composer's hasn't.
const RIGHT_MARGIN: f32 = 10.;

fn golden() -> Value {
    serde_json::from_str(include_str!("fixtures/composer_wrap_golden.json"))
        .expect("the golden parses")
}

/// The app's root sets the page's Geist (claudius-app's `ui.rs`).
struct Host {
    composer: Entity<ComposerView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .font_family(fonts::SANS)
            .child(self.composer.clone())
    }
}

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

fn open(app: &mut TestAppContext) -> (Entity<ComposerView>, &mut VisualTestContext) {
    let fx = FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
    let target: Arc<dyn ComposerTarget> = fx;
    let (host, cx) = app.add_window_view(|window, cx| {
        let composer = cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx));
        Host { composer }
    });
    cx.simulate_resize(size(px(1400.), px(600.)));
    let view = cx.read(|cx| host.read(cx).composer.clone());
    view.update_in(cx, |v, window, cx| v.set_session(Some("s1"), window, cx));
    settle(cx);
    (view, cx)
}

/// The composer's drawn column (`composer-frame`) less its input's text
/// area: what the column is wider than the text.
fn chrome(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> f32 {
    let frame = cx
        .debug_bounds("composer-frame")
        .expect("the composer is drawn");
    f32::from(frame.size.width) - text_width(view, cx)
}

fn text_width(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> f32 {
    let text = cx
        .read(|cx| view.read(cx).editor().read(cx).text_bounds())
        .expect("the text is laid out");
    f32::from(text.size.width)
}

/// Where each of the input's visual rows starts in its one hard line.
fn row_starts(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Vec<usize> {
    cx.read(|cx| {
        let map = view.read(cx).editor().read(cx).display_map();
        (0..map.display_row_count())
            .map(|row| {
                let at = map.display_pos_to_buffer_pos(DisplayPoint::new(row, 0));
                assert_eq!(at.line, 0, "one hard line");
                at.col
            })
            .collect()
    })
}

/// Every golden case: the composer's rows start where Chromium's text
/// area's lines do, a path or a URL moving to the next line whole.
#[test]
fn the_composer_wraps_where_chromium_s_text_area_does() {
    let golden = golden();
    assert_eq!(golden["font_px"], 14);
    let cases = golden["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 6);
    let mut app = app();
    let (view, cx) = open(&mut app);
    // Every case's rows, natively and in Chromium, compared at the end so
    // a failure shows them all.
    let (mut got, mut chromium) = (Vec::new(), Vec::new());
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let text = case["text"].as_str().unwrap();
        let width = case["width"].as_f64().unwrap() as f32;
        let want: Vec<usize> = case["starts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as usize)
            .collect();
        view.update_in(cx, |v, window, cx| v.inject(text, window, cx));
        settle(cx);
        assert_eq!(
            cx.read(|cx| view.read(cx).model().is_bash_mode()),
            case["mono"].as_bool().unwrap(),
            "{name}: bash mode (Geist Mono) as recorded"
        );
        // The column that makes the input wrap at the case's width.
        let col = width + RIGHT_MARGIN + chrome(&view, cx);
        view.update(cx, |v, cx| {
            v.set_chat_size(
                ChatSize {
                    col_rem: Some(f64::from(col) / 16.),
                    col_full: false,
                    text_px: None,
                },
                cx,
            )
        });
        settle(cx);
        assert_eq!(
            text_width(&view, cx),
            width + RIGHT_MARGIN,
            "{name}: the input wraps at {width} px"
        );
        got.push((name, row_starts(&view, cx)));
        chromium.push((name, want));
    }
    assert_eq!(got, chromium);
}

/// The cases the fix is about, spelled out: the rows hold "src/view.rs",
/// "https://example.com/docs" and "/usr/local/etc/hosts" whole (UAX #14
/// alone broke after their last `/` before the width), and a hyphen or a
/// space still ends a row.
#[test]
fn a_path_or_a_url_keeps_together_and_a_hyphen_or_a_space_still_breaks() {
    let golden = golden();
    let rows = |name: &str| -> Vec<String> {
        let case = golden["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("case {name}"));
        let text = case["text"].as_str().unwrap();
        let starts: Vec<usize> = case["starts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as usize)
            .chain([text.len()])
            .collect();
        starts.windows(2).map(|w| text[w[0]..w[1]].into()).collect()
    };
    assert_eq!(rows("a_path_moves_whole"), ["Please read ", "src/view.rs"]);
    assert_eq!(
        rows("a_url_moves_whole"),
        ["Open ", "https://example.com/docs"]
    );
    assert_eq!(
        rows("a_bash_path_moves_whole"),
        ["!cat ", "/usr/local/etc/hosts"]
    );
    assert_eq!(
        rows("a_path_breaks_after_a_hyphen"),
        ["Edit crates/claudius-", "composer"]
    );
    assert_eq!(
        rows("words_break_after_a_space"),
        ["cd src/app && ", "ls -la"]
    );
    assert_eq!(
        rows("a_long_path_breaks_where_the_line_is_full"),
        [
            "Open ",
            "/Users/me/Projects/claudius/rust/app/crates",
            "/claudius-composer/src/view.rs and fix it"
        ]
    );
}
