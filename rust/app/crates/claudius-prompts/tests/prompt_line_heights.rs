//! Headless layout checks for the ask card's lines and the permission /
//! elicitation descriptions against Chromium's Tailwind CSS v4 line heights
//! (U21c2u). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Context, Entity, IntoElement, Modifiers, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(self.prompts.banner.clone())
            .child(div().flex_1())
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(
    app: &mut TestAppContext,
    fixture: Arc<FixturePrompts>,
) -> (Entity<Host>, &mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let target: Arc<dyn PromptTarget> = fixture;
    let (host, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    settle(cx);
    (host, cx)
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

fn height(cx: &mut VisualTestContext, selector: &'static str) -> f32 {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    f32::from(b.size.height)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn assert_px(selector: &str, actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 0.05,
        "{selector}: expected {expected} px, got {actual} px"
    );
}

#[test]
fn ask_question_intro_options_and_other_header_match_chromium_line_heights() {
    let t = FixturePrompts::new("s1");
    t.event(json!({
        "type": "ask_user_question",
        "requestId": "ask-lh",
        "toolUseId": "toolu_ask-lh",
        "questions": [{
            "header": "Database",
            "question": "Line one\nLine two\nLine three\nLine four",
            "multiSelect": true,
            "options": [
                {
                    "label": "SQLite",
                    "description": "First\nSecond\nThird\nFourth",
                },
                {
                    "label": "Postgres",
                    "description": "Shared server",
                }
            ]
        }]
    }));
    let mut app = app();
    let (_, cx) = open(&mut app, t);

    // Header & footer (`text-xs` -> 16 px).
    assert_px("ask-position", height(cx, "ask-position"), 16.0);
    assert_px("ask-hint", height(cx, "ask-hint"), 16.0);

    // Intro:
    // - `ask-question-header`: `text-[10px]` -> 15 px
    // - `ask-question`: `text-sm font-medium leading-snug` -> 19.25 px (snaps to 19.0 px
    //   on GPUI's 2x device-pixel grid; 4 lines = 76 px, vs 80 px for 20 px and 90 px for
    //   GPUI's default 22.5 px)
    // - `ask-multiselect-hint`: `text-[11px]` -> 16.5 px
    assert_px(
        "ask-question-header",
        height(cx, "ask-question-header"),
        15.0,
    );
    assert_px("ask-question (4 lines)", height(cx, "ask-question"), 76.0);
    assert_px(
        "ask-multiselect-hint",
        height(cx, "ask-multiselect-hint"),
        16.5,
    );

    // Option rows:
    // - label: `text-sm` -> 20 px
    // - description: `text-[11px] leading-snug` -> 15.125 px (snaps to 15.0 px on GPUI's
    //   2x device-pixel grid; 4 lines = 60 px, vs 66 px for 16.5 px and 90 px for default)
    // - `<kbd>`: `text-[10px]` (15 px) + `border` (2 px) = 17 px
    assert_px("ask-option-label-0", height(cx, "ask-option-label-0"), 20.0);
    assert_px(
        "ask-option-description-0 (4 lines)",
        height(cx, "ask-option-description-0"),
        60.0,
    );
    assert_px(
        "ask-option-description-1",
        height(cx, "ask-option-description-1"),
        15.0,
    );
    assert_px("ask-option-kbd-0", height(cx, "ask-option-kbd-0"), 17.0);

    // "Other" row: `text-sm` (20 px), `text-[11px] leading-snug` (15.125 -> 15 px).
    assert_px(
        "ask-option-other-label",
        height(cx, "ask-option-other-label"),
        20.0,
    );
    assert_px(
        "ask-option-other-description",
        height(cx, "ask-option-other-description"),
        15.0,
    );

    // Open the right-hand "Your answer" pane: icon (12 px) + `text-[10px]` (15 px) -> 15 px row.
    click(cx, "ask-option-other");
    assert_px("ask-other-header", height(cx, "ask-other-header"), 15.0);
}

#[test]
fn ask_preview_pane_chrome_and_text_pre_match_chromium_line_heights() {
    let t = FixturePrompts::new("s1");
    t.event(json!({
        "type": "ask_user_question",
        "requestId": "ask-preview-lh",
        "toolUseId": "toolu_ask-preview-lh",
        "questions": [{
            "header": "Layout",
            "question": "Pick a layout",
            "multiSelect": false,
            "options": [
                {
                    "label": "Empty",
                    "description": "No preview",
                },
                {
                    "label": "Plain",
                    "description": "ASCII preview",
                    "preview": "line one\nline two",
                }
            ]
        }]
    }));
    let mut app = app();
    let (_, cx) = open(&mut app, t);

    // Initially focused option has no preview:
    // - Preview header (`text-[10px]` -> 15 px)
    // - Empty state (`text-[11px]` -> 16.5 px)
    assert_px("ask-preview-label", height(cx, "ask-preview-label"), 15.0);
    assert_px("ask-preview-empty", height(cx, "ask-preview-empty"), 16.5);

    // Switching to the plain-text preview option:
    // - Plain-text `<pre>` line (`text-[12px] leading-relaxed` -> 19.5 px).
    click(cx, "ask-option-1");
    assert_px(
        "ask-preview-text-line-0",
        height(cx, "ask-preview-text-line-0"),
        19.5,
    );
}

#[test]
fn permission_and_elicitation_descriptions_are_16px() {
    // Permission card description (`mt-1 text-xs` -> 16 px).
    {
        let t = FixturePrompts::new("s1");
        t.event(json!({
            "type": "permission_request",
            "requestId": "perm-lh",
            "toolName": "Bash",
            "title": "Run a shell command",
            "description": "Checks repository status",
            "input": { "command": "git status" }
        }));
        let mut app = app();
        let (_, cx) = open(&mut app, t);
        assert_px(
            "permission-description",
            height(cx, "permission-description"),
            16.0,
        );
    }

    // Elicitation card description (`mt-1 text-xs` -> 16 px).
    {
        let t = FixturePrompts::new("s1");
        t.event(json!({
            "type": "mcp_elicitation_request",
            "requestId": "elicit-lh",
            "serverName": "github",
            "mode": "form",
            "title": "Sign in to GitHub",
            "description": "Needed to read pull requests",
            "message": "Enter your token",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "token": { "type": "string", "title": "Token" }
                }
            }
        }));
        let mut app = app();
        let (_, cx) = open(&mut app, t);
        assert_px(
            "mcp-elicitation-description",
            height(cx, "mcp-elicitation-description"),
            16.0,
        );
    }
}
