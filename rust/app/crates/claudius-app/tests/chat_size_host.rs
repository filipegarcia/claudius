//! U21c2, `cc-parity-2.1.300-plan-chat-size`: the shell hands the chat
//! what Settings → Chat size saved (`claudius.chatColRem` /
//! `claudius.chatTextPx`, `lib/client/chat-size.ts`), so the transcript's
//! rows and plan preview, the plan approval overlay and the composer read
//! the one value
//! the Settings page shows. What they draw at each size is tested in
//! `claudius-chat/tests/plan_chat_size.rs` and
//! `claudius-prompts/tests/plan_chat_size.rs`.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::settings::SettingsEvent;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts, ids};
use claudius_chat::script::Script;
use claudius_composer::ComposerTarget;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::{FixturePromptSource, PromptSource};
use claudius_settings::fixture::FixtureSettingsData;
use claudius_theme::chat::ChatSize;
use gpui::{Entity, Pixels, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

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

/// The spec's plan, long enough to wrap.
fn plan() -> String {
    "Move `readSettings` into `lib/server/settings-io.ts` and keep the old export for a release. "
        .repeat(12)
}

/// The shell over the fixture: the demo session holds the spec's
/// ExitPlanMode call and its pending approval (spec :126-142), the store
/// holds `saved`, and the Settings page is mounted.
fn open<'a>(
    app: &'a mut TestAppContext,
    saved: &[(&str, &str)],
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let mut s = Script::new(ids::DEMO, DEMO_START_MS);
    s.ready().replay_done();
    s.user("Plan how to split the settings loader.");
    s.tool(
        "msg_1",
        "toolu_plan_300",
        "ExitPlanMode",
        json!({"plan": plan()}),
    );
    let src = FixtureTranscripts::new();
    src.insert(ids::DEMO, &s.lines());
    let src = Arc::new(src);
    let composer: Arc<dyn ComposerTarget> = FixtureComposer::new(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let mut store = LocalStore::in_memory();
    for (k, v) in saved {
        store.set(k, v);
    }
    let prompts = FixturePromptSource::new();
    prompts.session(ids::DEMO).event(json!({
        "type": "plan_approval_request",
        "requestId": "req-plan-300",
        "toolUseId": "toolu_plan_300",
        "plan": plan(),
    }));
    let prompts: Arc<dyn PromptSource> = prompts;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        );
        shell.set_prompt_source(prompts, cx);
        shell.set_composer_target(composer, cx);
        shell.set_settings_data(
            Arc::new(FixtureSettingsData::demo()),
            "/Users/demo/src/claudius".into(),
            cx,
        );
        shell
    });
    cx.simulate_resize(size(px(1440.), px(3000.)));
    settle(cx);
    (shell, cx)
}

/// The chat size the transcript, the plan overlay and the composer hold.
fn sizes(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (ChatSize, ChatSize, ChatSize) {
    cx.read(|cx| {
        let s = shell.read(cx);
        let tab = s.chat_tab().expect("the chat route");
        let rows = s.chat_view(&tab).expect("its transcript").read(cx);
        let prompts = s.chat_prompts(&tab).expect("its prompt cards");
        let plan = prompts.overlays.read(cx).plan().cloned();
        (
            rows.chat_size(),
            plan.expect("the plan overlay").read(cx).chat_size(),
            s.composer().expect("the composer").read(cx).chat_size(),
        )
    })
}

fn preview_height(cx: &mut VisualTestContext) -> Pixels {
    cx.debug_bounds("plan-overlay-preview")
        .expect("the plan overlay's preview is drawn")
        .size
        .height
}

/// The transcript's column and the composer's box start at the same x
/// and are equally wide (`max-w-[var(--chat-col)]`, MessageList.tsx:633
/// and PromptInput.tsx:1971): that width.
fn aligned(cx: &mut VisualTestContext) -> Pixels {
    let reply = cx.debug_bounds("assistant-message").expect("the reply");
    let frame = cx.debug_bounds("composer-frame").expect("the composer");
    assert_eq!(reply.left(), frame.left());
    assert_eq!(reply.size.width, frame.size.width);
    frame.size.width
}

fn size_of(col_rem: Option<f64>, text_px: Option<f64>) -> ChatSize {
    ChatSize {
        col_rem,
        col_full: false,
        text_px,
    }
}

#[test]
fn nothing_saved_is_the_automatic_size() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    let auto = ChatSize::default();
    assert_eq!(sizes(&shell, cx), (auto, auto, auto));
}

