//! Slash commands typed in the chat route's composer, over the fixture
//! shell (U07d, U10c): `/help compact` and `/clear --help` open the help
//! overlay on that command's usage; `/compact --help` goes to the engine
//! instead; `/color red` recolours the prompt; a page command goes through
//! the shell's router; `/zen` and `/focus` set focus mode; `/theme light`
//! fixes the appearance; `/copy` puts the last response on the clipboard;
//! `/context`, `/skills` and `/diff` open their overlays (U10b1); an
//! overlay not built yet reaches its seam.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav::FocusLevel;
use claudius_app::overlays::OverlayKind;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::dispatch::SendFacts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget as _, SessionCall};
use claudius_gpui_theme::ThemeName;
use claudius_overlays::view::help::HelpContent;
use claudius_theme::prompt::PromptColor;
use gpui::{Entity, Focusable as _, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The fixture shell on its chat route, with a composer.
fn open(app: &mut TestAppContext) -> (Entity<Shell>, Arc<FixtureComposer>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx.clone(), cx));
    settle(cx);
    (shell, fx, cx)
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

/// Types `text` into the focused composer and sends it with the Send
/// button (a one-word command's Enter would take the picker's match).
fn send(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

fn help_topic(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Option<String>> {
    cx.read(|cx| {
        let v = shell.read(cx).help_overlay()?;
        match v.read(cx).content() {
            HelpContent::Commands(m) => Some(m.topic().map(str::to_owned)),
            HelpContent::Shortcuts(_) => None,
        }
    })
}

fn box_text(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        let c = shell.read(cx).composer().unwrap();
        c.read(cx).model().value().to_owned()
    })
}

#[test]
fn help_compact_opens_the_help_overlay_on_compact() {
    let mut app = app();
    let (shell, fx, cx) = open(&mut app);
    send(&shell, cx, "/help compact");
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Help)
    );
    assert_eq!(help_topic(&shell, cx), Some(Some("compact".into())));
    assert!(cx.debug_bounds("help-usage").is_some());
    assert_eq!(box_text(&shell, cx), "");
    assert!(
        !fx.calls()
            .iter()
            .any(|(_, c)| matches!(c, SessionCall::Send { .. })),
        "nothing went to the session"
    );
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    // A bare `/help` lists every command.
    send(&shell, cx, "/help");
    assert_eq!(help_topic(&shell, cx), Some(None));
}

#[test]
fn dash_dash_help_shows_a_claudius_commands_usage_and_forwards_an_sdk_one() {
    let mut app = app();
    let (shell, fx, cx) = open(&mut app);
    send(&shell, cx, "/clear --help");
    assert_eq!(help_topic(&shell, cx), Some(Some("clear".into())));
    assert!(
        !fx.calls()
            .iter()
            .any(|(_, c)| *c == SessionCall::CreateNewSession),
        "`/clear --help` doesn't clear"
    );
    cx.simulate_keystrokes("escape");
    settle(cx);
    send(&shell, cx, "/compact --help");
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    let slash = fx.calls().into_iter().find_map(|(_, c)| match c {
        SessionCall::Send { text, opts, .. } => Some((text, opts.as_slash_command)),
        _ => None,
    });
    assert_eq!(slash, Some(("/compact --help".into(), true)));
}

#[test]
fn color_red_recolours_the_prompt() {
    let mut app = app();
    let (shell, fx, cx) = open(&mut app);
    send(&shell, cx, "/color red");
    let color = cx.read(|cx| {
        let c = shell.read(cx).composer().unwrap();
        c.read(cx).model().prompt_color()
    });
    assert_eq!(color, Some(PromptColor::Red));
    assert!(fx.requests().iter().any(|(m, u, b)| m == "POST"
        && u.ends_with("/prompt-color")
        && b.as_deref() == Some("{\"color\":\"red\"}")));
    assert!(cx.debug_bounds("composer-frame").is_some());
}

#[test]
fn a_page_command_goes_through_the_router() {
    let mut app = app();
    let (shell, _fx, cx) = open(&mut app);
    send(&shell, cx, "/settings");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::Settings
    );
}

#[test]
fn zen_and_focus_set_focus_mode() {
    let mut app = app();
    let (shell, _fx, cx) = open(&mut app);
    let focus = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).state().focus());
    send(&shell, cx, "/zen");
    assert_eq!(focus(cx), FocusLevel::Zen);
    // From zen, `/zen` leaves it.
    send(&shell, cx, "/zen");
    assert_eq!(focus(cx), FocusLevel::Off);
    send(&shell, cx, "/focus focus");
    assert_eq!(focus(cx), FocusLevel::Focus);
    send(&shell, cx, "/focus");
    assert_eq!(focus(cx), FocusLevel::Zen);
}

