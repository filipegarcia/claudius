//! The chat route mounts the bound session's prompt cards (U08a) as
//! ChatSurface does: the plan-mode banner above the transcript, the live
//! ask as its last item (T07b2b), the modal cards over the window (U21c2q),
//! and its Escape reaching them. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{FixturePromptSource, FixturePrompts, PromptSource};
use gpui::{
    Entity, KeyUpEvent, Keystroke, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;

fn open<'a>(
    app: &'a mut TestAppContext,
    kinds: &str,
) -> (
    Entity<Shell>,
    Arc<FixturePrompts>,
    &'a mut VisualTestContext,
) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let source = FixturePromptSource::new();
    let demo = source.session(ids::DEMO);
    assert!(samples::seed(&demo, kinds).is_empty());
    let prompts: Arc<dyn PromptSource> = source;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_prompt_source(prompts, cx);
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    (shell, demo, cx)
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

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

#[test]
fn the_chat_route_shows_the_permission_card_and_escape_denies_it() {
    let mut app = app();
    let (shell, demo, cx) = open(&mut app, "permission");
    assert!(drawn(cx, "transcript"));
    assert!(drawn(cx, "permission-modal"));
    // The card's layer is the window, the rails and the title bar
    // included, as the TS's `fixed inset-0` (U21c2q; it was the chat
    // pane).
    let pane = cx.debug_bounds("chat-session").expect("drawn");
    let backdrop = cx.debug_bounds("permission-backdrop").expect("drawn");
    let window = cx.update(|window, _| window.viewport_size());
    assert_eq!(
        backdrop,
        gpui::Bounds::new(gpui::point(px(0.), px(0.)), window)
    );
    assert!(pane.top() > px(0.) && pane.left() > px(0.), "{pane:?}");
    assert!(
        cx.read(|cx| shell.read(cx).chat_prompts(ids::DEMO))
            .is_some()
    );
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.simulate_keystrokes("escape");
    settle(cx);
    let posts = demo.posts();
    assert_eq!(posts.len(), 1);
    assert!(posts[0].0.ends_with("/permission"), "{posts:?}");
    assert!(
        posts[0].1.contains(r#""decision":{"kind":"deny"}"#),
        "{posts:?}"
    );
    assert!(!drawn(cx, "permission-modal"));
}

/// The live ask is the transcript's last item, after its rows
/// (MessageList's last row, T07b2b): in the scroller, not docked under it.
#[test]
fn the_banner_sits_above_the_transcript_and_the_live_ask_ends_it() {
    let mut app = app();
    let (shell, _, cx) = open(&mut app, "plan-mode,ask");
    let banner = cx.debug_bounds("plan-mode-banner").expect("drawn");
    let transcript = cx.debug_bounds("transcript").expect("drawn");
    let ask = cx.debug_bounds("ask-user-question-inline").expect("drawn");
    assert!(
        banner.bottom() <= transcript.top() + px(1.),
        "{banner:?} {transcript:?}"
    );
    assert!(
        ask.top() >= transcript.top() && ask.bottom() <= transcript.bottom(),
        "{ask:?} {transcript:?}"
    );
    let view = cx
        .read(|cx| shell.read(cx).chat_view(ids::DEMO))
        .expect("the transcript");
    let (rows, items) = view.read_with(cx, |v, _| {
        (v.transcript().rows.len(), v.list_state().item_count())
    });
    assert_eq!(items, rows + 1, "the ask follows the rows");
}

#[test]
fn another_tab_has_no_cards() {
    let mut app = app();
    let (shell, _, cx) = open(&mut app, "permission");
    assert!(drawn(cx, "permission-modal"));
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab(ids::HOOKS))
    });
    settle(cx);
    assert!(!drawn(cx, "permission-modal"));
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab(ids::DEMO))
    });
    settle(cx);
    assert!(drawn(cx, "permission-modal"));
}