#[test]
fn the_saved_size_reaches_the_rows_and_the_plan_overlay() {
    let mut app = app();
    let (shell, cx) = open(
        &mut app,
        &[("claudius.chatTextPx", "20"), ("claudius.chatColRem", "40")],
    );
    let saved = size_of(Some(40.), Some(20.));
    assert_eq!(sizes(&shell, cx), (saved, saved, saved));
}

/// The stored values are read as `readSnapshot` reads `localStorage`
/// (`lib/client/chat-size.ts`:57-80): clamped to `CHAT_SIZE_BOUNDS`
/// (36-400 rem, 13-48 px), and "auto" when they are `""` (what the page
/// writes for automatic) or `Number()` makes nothing finite of them.
///
/// U21c2d: `Number()`, not a decimal parse. Blank text is 0, so the
/// minimum; hex, binary and exponents are numbers; `Infinity` and a number
/// with a unit are not.
#[test]
fn the_saved_size_is_clamped_and_an_unreadable_one_is_automatic() {
    for (text, col, want) in [
        ("5", "10", size_of(Some(36.), Some(13.))),
        ("90", "900", size_of(Some(400.), Some(48.))),
        ("", "", ChatSize::default()),
        ("large", "wide", ChatSize::default()),
        ("17", "", size_of(None, Some(17.))),
        // `Number(" ")` is 0: the minimum, not automatic.
        (" ", "\t\n", size_of(Some(36.), Some(13.))),
        ("0x14", "0b101000", size_of(Some(40.), Some(20.))),
        ("2e1", "4e1", size_of(Some(40.), Some(20.))),
        (" 20 ", "\n40\n", size_of(Some(40.), Some(20.))),
        ("17.5", "40.25", size_of(Some(40.25), Some(17.5))),
        ("Infinity", "-Infinity", ChatSize::default()),
        ("20px", "40rem", ChatSize::default()),
        ("NaN", "1_0", ChatSize::default()),
        // What a decimal parse reads and `Number()` does not.
        ("inf", "nan", ChatSize::default()),
        ("-1", "-0", size_of(Some(36.), Some(13.))),
        // A value an `f32` cannot hold exactly comes through as written.
        ("17.3", "40.1", size_of(Some(40.1), Some(17.3))),
    ] {
        let mut app = app();
        let (shell, cx) = open(
            &mut app,
            &[("claudius.chatTextPx", text), ("claudius.chatColRem", col)],
        );
        assert_eq!(
            sizes(&shell, cx),
            (want, want, want),
            "text {text:?}, col {col:?}"
        );
    }
}

/// The Settings page's sliders and its Auto button emit
/// `SettingsEvent::ChatSize`; the open chat follows at once, and the store
/// keeps the value.
#[test]
fn a_change_on_the_settings_page_reaches_the_open_chat() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    let auto = preview_height(cx);
    assert_eq!(aligned(cx), px(768.));
    let emit = |cx: &mut VisualTestContext, col: Option<f32>, text: Option<f32>| {
        cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
        let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned());
        let screen = screen.expect("the Settings page");
        cx.update(|_, cx| {
            screen.update(cx, |_, cx| cx.emit(SettingsEvent::ChatSize { col, text }))
        });
        settle(cx);
    };

    emit(cx, None, Some(20.));
    let large = size_of(None, Some(20.));
    assert_eq!(sizes(&shell, cx), (large, large, large));
    assert_eq!(
        cx.read(|cx| shell
            .read(cx)
            .store()
            .get("claudius.chatTextPx")
            .map(str::to_owned)),
        Some("20".to_owned())
    );
    assert!(
        preview_height(cx) > auto,
        "the preview's text grew and wraps into more lines"
    );

    emit(cx, Some(40.), Some(20.));
    let both = size_of(Some(40.), Some(20.));
    assert_eq!(sizes(&shell, cx), (both, both, both));
    assert_eq!(aligned(cx), px(640.));

    // "Auto".
    emit(cx, None, None);
    assert_eq!(
        sizes(&shell, cx),
        (
            ChatSize::default(),
            ChatSize::default(),
            ChatSize::default()
        )
    );
    assert_eq!(preview_height(cx), auto);
    assert_eq!(aligned(cx), px(768.));
}

