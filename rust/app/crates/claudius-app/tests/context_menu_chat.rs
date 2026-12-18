//! Context menu chat moves (U18c2): `claudius_app::init` enables
//! `Host { chat: true }`, "Append Selection to Current Chat" appends to the
//! active composer with `\n` semantics, and "Start New Chat With …" /
//! Quick Actions create a new session with `initialDraftText`.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_composer::fixture::FixtureComposer;
use claudius_context_menu::native::{self, AppendToComposer, StartNewChatWithText};
use claudius_context_menu::rules::{EXPLAIN_TEMPLATE, Host, SUMMARIZE_TEMPLATE, Target, build};
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

fn open(app: &mut TestAppContext) -> (FixtureShellData, Entity<Shell>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let data: Arc<dyn ShellData> = Arc::new(fixture.clone());
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    settle(cx);
    (fixture, shell, cx)
}

fn composer_value(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        shell
            .read(cx)
            .composer()
            .expect("the composer")
            .read(cx)
            .model()
            .value()
            .to_owned()
    })
}

#[test]
fn init_enables_context_menu_chat_host() {
    let mut app = app();
    let (_, _, cx) = open(&mut app);
    let host = cx.read(native::host);
    assert_eq!(host, Host { chat: true });

    let entries = build(&Target::selection("hello"), host);
    let labels: Vec<&str> = entries.iter().map(|e| e.label()).collect();
    assert!(labels.contains(&"Start New Chat With \"hello\""));
    assert!(labels.contains(&"Append Selection to Current Chat"));
    assert!(labels.contains(&"Quick Actions"));
}

#[test]
fn append_to_composer_action_joins_with_newline_rules_and_ignores_off_chat() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);

    // Empty draft: no leading newline.
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(AppendToComposer {
                text: "first snippet".into(),
            }),
            cx,
        );
    });
    settle(cx);
    assert_eq!(composer_value(&shell, cx), "first snippet");

    // Non-empty without trailing newline: inserts `\n`.
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(AppendToComposer {
                text: "second snippet".into(),
            }),
            cx,
        );
    });
    settle(cx);
    assert_eq!(composer_value(&shell, cx), "first snippet\nsecond snippet");

    // Draft already ending with `\n`: does not double `\n`.
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("composer");
        c.update(cx, |c, cx| c.inject("line one\n", window, cx));
    });
    settle(cx);
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(AppendToComposer {
                text: "line two".into(),
            }),
            cx,
        );
    });
    settle(cx);
    assert_eq!(composer_value(&shell, cx), "line one\nline two");

    // Off the chat route: leaving chat clears the composer and append is a no-op.
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(W1, WorkspacePage::Git), cx)
    });
    settle(cx);
    assert_eq!(composer_value(&shell, cx), "");
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(AppendToComposer {
                text: "ignored".into(),
            }),
            cx,
        );
    });
    settle(cx);
    assert_eq!(composer_value(&shell, cx), "");
}

#[test]
fn start_new_chat_with_text_and_quick_actions_create_sessions_with_initial_draft() {
    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    assert_eq!(
        cx.read(|cx| shell.read(cx).chat_tab()).as_deref(),
        Some(ids::DEMO)
    );

    // "Start New Chat With …"
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(StartNewChatWithText {
                text: "selected text".into(),
            }),
            cx,
        );
    });
    settle(cx);
    let s1 = cx
        .read(|cx| shell.read(cx).chat_tab())
        .expect("new session bound");
    assert_ne!(s1, ids::DEMO);
    assert_eq!(fixture.initial_draft(&s1).as_deref(), Some("selected text"));

    // Quick Action: Explain This
    let explain = format!("{EXPLAIN_TEMPLATE}selected text");
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(StartNewChatWithText {
                text: explain.clone(),
            }),
            cx,
        );
    });
    settle(cx);
    let s2 = cx
        .read(|cx| shell.read(cx).chat_tab())
        .expect("explain session bound");
    assert_ne!(s2, s1);
    assert_eq!(
        fixture.initial_draft(&s2).as_deref(),
        Some(explain.as_str())
    );

    // Quick Action: Summarize This from a non-chat page navigates back to Chat.
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(W1, WorkspacePage::Git), cx)
    });
    settle(cx);
    let summarize = format!("{SUMMARIZE_TEMPLATE}from git");
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(StartNewChatWithText {
                text: summarize.clone(),
            }),
            cx,
        );
    });
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).state().on_chat()));
    let s3 = cx
        .read(|cx| shell.read(cx).chat_tab())
        .expect("summarize session bound");
    assert_ne!(s3, s2);
    assert_eq!(
        fixture.initial_draft(&s3).as_deref(),
        Some(summarize.as_str())
    );
}