#[test]
fn theme_light_fixes_the_appearance() {
    let mut app = app();
    let (shell, _fx, cx) = open(&mut app);
    send(&shell, cx, "/theme light");
    assert_eq!(cx.read(|cx| shell.read(cx).theme()), ThemeName::Light);
    assert_eq!(
        cx.read(|cx| shell
            .read(cx)
            .store()
            .get("claudius.theme")
            .map(str::to_owned)),
        Some("light".into())
    );
}

#[test]
fn bare_advisor_without_rail_card_is_a_noop() {
    let mut app = app();
    let (shell, _fx, cx) = open(&mut app);
    // A bare `/advisor` opens the rail card's picker (U09d); over the
    // fixture no card is mounted, so no one listens.
    send(&shell, cx, "/advisor");
    assert!(cx.read(|cx| shell.read(cx).slash_seams().is_empty()));
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    assert!(cx.debug_bounds("model-picker-panel").is_none());
}

/// `/context`, `/skill-doctor`, `/skills`, `/diff` (U10b1), `/status`,
/// `/rename`, `/worktrees`, `/output-style`, `/mobile` (U10d1), and `/cost`
/// (U10d2) open their overlays, no longer seams; Escape closes each.
#[test]
fn the_context_skills_and_diff_overlays_open() {
    let mut app = app();
    let (shell, _fx, cx) = open(&mut app);
    for (cmd, kind, sel) in [
        ("/context", OverlayKind::Context, "context-overlay"),
        ("/skill-doctor", OverlayKind::Context, "context-overlay"),
        ("/skills", OverlayKind::Skills, "skills-overlay"),
        ("/diff", OverlayKind::Diff, "diff-overlay"),
        ("/status", OverlayKind::Status, "status-overlay"),
        ("/rename", OverlayKind::Rename, "rename-overlay"),
        ("/worktrees", OverlayKind::Worktrees, "worktrees-overlay"),
        (
            "/output-style",
            OverlayKind::OutputStyle,
            "output-style-overlay",
        ),
        ("/mobile", OverlayKind::Mobile, "mobile-overlay"),
        ("/cost", OverlayKind::Cost, "cost-overlay"),
    ] {
        send(&shell, cx, cmd);
        assert_eq!(
            cx.read(|cx| shell.read(cx).overlay_kind()),
            Some(kind),
            "{cmd}"
        );
        assert!(cx.debug_bounds(sel).is_some(), "{cmd}");
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None, "{cmd}");
    }
    assert!(cx.read(|cx| shell.read(cx).slash_seams().is_empty()));
}

#[test]
fn copy_puts_the_last_response_on_the_clipboard() {
    let mut app = app();
    let (shell, fx, cx) = open(&mut app);
    let sid = cx.read(|cx| {
        let c = shell.read(cx).composer().unwrap();
        c.read(cx).model().session_id().map(str::to_owned)
    });
    let mut last = None;
    fx.read(&sid.expect("a bound session"), &mut |s| {
        last = SendFacts::of(s).last_assistant_text
    });
    let last = last.expect("the fixture's session has a response");
    assert!(!last.trim().is_empty());
    send(&shell, cx, "/copy");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(last));
    let toast = cx.read(|cx| {
        let c = shell.read(cx).composer().unwrap();
        c.read(cx).toast().map(str::to_owned)
    });
    assert_eq!(toast.as_deref(), Some("Copied last response"));
}

#[test]
fn help_shows_the_sessions_own_command_descriptions() {
    let mut app = app();
    let (shell, fx, cx) = open(&mut app);
    fx.set_sdk_commands(serde_json::json!([
        {"name": "deploy", "description": "Ships the build.", "argumentHint": "<env>"},
    ]));
    send(&shell, cx, "/help");
    let described = cx.read(|cx| {
        let v = shell.read(cx).help_overlay().expect("the help");
        match v.read(cx).content() {
            HelpContent::Commands(m) => m
                .all()
                .iter()
                .find(|c| c.name == "deploy")
                .map(|c| c.description.clone()),
            HelpContent::Shortcuts(_) => None,
        }
    });
    assert_eq!(described.as_deref(), Some("Ships the build."));
}