/// U21c2a: the inline ask's column (`InlineAsk` / `AskView`) receives the
/// shell's saved and live-updated `ChatSize` via `sync_chat_prompts`.
#[test]
fn inline_ask_follows_the_saved_and_updated_column_width() {
    let mut app = app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let mut s = Script::new(ids::DEMO, DEMO_START_MS);
    s.ready().replay_done();
    s.user("Ask me a question.");
    let src = FixtureTranscripts::new();
    src.insert(ids::DEMO, &s.lines());
    let src = Arc::new(src);
    let composer: Arc<dyn ComposerTarget> = FixtureComposer::new(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let mut store = LocalStore::in_memory();
    store.set("claudius.chatColRem", "40");
    let prompts = FixturePromptSource::new();
    prompts.session(ids::DEMO).event(json!({
        "type": "ask_user_question",
        "requestId": "req-ask-u21c2a",
        "toolUseId": "toolu_ask_u21c2a",
        "questions": [{
            "question": "Which layout?",
            "header": "Layout",
            "options": [
                { "label": "Cards", "description": "" },
                { "label": "List", "description": "" }
            ],
            "multiSelect": false
        }]
    }));
    let prompts: Arc<dyn PromptSource> = prompts;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        );
        shell.set_prompt_source(prompts, cx);
        shell.set_composer_target(composer, cx);
        shell.set_settings_data(
            Arc::new(FixtureSettingsData::demo()),
            "/Users/demo/src/claudius".into(),
            cx,
        );
        shell
    });
    cx.simulate_resize(size(px(1440.), px(1200.)));
    settle(cx);

    let ask_bounds = |cx: &mut VisualTestContext| {
        cx.debug_bounds("ask-user-question")
            .expect("the inline ask card")
    };
    let frame = |cx: &mut VisualTestContext| {
        cx.debug_bounds("composer-frame")
            .expect("the composer frame")
    };
    assert_eq!(ask_bounds(cx).size.width, px(640.));
    assert_eq!(ask_bounds(cx).left(), frame(cx).left());

    let inline_size = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let s = shell.read(cx);
            let tab = s.chat_tab().expect("the chat route");
            let p = s.chat_prompts(&tab).expect("its prompt cards");
            let inline = p.inline.read(cx);
            (
                inline.chat_size(),
                inline
                    .view()
                    .expect("the inline ask view")
                    .read(cx)
                    .chat_size(),
            )
        })
    };
    let saved_40 = size_of(Some(40.), None);
    assert_eq!(inline_size(cx), (saved_40, saved_40));

    let emit = |cx: &mut VisualTestContext, col: Option<f32>| {
        cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
        let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned());
        let screen = screen.expect("the Settings page");
        cx.update(|_, cx| {
            screen.update(cx, |_, cx| {
                cx.emit(SettingsEvent::ChatSize { col, text: None })
            })
        });
        settle(cx);
    };

    emit(cx, Some(60.));
    assert_eq!(ask_bounds(cx).size.width, px(960.));
    assert_eq!(ask_bounds(cx).left(), frame(cx).left());

    emit(cx, None);
    assert_eq!(ask_bounds(cx).size.width, px(768.));
    assert_eq!(ask_bounds(cx).left(), frame(cx).left());
}

