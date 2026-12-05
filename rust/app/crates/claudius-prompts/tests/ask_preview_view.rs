//! The AskUserQuestion HTML preview on screen (U08b), headless: the HTML
//! option draws as rich text (not its tags) on the light canvas, the
//! options keep their focus, picks and keys around it, and hostile markup
//! draws inert. A host stands in for the chat route, as in
//! `prompts_view.rs`. macOS (the CoreText text system). The native
//! layout itself (U08g / U08h) is `ask_preview_layout.rs`.

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::ask::{AskAnswer, format_ask_as_prompt, questions_of};
use claudius_prompts::target::samples;
use claudius_prompts::view::AskView;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers,
    ParentElement as _, Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext,
    Window, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

struct Host {
    prompts: ChatPrompts,
    focus: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_key_down(
                cx.listener(|this: &mut Host, e: &KeyDownEvent, window, cx| {
                    if this.prompts.key_down(e, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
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
    let (host, cx) = app.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Host {
            prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
            focus,
        }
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// A click just inside the preview's first line (the canvas's 12 px
/// padding, then a few pixels into the first glyphs).
fn click_first_line(cx: &mut VisualTestContext) {
    let b = cx.debug_bounds("ask-preview-html").expect("the preview");
    cx.simulate_click(
        point(b.origin.x + px(20.), b.origin.y + px(20.)),
        Modifiers::none(),
    );
    settle(cx);
}

fn posts(t: &FixturePrompts) -> Vec<(String, Value)> {
    t.posts()
        .into_iter()
        .map(|(url, body)| {
            let path = url
                .strip_prefix("/api/sessions/s1/")
                .unwrap_or(&url)
                .to_owned();
            (path, serde_json::from_str(&body).unwrap_or(Value::Null))
        })
        .collect()
}

fn inline_view(host: &Entity<Host>, cx: &mut VisualTestContext) -> Entity<AskView> {
    let p = cx.read(|cx| host.read(cx).prompts.clone());
    cx.read(|cx| p.inline.read(cx).view().cloned())
        .expect("the live ask")
}

/// The text the HTML preview draws (its plain copy).
fn rendered(view: &Entity<AskView>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        view.read(cx)
            .html_preview()
            .expect("an HTML preview")
            .text()
    })
}

/// How many times the view built its HTML preview.
fn builds(view: &Entity<AskView>, cx: &mut VisualTestContext) -> usize {
    cx.read(|cx| view.read(cx).html_preview().map_or(0, |p| p.builds()))
}

fn one_question(preview: &str) -> Value {
    json!({
        "type": "ask_user_question",
        "requestId": "a1",
        "toolUseId": "toolu_a1",
        "questions": [{
            "question": "Which?",
            "header": "Pick",
            "options": [
                { "label": "A", "description": "", "preview": preview },
                { "label": "B", "description": "" }
            ],
            "multiSelect": false
        }]
    })
}

#[test]
fn an_html_preview_draws_as_rich_text_not_tags() {
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_preview("a1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "ask-preview-html"));
    let view = inline_view(&host, cx);
    let text = rendered(&view, cx);
    for shown in [
        "Sessions table",
        "One row per session; the columns sort.",
        "Port the shell",
        "$1.24",
        "Query",
        "export function listSessions(cwd: string) {",
        "the docs",
    ] {
        assert!(text.contains(shown), "{shown:?} in {text:?}");
    }
    for hidden in ["<", ">", "style=", "border-collapse", "language-ts"] {
        assert!(!text.contains(hidden), "{hidden:?} in {text:?}");
    }
    // The canvas is wide enough for the table, and the pane scrolls rather
    // than squeezing it.
    let canvas = cx.debug_bounds("ask-preview-html").expect("drawn");
    assert!(canvas.size.width > px(300.), "{canvas:?}");
}

#[test]
fn the_preview_follows_hover_and_picks_and_rebuilds_only_on_change() {
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_preview("a1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let view = inline_view(&host, cx);
    let state = cx
        .read(|cx| view.read(cx).html_preview().map(|p| p.islands()[0].clone()))
        .unwrap();
    assert!(rendered(&view, cx).contains("Sessions table"));
    // Frames that change nothing don't rebuild it.
    let built = builds(&view, cx);
    settle(cx);
    assert_eq!(builds(&view, cx), built);
    // Hovering the second option shows its (HTML) preview in the same view.
    let b = cx.debug_bounds("ask-option-1").expect("drawn");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    settle(cx);
    assert_eq!(cx.read(|cx| view.read(cx).form().focused_option), 1);
    let text = rendered(&view, cx);
    assert!(
        text.contains("Fix CI") && !text.contains("Sessions table"),
        "{text:?}"
    );
    assert_eq!(builds(&view, cx), built + 1);
    // Back to the table: its text views are reused, not recreated.
    let b = cx.debug_bounds("ask-option-0").expect("drawn");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    settle(cx);
    let again = cx
        .read(|cx| view.read(cx).html_preview().map(|p| p.islands()[0].clone()))
        .unwrap();
    assert_eq!(again.entity_id(), state.entity_id());
    assert_eq!(builds(&view, cx), built + 2);
    let b = cx.debug_bounds("ask-option-1").expect("drawn");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    settle(cx);
    // A text preview: the monospaced box, not the canvas.
    click(cx, "ask-option-2");
    assert!(drawn(cx, "ask-preview-text"));
    assert!(!drawn(cx, "ask-preview-html"));
    // Back to the first: its preview again, and the pick submits as before.
    click(cx, "ask-option-0");
    assert!(drawn(cx, "ask-preview-html"));
    assert!(rendered(&view, cx).contains("Sessions table"));
    click(cx, "ask-submit");
    assert_eq!(
        posts(&t),
        [(
            "ask-answer".into(),
            json!({ "requestId": "a1", "answers": [{ "label": "Table" }] })
        )]
    );
}

#[test]
fn a_click_in_the_preview_leaves_the_modal_keys_and_options_alone() {
    let t = FixturePrompts::new("s1");
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let input = json!({ "questions": samples::ask_preview("old")["questions"].clone() });
    let p = cx.read(|cx| host.read(cx).prompts.clone());
    assert!(!cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx)));
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx);
    assert!(drawn(cx, "ask-backdrop"));
    // A click (and a drag-select) inside the preview neither closes the
    // modal nor takes its keys.
    click_first_line(cx);
    let b = cx.debug_bounds("ask-preview-html").expect("drawn");
    cx.simulate_mouse_down(
        point(b.origin.x + px(16.), b.origin.y + px(16.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(
        point(b.origin.x + px(200.), b.origin.y + px(60.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        point(b.origin.x + px(200.), b.origin.y + px(60.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    settle(cx);
    assert!(drawn(cx, "ask-backdrop"));
    cx.simulate_keystrokes("2");
    settle(cx);
    let modal = cx
        .read(|cx| p.overlays.read(cx).resurrected().cloned())
        .expect("still up");
    assert_eq!(cx.read(|cx| modal.read(cx).form().focused_option), 1);
    let text = rendered(&modal, cx);
    assert!(text.contains("Fix CI"), "{text:?}");
    cx.simulate_keystrokes("enter");
    settle(cx);
    let questions = questions_of(input.get("questions"));
    let answers = [AskAnswer {
        label: Some(Some("Cards".into())),
        ..Default::default()
    }];
    let prompt = format_ask_as_prompt(&questions, &answers);
    let sent = posts(&t);
    assert!(
        sent.iter().any(|(_, body)| body
            .as_object()
            .is_some_and(|m| m.values().any(|v| *v == json!(prompt)))),
        "{sent:?} carries {prompt:?}"
    );
    assert!(!drawn(cx, "ask-backdrop"));
}

#[test]
fn a_hostile_preview_draws_inert() {
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_hostile("a1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let view = inline_view(&host, cx);
    let text = rendered(&view, cx);
    for shown in [
        "Sign in",
        "[logo]",
        "Hover me: nothing runs.",
        "A javascript: link and another are text.",
        "Password",
        "\u{2611} Remember me",
        "A safe link opens in the browser.",
    ] {
        assert!(text.contains(shown), "{shown:?} in {text:?}");
    }
    // The inline SVG draws (as an image, its `onload` gone).
    assert!(drawn(cx, "ask-preview-svg-0"));
    let doc = cx.read(|cx| {
        let p = view.read(cx).html_preview().expect("built");
        let mut doc = String::new();
        p.tree().walk(&mut |n| {
            if let claudius_prompts::preview_layout::Node::Svg(s) = n {
                doc = s.doc.clone();
            }
        });
        doc
    });
    assert!(doc.contains("<circle") && !doc.contains("onload"), "{doc}");
    for gone in [
        "alert",
        "cookie",
        "display: none",
        "A hidden paragraph",
        "evil.example",
        "tracker.example",
        "<",
    ] {
        assert!(!text.contains(gone), "{gone:?} in {text:?}");
    }
    // Clicking around the preview opens nothing and answers nothing.
    click_first_line(cx);
    assert_eq!(cx.opened_url(), None);
    assert!(posts(&t).is_empty());
}

#[test]
fn a_javascript_link_is_text_and_a_web_link_opens_outside_the_app() {
    // The link fills the first line, so the click lands on it.
    let link = |href: &str| {
        format!("<p><a href=\"{href}\">Open the link that fills this first line</a></p>")
    };
    for (href, opened) in [
        ("javascript:alert(1)", None),
        ("  JaVaScRiPt:alert(1)", None),
        ("/settings", None),
        (
            "https://example.com/help",
            Some("https://example.com/help".to_owned()),
        ),
    ] {
        let t = FixturePrompts::new("s1");
        t.event(one_question(&link(href)));
        let mut app = app();
        let (host, cx) = open(&mut app, t.clone());
        let view = inline_view(&host, cx);
        assert!(rendered(&view, cx).contains("Open the link"));
        click_first_line(cx);
        assert_eq!(cx.opened_url(), opened, "{href}");
        // Still the card, nothing answered.
        assert!(drawn(cx, "ask-user-question-inline"));
        assert!(posts(&t).is_empty());
    }
}

#[test]
fn a_markup_free_preview_stays_the_text_box() {
    let t = FixturePrompts::new("s1");
    t.event(one_question("+---+\n| a |\n+---+"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "ask-preview-text"));
    assert!(!drawn(cx, "ask-preview-html"));
    let view = inline_view(&host, cx);
    assert!(cx.read(|cx| view.read(cx).html_preview().is_none()));
    assert_eq!(builds(&view, cx), 0);
}
