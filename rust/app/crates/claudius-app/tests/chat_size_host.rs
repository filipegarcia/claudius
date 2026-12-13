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
    ChatSize { col_rem, text_px }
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