/// U21c2a: `context_banner_el` and `resume_offer_el` in `chat_banners.rs`
/// use the shell's `chat_size()` for their `max-w-[var(--chat-col)]` column.
#[test]
fn context_and_resume_banners_follow_the_column_width() {
    use std::time::Duration;

    use claudius_app::status::FixtureShellStatus;
    use claudius_client::types::DisplayMessage;

    const NOW: f64 = 1_795_000_000_000.0;
    const TWO_HOURS_MS: f64 = 120.0 * 60_000.0;

    let mut app = app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let chat = status.chat().clone();
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let composer: Arc<dyn ComposerTarget> = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let mut store = LocalStore::in_memory();
    store.set("claudius.chatColRem", "40");
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        );
        shell.set_status_target(status, cx);
        shell.set_composer_target(composer, cx);
        shell.set_settings_data(
            Arc::new(FixtureSettingsData::demo()),
            "/Users/demo/src/claudius".into(),
            cx,
        );
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);

    let status_view = cx.read(|cx| shell.read(cx).status_view().expect("the status line"));
    status_view.update(cx, |v, cx| v.set_now(NOW, cx));
    let tab = cx.read(|cx| shell.read(cx).chat_tab().expect("the chat route"));
    let old_msg: DisplayMessage = serde_json::from_value(json!({
        "uuid": "old",
        "role": "assistant",
        "blocks": [{ "kind": "text", "text": "hi" }],
        "createdAt": NOW - TWO_HOURS_MS,
    }))
    .unwrap();
    chat.update(|s| {
        s.pending = false;
        s.replaying = false;
        s.messages = vec![Arc::new(old_msg)];
    });
    chat.reply(
        &claudius_status::picker::context_url(&tab),
        200,
        json!({ "percentage": 95.0, "totalTokens": 150_000.0, "maxTokens": 200_000 }),
    );
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(1_500));
    settle(cx);

    // Resume offer takes precedence over the context warning banner; check its width first.
    let offer = cx
        .debug_bounds("resume-summary-offer")
        .expect("the resume summary offer");
    assert_eq!(offer.size.width, px(640.));

    // Dismissing the resume offer reveals the context warning banner.
    let key = cx
        .read(|cx| {
            claudius_app::chat_banners::resume_inputs(shell.read(cx), cx)
                .as_ref()
                .and_then(claudius_app::chat_banners::resume_offer)
                .map(|(_, k)| k)
        })
        .expect("the offer key");
    shell.update(cx, |s, cx| s.answer_resume_offer(&key, cx));
    settle(cx);

    let ctx_banner = |cx: &mut VisualTestContext| {
        cx.debug_bounds("context-warning-banner")
            .expect("the context warning banner")
    };
    assert_eq!(ctx_banner(cx).size.width, px(640.));

    // Updating Settings → Chat size resizes the banner immediately.
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned());
    let screen = screen.expect("the Settings page");
    cx.update(|_, cx| {
        screen.update(cx, |_, cx| {
            cx.emit(SettingsEvent::ChatSize {
                col: Some(60.),
                text: None,
            })
        })
    });
    settle(cx);
    assert_eq!(ctx_banner(cx).size.width, px(960.));
}

