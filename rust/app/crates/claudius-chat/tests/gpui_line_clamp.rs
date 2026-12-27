//! U21j1: what GPUI's `line_clamp` does, pinned. The failed hook's reason
//! (`line-clamp-3`, SystemPill.tsx:330) was built on it; since U36c2b it is
//! `claudius_gpui_theme::clamp::clamped_text` in pre-wrap, and no site uses
//! GPUI's clamp (`claudius-gpui-theme/tests/line_clamp.rs`).
//!
//! Three facts about gpui-pre 0.3.12, each a minimal reproduction:
//!
//! 1. **The wrapped-line cache keys on the clamp** in the vendored
//!    gpui-pre, since U36c2k1b (a clamp decides which shaped clusters a
//!    wrapped line splits). Upstream, `shape_text` passes `line_clamp` to
//!    `LineLayoutCache::layout_wrapped_line`, whose key is `(text,
//!    font_size, runs, wrap_width)` (`line_layout.rs`): a line laid out
//!    under a clamp was handed back, with its wraps cut short, to the same
//!    text at the same width without one, and the text "opened" kept the
//!    clamped layout until a redraw of something else (a new width, a
//!    frame without that text). Test 1 checks it opens whole now.
//! 2. **A bare `line_clamp` only counts wraps**, not the text's own line
//!    breaks: six lines of text clamped to three are six lines tall.
//! 3. **With `text_ellipsis`** the text is cut first
//!    (`LineWrapper::truncate_wrapped_line`, which counts line breaks and
//!    wraps alike and ends in "\u{2026}"). The cut text is another string, so
//!    upstream's fact 1 never bit it: clamped is three lines, opened is all
//!    of them.
//!
//! So the reason clamped with `.line_clamp(3).text_ellipsis()`, never with
//! `line_clamp` alone; and even so its last line was GPUI's (filled with
//! the next line's text), not Chromium's. `clamped_text` shapes without a
//! clamp, so upstream's fact 1 can't reach it either. If a GPUI upgrade
//! makes test 2 fail, the clamp counts line breaks: delete that test;
//! nothing in the app depends on the old behaviour. If test 1 fails, the
//! wrapped-line cache lost the clamp from its key (U36c2k1b's patch,
//! `app/vendor/README.md`), which splits shaped clusters by it.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, div, px,
    size,
};
use gpui_apple::AppleTextSystem;

const LINE: f32 = 20.;

struct Probe {
    text: SharedString,
    clamp: bool,
    ellipsis: bool,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .debug_selector(|| "box".into())
                .w(px(300.))
                .text_size(px(12.))
                .line_height(px(LINE))
                .when(self.clamp, |d| d.line_clamp(3))
                .when(self.ellipsis, |d| d.text_ellipsis())
                .child(self.text.clone()),
        )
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

fn open<'a>(
    app: &'a mut TestAppContext,
    text: &str,
    clamp: bool,
    ellipsis: bool,
) -> (Entity<Probe>, &'a mut VisualTestContext) {
    let text = SharedString::from(text.to_owned());
    let (view, cx) = app.add_window_view(|_, _| Probe {
        text,
        clamp,
        ellipsis,
    });
    cx.simulate_resize(size(px(800.), px(2000.)));
    settle(cx);
    (view, cx)
}

fn height(cx: &mut VisualTestContext) -> Pixels {
    cx.debug_bounds("box").expect("the box").size.height
}

/// Clamps or opens the text; `ellipsis` is whether the clamp has one.
fn set(view: &Entity<Probe>, cx: &mut VisualTestContext, clamp: bool, ellipsis: bool) {
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.clamp = clamp;
            v.ellipsis = clamp && ellipsis;
            cx.notify();
        })
    });
    settle(cx);
}

fn lines(n: usize) -> Pixels {
    px(n as f32 * LINE)
}

/// One line of text that wraps well past three rows in the 300 px box.
fn long() -> String {
    "error: the hook could not find its token "
        .repeat(12)
        .trim_end()
        .to_owned()
}

#[test]
fn a_clamped_wrap_is_not_handed_back_to_the_same_text_without_the_clamp() {
    let text = long();
    let mut app = app();
    // Never clamped: all of its rows.
    let whole = {
        let (_, cx) = open(&mut app, &text, false, false);
        height(cx)
    };
    assert!(whole > lines(6), "the text wraps to {whole:?}");

    let (view, cx) = open(&mut app, &text, true, false);
    assert_eq!(height(cx), lines(3));
    // The clamp goes, the text and the width stay: all of its rows again.
    set(&view, cx, false, false);
    assert_eq!(
        height(cx),
        whole,
        "GPUI hands the clamped wrap back again: see this file's header"
    );
    set(&view, cx, true, false);
    assert_eq!(height(cx), lines(3), "and clamped again");
}

#[test]
fn a_bare_clamp_does_not_count_the_text_s_own_line_breaks() {
    let six = "one\ntwo\nthree\nfour\nfive\nsix";
    let mut app = app();
    let (_, cx) = open(&mut app, six, true, false);
    assert_eq!(
        height(cx),
        lines(6),
        "GPUI's clamp now counts line breaks: see this file's header"
    );
}

#[test]
fn a_clamp_with_an_ellipsis_cuts_the_text_and_opens_whole() {
    let mut app = app();
    for text in [
        long(),
        "one\ntwo\nthree\nfour\nfive\nsix".to_owned(),
        // A wrapped line, then more lines.
        format!("{}\nlast", long()),
    ] {
        let whole = {
            let (_, cx) = open(&mut app, &text, false, false);
            height(cx)
        };
        assert!(whole > lines(3));
        let (view, cx) = open(&mut app, &text, true, true);
        assert_eq!(height(cx), lines(3), "clamped: {text:?}");
        set(&view, cx, false, true);
        assert_eq!(height(cx), whole, "opened: {text:?}");
        set(&view, cx, true, true);
        assert_eq!(height(cx), lines(3), "and clamped again");
    }
    // Text that fits is left alone.
    let (view, cx) = open(&mut app, "one\ntwo", true, true);
    assert_eq!(height(cx), lines(2));
    set(&view, cx, false, true);
    assert_eq!(height(cx), lines(2));
}
