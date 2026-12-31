//! I45b: the plan approval overlay's preview is `<Markdown math>{draft}`
//! (PlanOverlay.tsx:151), inside `MarkdownErrorBoundary`. A plan markdown-rs
//! panics on (I45: gpui-base shows it as it is) gets the boundary's note
//! under it, as the transcript's reply does; a plan that parses gets none,
//! nor do the texts PR #267 fixed (I45a).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::view::PlanView;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Bounds, Context, Entity, IntoElement, ParentElement as _, Pixels, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// A plan markdown-rs panics on even with PR #267: a link definition, then
/// a line markdown-rs takes for an empty item and a setext heading under it
/// ("Cannot push to non-parent"; claudius-chat's markdown_panic.rs).
const PANICKING: &str = "# Plan\n\n[a]: b\n- \na\n=";

/// A numbered step whose diff lines aren't indented: markdown-rs 1.0.0
/// panicked on it, PR #267 parses it (I45a).
const FORMATTED_NOW: &str = "# Plan\n\n1. Apply this:\n\n   ```diff\n- a\n+ b\n   ```";

/// The chat route's pane: the modal layer over it.
struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .child(self.prompts.overlays.clone())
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

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// The overlay over a pending plan `md`, in a window tall enough that the
/// preview's `max-h` never cuts it.
fn open<'a>(app: &'a mut TestAppContext, md: &str) -> (Entity<Host>, &'a mut VisualTestContext) {
    let fixture = FixturePrompts::new("s1");
    fixture.update(|s| s.permission_mode = Some(json!("plan")));
    fixture.event(json!({
        "type": "plan_approval_request",
        "requestId": "req-plan-i45b",
        "toolUseId": "toolu_plan_i45b",
        "plan": md,
    }));
    let target: Arc<dyn PromptTarget> = fixture;
    let (host, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    cx.simulate_resize(size(px(1280.), px(6000.)));
    settle(cx);
    (host, cx)
}

fn plan_view(host: &Entity<Host>, cx: &mut VisualTestContext) -> Entity<PlanView> {
    cx.read(|cx| {
        let plan = host.read(cx).prompts.overlays.read(cx).plan().cloned();
        plan.expect("the plan shows")
    })
}

/// Whether the preview's state says markdown-rs failed on it, and the text
/// it shows (its plain copy, without the line break after its last block).
fn preview(host: &Entity<Host>, cx: &mut VisualTestContext) -> (bool, String) {
    let view = plan_view(host, cx);
    cx.read(|cx| {
        let state = view.read(cx).preview_text().expect("the preview is drawn");
        let s = state.read(cx);
        let shown = s.rendered_text().as_str().trim_end_matches('\n').to_owned();
        (s.parse_failed(), shown)
    })
}

/// A plan markdown-rs panics on: the text as it is, the note under it, at
/// the boundary's `mt-1` on the preview's `leading-7` line.
#[test]
fn a_plan_the_parser_panics_on_is_its_text_and_the_note() {
    let mut app = app();
    let (host, cx) = open(&mut app, PANICKING);
    let (failed, shown) = preview(&host, cx);
    assert!(failed);
    assert_eq!(shown, PANICKING);
    let fallback = bounds(cx, "markdown-plain-fallback");
    let note = bounds(cx, "markdown-plain-fallback-note");
    let preview = bounds(cx, "plan-overlay-preview");
    // `px-4 py-4` around it, the note last.
    assert_eq!(fallback.top(), preview.top() + px(16.));
    assert_eq!(fallback.bottom(), preview.bottom() - px(16.));
    assert_eq!(note.bottom(), fallback.bottom());
    assert_eq!(note.size.height, px(PlanView::LEADING));
    // The text's lines above the 4 px margin: the draft's six, at 28 px.
    assert_eq!(
        note.top() - px(4.) - fallback.top(),
        px(6. * PlanView::LEADING)
    );
    assert_eq!(
        PlanView::UNFORMATTABLE_NOTE,
        "Shown as plain text: this message couldn't be formatted."
    );
}

/// A plan that parses has no note, nor one PR #267 fixed (I45a).
#[test]
fn a_plan_that_parses_has_no_note() {
    for md in ["# Plan\n\n1. Read the file.\n2. **Fix** it.", FORMATTED_NOW] {
        let mut app = app();
        let (host, cx) = open(&mut app, md);
        let (failed, _) = preview(&host, cx);
        assert!(!failed, "{md:?}");
        assert!(cx.debug_bounds("plan-overlay-preview").is_some());
        assert!(
            cx.debug_bounds("markdown-plain-fallback").is_none(),
            "{md:?}"
        );
    }
}

/// A large plan (past 4 KB gpui-base parses it on its background parser):
/// the note comes with the parse.
#[test]
fn a_large_plan_the_parser_panics_on_gets_the_note_from_the_background_parse() {
    let md = format!("{}\n\n{PANICKING}", "A step of the plan. ".repeat(250));
    assert!(md.len() > 4096);
    let mut app = app();
    let (host, cx) = open(&mut app, &md);
    let (failed, shown) = preview(&host, cx);
    assert!(failed);
    assert_eq!(shown, md);
    assert!(cx.debug_bounds("markdown-plain-fallback").is_some());
}

/// Text too deep or too costly to parse shows as it is, with its own note
/// (`isMarkdownTooDeep`, `isMarkdownTooCostly`); the shared passes run on
/// the rest.
#[test]
fn a_plan_too_deep_or_costly_to_parse_shows_plain() {
    for md in ["> ".repeat(20_000), "*a_".repeat(2000)] {
        let mut app = app();
        let (_, cx) = open(&mut app, &md);
        assert!(cx.debug_bounds("markdown-plain-fallback").is_some());
    }
    let mut app = app();
    let (host, cx) = open(&mut app, "3~5 days, 7~10 days in __init__.py");
    let (_, shown) = preview(&host, cx);
    assert!(
        shown.contains("3~5 days, 7~10 days in __init__.py"),
        "{shown:?}"
    );
}
