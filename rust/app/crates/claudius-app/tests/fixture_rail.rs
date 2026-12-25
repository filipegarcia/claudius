//! The Activity rail and the session header's goal row over the fixture
//! (T07b2a). Given the fixture's rail target (`Shell::set_fixture_rail`, a
//! `rail::FixtureShellRail`), they mount beside and in the fixture chat as
//! they do over a live chat, reading the shown tab's transcript: its todos,
//! and its goal as it lands and is achieved. They follow the shown tab,
//! focus hides the rail and zen the goal row too. Without a target the
//! fixture chat has neither, as before. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::state::{Effect, ShellState};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_chat::script::Script;
use claudius_gpui_theme::ThemeName;
use claudius_panels::goal::Banner;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const GOAL: &str = "Ship the fixture rail";
const SUMMARY: &str = "Mounted over the fixture chat.";

/// `id`'s transcript: bound, one TodoWrite of `todos`, and (held back) the
/// goal set, then achieved.
fn session(transcripts: &FixtureTranscripts, id: &str, todos: &[&str]) {
    let mut s = Script::new(id, claudius_chat::fixture::DEMO_START_MS);
    let items: Vec<_> = todos
        .iter()
        .map(|t| json!({"content": t, "status": "pending", "activeForm": t}))
        .collect();
    s.ready()
        .replay_done()
        .user("Track these.")
        .tool("msg_1", "toolu_1", "TodoWrite", json!({ "todos": items }))
        .tool_result("toolu_1", "ok", false)
        .result();
    let history = s.take();
    s.event(
        json!({"type": "goal_changed", "goal": GOAL, "achieved": false,
        "summary": null, "setAt": 1.0, "achievedAt": null}),
    )
    .event(
        json!({"type": "goal_changed", "goal": GOAL, "achieved": true,
        "summary": SUMMARY, "setAt": 1.0, "achievedAt": 2.0}),
    );
    transcripts.insert_streaming(id, &history, s.lines());
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The bundled shell on W1's chat (its active tab `ids::DEMO`), the status
/// line over the fixture, and the fixture's rail target when `rail`.
fn open(
    app: &mut TestAppContext,
    rail: bool,
) -> (
    Entity<Shell>,
    Arc<FixtureTranscripts>,
    &mut VisualTestContext,
) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let held = FixtureTranscripts::builtin();
    session(&held, ids::DEMO, &["Write the target", "Mount it"]);
    session(&held, ids::COMPACTION, &["Release"]);
    let transcripts: Arc<dyn TranscriptSource> = held.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_status_target(status, cx);
        if rail {
            shell.set_fixture_rail(cx);
        }
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    (shell, held, cx)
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

/// The session the rail draws, and its todos' labels.
fn rail_reads(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> Option<(Option<String>, Vec<String>)> {
    cx.read(|cx| {
        let rail = shell.read(cx).rail_view()?;
        let m = rail.read(cx).model()?;
        let todos = m.todos.body.rows.iter().map(|r| r.text.clone()).collect();
        Some((m.session_id.clone(), todos))
    })
}

fn banner(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Banner> {
    cx.read(|cx| shell.read(cx).goal_view()?.read(cx).banner().cloned())
}

fn act(shell: &Entity<Shell>, cx: &mut VisualTestContext, f: fn(&mut ShellState) -> Vec<Effect>) {
    cx.update(|_, cx| shell.update(cx, |s, cx| s.update_state(cx, f)));
    settle(cx);
}

fn cycle_focus(s: &mut ShellState) -> Vec<Effect> {
    s.cycle_focus();
    Vec::new()
}

#[test]
fn without_a_rail_target_the_fixture_chat_has_neither() {
    let mut app = app();
    let (shell, _, cx) = open(&mut app, false);
    assert_eq!(
        cx.read(|cx| shell.read(cx).chat_tab()).as_deref(),
        Some(ids::DEMO)
    );
    assert!(drawn(cx, "transcript"));
    assert!(drawn(cx, "session-header"), "the title row draws");
    assert!(cx.read(|cx| shell.read(cx).rail_view().is_none()));
    for sel in ["right-rail", "goal-banner-empty", "goal-banner"] {
        assert!(!drawn(cx, sel), "`{sel}` is drawn");
    }
}

#[test]
fn the_rail_and_the_goal_row_mount_over_the_fixture_chat() {
    let mut app = app();
    let (shell, held, cx) = open(&mut app, true);
    // The rail beside the chat, on the shown tab's transcript.
    assert!(drawn(cx, "right-rail"), "no rail over the fixture chat");
    let rail = cx.debug_bounds("right-rail").unwrap();
    let transcript = cx.debug_bounds("transcript").unwrap();
    assert!(rail.left() >= transcript.right(), "{rail:?} {transcript:?}");
    assert_eq!(
        rail_reads(&shell, cx),
        Some((
            Some(ids::DEMO.to_owned()),
            vec!["Write the target".into(), "Mount it".into()]
        ))
    );
    // The goal row in the session header: the empty prompt, then the goal
    // as it lands on the transcript, then achieved.
    assert!(drawn(cx, "goal-banner-empty"));
    let header = cx.debug_bounds("session-header").unwrap();
    let empty = cx.debug_bounds("goal-banner-empty").unwrap();
    assert!(header.contains(&empty.center()), "{header:?} {empty:?}");
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert!(drawn(cx, "goal-banner"));
    assert!(drawn(cx, "goal-banner-text"));
    assert!(!drawn(cx, "goal-banner-achieved"));
    assert!(matches!(
        banner(&shell, cx),
        Some(Banner::Goal { text, achieved: false, .. }) if text == GOAL
    ));
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert!(drawn(cx, "goal-banner-achieved"));
    assert!(drawn(cx, "goal-banner-summary"));
    assert!(matches!(
        banner(&shell, cx),
        Some(Banner::Goal { achieved: true, summary: Some(s), .. }) if s == SUMMARY
    ));
}

#[test]
fn they_follow_the_shown_tab() {
    let mut app = app();
    let (shell, held, cx) = open(&mut app, true);
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert!(drawn(cx, "goal-banner"));
    act(&shell, cx, |s| s.select_tab(ids::COMPACTION));
    assert_eq!(
        cx.read(|cx| shell.read(cx).chat_tab()).as_deref(),
        Some(ids::COMPACTION)
    );
    assert_eq!(
        rail_reads(&shell, cx),
        Some((Some(ids::COMPACTION.to_owned()), vec!["Release".into()]))
    );
    // That tab's goal hasn't landed.
    assert_eq!(banner(&shell, cx), Some(Banner::Empty));
    assert!(drawn(cx, "goal-banner-empty"));
    assert!(!drawn(cx, "goal-banner"));
    // The other tab's events don't move it.
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert_eq!(banner(&shell, cx), Some(Banner::Empty));
}

#[test]
fn focus_hides_the_rail_and_zen_the_goal_row() {
    let mut app = app();
    let (shell, held, cx) = open(&mut app, true);
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert!(drawn(cx, "right-rail") && drawn(cx, "goal-banner"));
    act(&shell, cx, cycle_focus);
    assert!(!drawn(cx, "right-rail"), "focus hides the rail");
    assert!(drawn(cx, "goal-banner"), "but not the session header");
    act(&shell, cx, cycle_focus);
    assert!(!drawn(cx, "right-rail"));
    assert!(!drawn(cx, "goal-banner"), "zen hides the session header");
}