/// What auto mode blocked (CC 2.1.347), docked over the composer, in the
/// main pane, the split and a pop-out.
#[test]
fn an_action_auto_mode_blocked_is_docked_over_the_composer_in_every_pane() {
    let app = app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let target = claudius_composer::fixture::FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let source = FixturePromptSource::new();
    let prompts: Arc<dyn PromptSource> = source.clone();
    // A window of its own handle: a pop-out leaves the shell's window.
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(gpui::WindowOptions::default(), cx, |window, cx| {
                gpui::AppContext::new(cx, |cx| {
                    let mut shell = Shell::with_transcripts(
                        data,
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        window,
                        cx,
                    );
                    shell.set_prompt_source(prompts, cx);
                    shell.set_composer_target(target, cx);
                    shell
                })
            })
        })
        .expect("the main window");
    let mut main = VisualTestContext::from_window(handle, &app);
    main.simulate_resize(size(px(1440.), px(900.)));
    settle(&mut main);
    let ids = main.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace().unwrap().id.clone();
        s.strip(&ws).unwrap().tabs().to_vec()
    });
    for id in &ids {
        source.session(id);
    }
    settle(&mut main);

    let ask = |id: &str, rule: &str| {
        let mut ask = samples::permission_bash(id);
        ask["nonBlocking"] = serde_json::json!(true);
        ask["suggestedRules"] = serde_json::json!([{"toolName": "Bash", "ruleContent": rule}]);
        ask
    };
    // Shows the card of `session` in `cx`'s window, over `composer`, and
    // allows it.
    let check =
        |cx: &mut VisualTestContext, session: &str, composer: &'static str, pane: &'static str| {
            let prompts = source.session(session);
            assert!(!drawn(cx, "permission-nonblocking-dock"), "{composer}");
            prompts.event(ask("nb1", &"x".repeat(200)));
            // No forced draw: the card asks for its own.
            cx.run_until_parked();
            let bounds = |cx: &mut VisualTestContext, s: &'static str| {
                cx.debug_bounds(s)
                    .unwrap_or_else(|| panic!("{s} is drawn ({composer})"))
            };
            let dock = bounds(cx, "permission-nonblocking-dock");
            let card = bounds(cx, "permission-nonblocking");
            let always = bounds(cx, "permission-nonblocking-always");
            let below = bounds(cx, composer);
            let pane = bounds(cx, pane);
            assert!(dock.bottom() <= below.top(), "{dock:?} over {below:?}");
            assert!(card.right() <= pane.right() && card.left() >= pane.left());
            assert!(always.right() <= card.right(), "{always:?} in {card:?}");
            assert!(always.bottom() <= card.bottom(), "{always:?} in {card:?}");
            let allow = bounds(cx, "permission-nonblocking-allow-once");
            cx.simulate_click(allow.center(), gpui::Modifiers::default());
            cx.run_until_parked();
            let posts = prompts.posts();
            assert_eq!(posts.len(), 1, "{composer}: {posts:?}");
            assert!(posts[0].0.ends_with("/permission"), "{posts:?}");
            assert!(posts[0].1.contains(r#""kind":"allow_once""#), "{posts:?}");
            assert!(!drawn(cx, "permission-nonblocking-dock"), "{composer}");
        };

    let bound = main.read(|cx| shell.read(cx).chat_tab()).unwrap();
    check(&mut main, &bound, "composer", "chat-session");
    // The card doesn't take the composer's keys.
    source.session(&bound).event(ask("nb2", "ls:*"));
    settle(&mut main);
    assert!(drawn(&mut main, "permission-nonblocking-dock"));
    let composer = main.read(|cx| shell.read(cx).composer()).unwrap();
    main.update(|window, cx| {
        composer.update(cx, |c, cx| c.append("still ", window, cx));
        let focus = gpui::Focusable::focus_handle(composer.read(cx), cx);
        window.focus(&focus, cx);
    });
    settle(&mut main);
    main.simulate_input("types");
    settle(&mut main);
    let text = main.read(|cx| composer.read(cx).model().value().to_owned());
    assert_eq!(text, "still types");

    let others: Vec<String> = ids.into_iter().filter(|id| *id != bound).collect();
    main.update(|window, cx| {
        shell.update(cx, |s, cx| {
            assert!(s.pop_out_session(&others[0], window, cx));
        })
    });
    settle(&mut main);
    let entry = main
        .read(|cx| shell.read(cx).detached_window(&others[0]).cloned())
        .unwrap();
    let mut child = VisualTestContext::from_window(entry.window, &app);
    child.simulate_resize(size(px(820.), px(900.)));
    settle(&mut child);
    check(
        &mut child,
        &others[0],
        "chat-window-composer",
        "chat-window-body",
    );

    // The main pane's own card is up, so the split is checked once it's gone.
    let allow = main
        .debug_bounds("permission-nonblocking-allow-once")
        .unwrap();
    main.simulate_click(allow.center(), gpui::Modifiers::default());
    settle(&mut main);
    main.update(|_, cx| shell.update(cx, |s, cx| s.open_in_split(&others[1], cx)));
    settle(&mut main);
    check(&mut main, &others[1], "split-composer-host", "split-pane");
}

/// GF347: macOS sends the repeats of a held Escape with `is_held: false`,
/// as `simulate_keystrokes` does.
#[test]
fn a_held_escape_answers_only_the_question_it_was_pressed_on() {
    let mut app = app();
    let (shell, demo, cx) = open(&mut app, "");
    let hold = |cx: &mut VisualTestContext| {
        for _ in 0..4 {
            cx.simulate_keystrokes("escape");
            settle(cx);
            cx.executor().advance_clock(Duration::from_millis(600));
        }
    };
    let release = |cx: &mut VisualTestContext| {
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("escape").unwrap(),
        });
        settle(cx);
    };
    for id in ["p1", "p2", "p3"] {
        demo.event(samples::permission_bash(id));
    }
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(500));
    hold(cx);
    assert_eq!(demo.posts().len(), 1, "{:?}", demo.posts());
    release(cx);
    hold(cx);
    assert_eq!(demo.posts().len(), 2, "a new press answers the next one");
    release(cx);

    // Pressed to close an overlay over the question.
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| s.toggle_cheatsheet(window, cx));
    });
    settle(cx);
    hold(cx);
    assert!(cx.read(|cx| shell.read(cx).overlay_kind().is_none()));
    assert_eq!(demo.posts().len(), 2, "the overlay's own Escape");
    release(cx);
    hold(cx);
    assert_eq!(demo.posts().len(), 3);

    // Still down when the next question comes.
    demo.event(samples::permission_bash("p4"));
    settle(cx);
    hold(cx);
    assert_eq!(demo.posts().len(), 3, "it came after the press");
    release(cx);
    hold(cx);
    assert_eq!(demo.posts().len(), 4);
}