/// `cc-parity-2.1.350-chat-size-full.spec.ts` (CC 2.1.349): Settings → Chat
/// size → **Full** stores `"full"` under `claudius.chatColRem`, shows the
/// `"full"` tag, lets the chat column fill its pane and track window resizes,
/// survives a reload, yields to a slider move, and toggles back to Auto.
#[test]
fn chat_size_full_fills_the_pane_and_survives_reload() {
    use claudius_app::route::Route;
    use claudius_app::shell::CHAT_COL_FULL;

    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    // Default (Auto) at 1440 px viewport: 48 rem = 768 px.
    let auto_w = aligned(cx);
    assert_eq!(auto_w, px(768.));

    // Navigate to Settings → Chat size and click Full.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
    settle(cx);
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx
        .read(|cx| shell.read(cx).settings_screen().cloned())
        .unwrap();
    assert!(!cx.read(|cx| screen.read(cx).chat_col_full()));
    assert!(cx.debug_bounds("chat-size-tag-full").is_none());

    // Emit Full on (same as clicking the Full button).
    cx.update(|_, cx| {
        screen.update(cx, |_, cx| cx.emit(SettingsEvent::ChatColFull(true)));
    });
    settle(cx);
    assert!(cx.read(|cx| screen.read(cx).chat_col_full()));
    assert!(cx.read(|cx| shell.read(cx).chat_col_full()));
    assert!(cx.debug_bounds("chat-size-tag-full").is_some());
    assert_eq!(
        cx.read(|cx| {
            shell
                .read(cx)
                .store()
                .get("claudius.chatColRem")
                .map(str::to_owned)
        })
        .as_deref(),
        Some(CHAT_COL_FULL)
    );

    // Back to chat: column fills the pane (wider than 768 px auto cap) and
    // grows when the window widens.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_url("/", cx)));
    settle(cx);
    let full_w_1440 = aligned(cx);
    assert!(
        full_w_1440 > auto_w + px(100.),
        "Full width ({full_w_1440:?}) must exceed Auto ({auto_w:?})"
    );
    cx.simulate_resize(size(px(1800.), px(3000.)));
    settle(cx);
    let full_w_1800 = aligned(cx);
    assert!(
        full_w_1800 > full_w_1440 + px(200.),
        "Full width must track window resize: {full_w_1800:?} > {full_w_1440:?}"
    );

    // Survives a reload (new Shell seeded with `"full"`).
    let mut app2 = self::app();
    let (shell2, cx2) = open(&mut app2, &[("claudius.chatColRem", CHAT_COL_FULL)]);
    assert!(cx2.read(|cx| shell2.read(cx).chat_col_full()));
    assert!(aligned(cx2) > auto_w + px(100.));

    // A slider move switches back to a fixed rem width (36 rem = 576 px).
    cx2.update(|window, cx| shell2.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen2 = cx2
        .read(|cx| shell2.read(cx).settings_screen().cloned())
        .unwrap();
    cx2.update(|_, cx| {
        screen2.update(cx, |_, cx| {
            cx.emit(SettingsEvent::ChatSize {
                col: Some(36.),
                text: None,
            })
        })
    });
    settle(cx2);
    assert!(!cx2.read(|cx| shell2.read(cx).chat_col_full()));
    assert_eq!(aligned(cx2), px(576.));

    // Full is a toggle: on, then off again back to Auto (768 px, key removed).
    cx2.update(|_, cx| {
        screen2.update(cx, |_, cx| cx.emit(SettingsEvent::ChatColFull(true)));
    });
    settle(cx2);
    assert!(cx2.read(|cx| shell2.read(cx).chat_col_full()));
    cx2.update(|_, cx| {
        screen2.update(cx, |_, cx| cx.emit(SettingsEvent::ChatColFull(false)));
    });
    settle(cx2);
    assert!(!cx2.read(|cx| shell2.read(cx).chat_col_full()));
    assert_eq!(
        cx2.read(|cx| {
            shell2
                .read(cx)
                .store()
                .get("claudius.chatColRem")
                .map(str::to_owned)
        }),
        None
    );
    assert_eq!(aligned(cx2), px(768.));
}

/// GF109: the chat's rate-limit pill keeps to Settings' threshold, at once
/// and from the start.
#[test]
fn the_rate_limit_threshold_reaches_the_open_chat() {
    let mut app = app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let mut s = Script::new(ids::DEMO, DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go on.");
    s.text("msg_1", "Going.");
    s.rate_limit(
        json!({"status": "allowed_warning", "rateLimitType": "five_hour",
        "utilization": 0.6}),
    );
    s.result();
    let src = FixtureTranscripts::new();
    src.insert(ids::DEMO, &s.lines());
    let transcripts: Arc<dyn TranscriptSource> = Arc::new(src);
    let mut store = LocalStore::in_memory();
    store.set("claudius.rateLimitWarningPct", "90");
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        );
        shell.set_settings_data(
            Arc::new(FixtureSettingsData::demo()),
            "/Users/demo/src/claudius".into(),
            cx,
        );
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    assert!(cx.debug_bounds("assistant-message").is_some());
    assert!(
        cx.debug_bounds("rate-limit-pill").is_none(),
        "60% is under 90%"
    );
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx
        .read(|cx| shell.read(cx).settings_screen().cloned())
        .unwrap();
    cx.update(|_, cx| screen.update(cx, |_, cx| cx.emit(SettingsEvent::RateLimitPct(50))));
    // No forced redraw: the change asks for its own.
    cx.run_until_parked();
    assert!(cx.debug_bounds("rate-limit-pill").is_some());
}
