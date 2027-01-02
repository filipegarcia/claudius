//! The Activity rail and the session header's goal row over the fixture
//! (T07b2a). Given the fixture's rail target (`Shell::set_fixture_rail`, a
//! `rail::FixtureShellRail`), they mount beside and in the fixture chat as
//! they do over a live chat, reading the shown tab's transcript: its todos,
//! and its goal as it lands and is achieved. They follow the shown tab,
//! focus hides the rail and zen the goal row too. Without a target the
//! fixture chat has neither, as before.
//!
//! With the rail, the fixture chat behaves as a live chat in three more
//! places: its card claims a bare `/model` and `/advisor` and the model
//! picker hangs under the card's header (T07b2a3), the notifications
//! drawer shows in the rail (T07b2a4: `main.rs` installs the rail), and
//! the bound tab's dot reads that tab's transcript, as a live chat's
//! reads the chat (T07b2f), and so does the nav glyph's `running`
//! (T07b2f1). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::{ActiveSessionState, ShellChange, ShellData, TabStatus};
use claudius_app::fixture::FixtureShellData;
use claudius_app::motion::C_INDEX;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::state::{Effect, ShellState};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_chat::script::Script;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_notifications::fixture::FixtureNotificationsData;
use claudius_panels::goal::Banner;
use claudius_status::FixtureStatus;
use claudius_status::view::{PickerAnchor, Popup};
use gpui::{Entity, Focusable as _, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// The bundled fixture's first workspace, whose active tab is `ids::DEMO`.
const W1: &str = "wks_3f2a9c81d0e4";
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
    open_status(app, rail, |_| {})
}

/// [`open`], the status line's fixture set up by `setup`.
fn open_status(
    app: &mut TestAppContext,
    rail: bool,
    setup: impl FnOnce(&FixtureStatus),
) -> (
    Entity<Shell>,
    Arc<FixtureTranscripts>,
    &mut VisualTestContext,
) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    setup(status.chat());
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

/// GF193: a goal being typed doesn't follow the user to another tab, page
/// or workspace.
#[test]
fn a_goal_being_typed_closes_with_its_session() {
    let leaves: [fn(&mut ShellState) -> Vec<Effect>; 3] = [
        |s| s.select_tab(ids::COMPACTION),
        |s| s.nav("nav.git"),
        |s| s.cycle_workspace(true),
    ];
    for leave in leaves {
        let mut app = app();
        let (shell, _, cx) = open(&mut app, true);
        let goal = cx.read(|cx| shell.read(cx).goal_view()).expect("the row");
        goal.update_in(cx, |g, window, cx| {
            g.open_editor(window, cx);
            g.set_draft("for the first session", window, cx);
        });
        settle(cx);
        assert!(drawn(cx, "goal-banner-editor"));
        act(&shell, cx, leave);
        assert_eq!(
            goal.read_with(cx, |g, cx| (g.editing(), g.draft(cx))),
            (false, None)
        );
        assert!(!drawn(cx, "goal-banner-editor"));
        act(&shell, cx, ShellState::back);
        assert!(!goal.read_with(cx, |g, _| g.editing()));
    }
}

/// GF196: the rail's form and a loop's "cancelling…" go with the page.
#[test]
fn the_rail_s_form_and_cancelled_loops_end_with_the_page() {
    let mut app = app();
    let (shell, held, cx) = open(&mut app, true);
    assert!(held.advance(ids::DEMO));
    settle(cx);
    let rail = cx.read(|cx| shell.read(cx).rail_view()).expect("the rail");
    rail.update_in(cx, |r, window, cx| {
        r.toggle_add(window, cx);
        r.set_add_row(0, "Ship", window, cx);
    });
    settle(cx);
    assert!(drawn(cx, "add-todos-form"));
    act(&shell, cx, |s| s.nav("nav.git"));
    act(&shell, cx, ShellState::back);
    assert!(drawn(cx, "right-rail"));
    assert!(!drawn(cx, "add-todos-form"));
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

// ---- T07b2a3: the card's model picker ---------------------------------------

/// [`open`], with the composer over the fixture transcripts.
fn open_with_composer(
    app: &mut TestAppContext,
    rail: bool,
) -> (Entity<Shell>, &mut VisualTestContext) {
    let (shell, held, cx) = open(app, rail);
    let composer = FixtureComposer::builtin(held, None);
    shell.update(cx, |s, cx| s.set_composer_target(composer, cx));
    settle(cx);
    (shell, cx)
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

fn popup(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Popup> {
    cx.read(|cx| shell.read(cx).status_view().and_then(|v| v.read(cx).open()))
}

fn anchor(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> PickerAnchor {
    cx.read(|cx| {
        shell
            .read(cx)
            .status_view()
            .unwrap()
            .read(cx)
            .picker_anchor()
    })
}

fn toggle_model(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    let status = cx.read(|cx| shell.read(cx).status_view().unwrap());
    status.update(cx, |v, cx| v.toggle(Popup::Model, cx));
    settle(cx);
}

fn close_popup(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    let status = cx.read(|cx| shell.read(cx).status_view().unwrap());
    status.update(cx, |v, cx| v.close(cx));
    settle(cx);
}

fn toast(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let c = shell.read(cx).composer()?;
        c.read(cx).toast().map(str::to_owned)
    })
}

fn card_shown(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.read(|cx| claudius_app::status::card_shown(shell.read(cx)))
}

/// Over the fixture with the rail, its SessionCard claims a bare `/model`
/// as over a live chat (SessionCard's `requestOpenModelPicker` listener):
/// the status line's model picker opens, under the card's header
/// (`anchorRef={modelButtonRef}`), as a bare toggle does. Focus hides the
/// rail and its card: a bare `/model` toasts and a toggle hangs off the
/// chip.
#[test]
fn a_bare_model_opens_the_cards_picker_over_the_fixture() {
    let mut app = app();
    let (shell, cx) = open_with_composer(&mut app, true);
    assert!(drawn(cx, "model-picker-trigger"), "the card's header");
    assert!(card_shown(&shell, cx));
    send(&shell, cx, "/model");
    assert_eq!(popup(&shell, cx), Some(Popup::Model));
    assert_eq!(toast(&shell, cx), None);
    assert_eq!(anchor(&shell, cx), PickerAnchor::Card);
    let head = cx.debug_bounds("model-picker-trigger").unwrap();
    let panel = cx.debug_bounds("model-picker-panel").expect("the picker");
    assert_eq!(panel.top(), head.bottom() + px(4.), "{panel:?} {head:?}");
    assert_eq!(panel.right(), head.right(), "{panel:?} {head:?}");
    close_popup(&shell, cx);
    // A bare toggle (the status line's own) hangs under the card too.
    toggle_model(&shell, cx);
    assert_eq!(anchor(&shell, cx), PickerAnchor::Card);
    close_popup(&shell, cx);

    // Focus: no rail, no card.
    act(&shell, cx, cycle_focus);
    assert!(!drawn(cx, "model-picker-trigger"));
    assert!(!card_shown(&shell, cx));
    send(&shell, cx, "/model");
    assert_eq!(popup(&shell, cx), None);
    assert_eq!(
        toast(&shell, cx).as_deref(),
        Some("Pass a model id, e.g. /model claude-sonnet-4-6")
    );
    toggle_model(&shell, cx);
    assert_eq!(anchor(&shell, cx), PickerAnchor::Chip);
    assert!(drawn(cx, "model-picker-panel"));
}

/// A bare `/advisor` opens the mounted card's picker
/// (`OPEN_ADVISOR_PICKER_EVENT`), its advisor section with it.
#[test]
fn a_bare_advisor_opens_the_cards_picker_over_the_fixture() {
    let mut app = app();
    let (shell, cx) = open_with_composer(&mut app, true);
    send(&shell, cx, "/advisor");
    assert_eq!(popup(&shell, cx), Some(Popup::Model));
    assert_eq!(anchor(&shell, cx), PickerAnchor::Card);
    assert!(drawn(cx, "model-picker-advisor-section"));
    assert!(cx.read(|cx| shell.read(cx).slash_seams().is_empty()));
}

/// Without the rail there is no card: a bare `/model` toasts, `/advisor`
/// does nothing, and a toggle hangs off the chip, as before.
#[test]
fn without_the_rail_no_card_claims_them() {
    let mut app = app();
    let (shell, cx) = open_with_composer(&mut app, false);
    assert!(!card_shown(&shell, cx));
    send(&shell, cx, "/model");
    assert_eq!(popup(&shell, cx), None);
    assert_eq!(
        toast(&shell, cx).as_deref(),
        Some("Pass a model id, e.g. /model claude-sonnet-4-6")
    );
    send(&shell, cx, "/advisor");
    assert_eq!(popup(&shell, cx), None);
    toggle_model(&shell, cx);
    assert_eq!(anchor(&shell, cx), PickerAnchor::Chip);
}

// ---- T07b2a4: the notifications drawer --------------------------------------

/// The notifications center's drawer sits in the rail (`main.rs`'s doc):
/// over the fixture with the rail it shows there, as over a live chat;
/// without the rail only the badges show its inbox.
#[test]
fn the_notifications_drawer_shows_in_the_fixture_rail() {
    for rail in [true, false] {
        let mut app = app();
        let (shell, _, cx) = open(&mut app, rail);
        let data = Arc::new(FixtureNotificationsData::demo());
        shell.update(cx, |s, cx| s.set_notifications_data(data, cx));
        settle(cx);
        for sel in ["rail-notifications", "notifications-drawer-trigger"] {
            assert_eq!(drawn(cx, sel), rail, "`{sel}` with the rail {rail}");
        }
    }
}

// ---- T07b2f: the bound tab's dot ---------------------------------------------

/// The bundled shell on W1's chat over `transcripts` alone (no rail), the
/// fixture's bound-session map for W1 set to `map`.
fn open_dots(
    app: &mut TestAppContext,
    transcripts: Arc<FixtureTranscripts>,
    map: Option<ActiveSessionState>,
) -> (Entity<Shell>, FixtureShellData, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    fixture.change(
        ShellChange::Sessions {
            workspace_id: W1.into(),
        },
        |f| match map {
            Some(m) => {
                f.active_session.insert(W1.into(), m);
            }
            None => {
                f.active_session.remove(W1);
            }
        },
    );
    let data: Arc<dyn ShellData> = Arc::new(fixture.clone());
    let transcripts: Arc<dyn TranscriptSource> = transcripts;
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
    settle(cx);
    (shell, fixture, cx)
}

/// The active tab's id and dot.
fn active_dot(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<(String, TabStatus)> {
    cx.read(|cx| {
        let views = shell.read(cx).tab_views();
        let t = views.into_iter().find(|t| t.active)?;
        Some((t.id, t.status))
    })
}

/// `ids::DEMO` mid-turn, then (held back) blocked on a prompt, working
/// again, and done.
fn running_demo() -> Arc<FixtureTranscripts> {
    let held = FixtureTranscripts::new();
    let mut s = Script::new(ids::DEMO, claudius_chat::fixture::DEMO_START_MS);
    s.ready()
        .replay_done()
        .user("Run the workflow.")
        .running(true);
    let history = s.take();
    s.event(json!({"type": "turn_status", "status": "needs_input"}))
        .running(true)
        .result()
        .running(false);
    held.insert_streaming(ids::DEMO, &history, s.lines());
    Arc::new(held)
}

const ERROR: ActiveSessionState = ActiveSessionState {
    ready: true,
    pending: false,
    has_error: true,
    needs_input: false,
};

/// Over the fixture the bound tab's dot reads its transcript, as a live
/// chat's reads the chat (`activeTabStatus(session)`): a running turn
/// pulses, a prompt it waits on pulses as needing input, the turn's end
/// rests it. The transcript wins over the fixture's bound-session map
/// (here an error), which the dot still reads for a bound session the
/// transcripts don't hold.
#[test]
fn the_bound_tabs_dot_reads_its_transcript() {
    let mut app = app();
    let held = running_demo();
    let (shell, _, cx) = open_dots(&mut app, held.clone(), Some(ERROR));
    let demo = |s: TabStatus| Some((ids::DEMO.to_owned(), s));
    assert_eq!(active_dot(&shell, cx), demo(TabStatus::Running));
    // W1's strip: the demo is the second tab.
    assert!(drawn(cx, "tab-dot-1-pulse"));
    assert!(!drawn(cx, "tab-dot-1"));
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert_eq!(active_dot(&shell, cx), demo(TabStatus::NeedsInput));
    assert!(drawn(cx, "tab-dot-1-pulse"));
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert_eq!(active_dot(&shell, cx), demo(TabStatus::Running));
    while held.advance(ids::DEMO) {}
    settle(cx);
    assert_eq!(active_dot(&shell, cx), demo(TabStatus::Idle));
    assert!(drawn(cx, "tab-dot-1"));
    assert!(!drawn(cx, "tab-dot-1-pulse"));
    // A tab the transcripts don't hold reads the map once bound.
    act(&shell, cx, |s| s.select_tab(ids::BUBBLES));
    assert_eq!(
        active_dot(&shell, cx),
        Some((ids::BUBBLES.to_owned(), TabStatus::Error))
    );
}

/// With no map entry, a bound session the transcripts don't hold reads its
/// row (BUBBLES: `needs_input`); the transcript's still wins for one they
/// hold (the demo's row says `running`, its transcript rests).
#[test]
fn without_a_transcript_the_dot_reads_the_row() {
    let mut app = app();
    let held = running_demo();
    let (shell, _, cx) = open_dots(&mut app, held.clone(), None);
    while held.advance(ids::DEMO) {}
    settle(cx);
    assert_eq!(
        active_dot(&shell, cx),
        Some((ids::DEMO.to_owned(), TabStatus::Idle))
    );
    act(&shell, cx, |s| s.select_tab(ids::BUBBLES));
    assert_eq!(
        active_dot(&shell, cx),
        Some((ids::BUBBLES.to_owned(), TabStatus::NeedsInput))
    );
}

// ---- T07b2f1: the nav glyph ----------------------------------------------------

/// The nav glyph's `running` is `session.pending` (`SideNav
/// running={session.pending}`, ChatSurface.tsx:3847), and over the fixture
/// the session is the bound tab's transcript, as for its dot: the glyph
/// steps while the held turn runs, rests while the turn waits on a prompt
/// (`pending` is a `running` turn status), steps again, and snaps back to
/// 𐌂 when the turn ends. The fixture's bound-session map (at rest here)
/// still decides it for a bound session the transcripts don't hold.
#[test]
fn the_nav_glyph_runs_with_the_bound_tabs_transcript() {
    let mut app = app();
    let held = running_demo();
    let (shell, fixture, cx) = open_dots(&mut app, held.clone(), Some(ERROR));
    let glyph = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).glyph());
    let wait = |cx: &mut VisualTestContext, ms: u64| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        settle(cx);
    };
    // Mid-turn: a step every 350 ms.
    assert_eq!(glyph(cx), (C_INDEX, true));
    assert!(drawn(cx, "nav-glyph-running-2"));
    wait(cx, 350);
    assert_eq!(glyph(cx), (3, true));
    // Blocked on a prompt: at rest.
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert_eq!(glyph(cx), (C_INDEX, false));
    assert!(drawn(cx, "nav-glyph"));
    // Working again, then done: back to 𐌂, and no step comes.
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert_eq!(glyph(cx), (C_INDEX, true));
    while held.advance(ids::DEMO) {}
    settle(cx);
    assert_eq!(glyph(cx), (C_INDEX, false));
    wait(cx, 2000);
    assert_eq!(glyph(cx), (C_INDEX, false));
    // A tab the transcripts don't hold reads the map.
    act(&shell, cx, |s| s.select_tab(ids::BUBBLES));
    assert_eq!(glyph(cx), (C_INDEX, false));
    fixture.change(
        ShellChange::Sessions {
            workspace_id: W1.into(),
        },
        |f| {
            f.active_session.insert(
                W1.into(),
                ActiveSessionState {
                    pending: true,
                    ..ERROR
                },
            );
        },
    );
    settle(cx);
    assert!(glyph(cx).1);
}

/// T07b2a1: the goal row is a row of the session header's panel, not a
/// panel of its own (ChatSurface.tsx:3390-3427, GoalBanner `embedded`): one
/// border (the header's, at its bottom), the title row (`pt-2 pb-0.5`, a
/// 16 px `text-xs` line) right above the goal row (`pt-0.5 pb-2`), and the
/// header as tall as React's: 26 + 30 + 1 with the empty prompt or a goal
/// (their 20 px buttons), and the achieved goal's summary a `text-[11px]`
/// line of `text-xs`'s 4/3 leading under it (snapped to the device pixel,
/// as gpui lays out every line: 14.5 at 2x).
#[test]
fn the_goal_row_shares_the_session_header_s_frame() {
    let mut app = app();
    let (_, held, cx) = open(&mut app, true);
    let rows = |cx: &mut VisualTestContext, row: &'static str| {
        let header = cx.debug_bounds("session-header").expect("the header");
        let title = cx.debug_bounds("recap-banner").expect("the title row");
        let column = cx
            .debug_bounds("session-header-column")
            .expect("the goal row");
        let goal = cx.debug_bounds(row).unwrap_or_else(|| panic!("{row}"));
        assert_eq!(title.top(), header.top(), "{row}: the title row on top");
        assert_eq!(
            column.top(),
            title.bottom(),
            "{row}: nothing between the rows"
        );
        assert_eq!(
            (goal.top(), goal.bottom()),
            (column.top(), column.bottom()),
            "{row}: the row is the column's"
        );
        assert_eq!(
            header.bottom() - goal.bottom(),
            px(1.),
            "{row}: one border, the header's"
        );
        (title.size.height, goal.size.height, header.size.height)
    };
    assert_eq!(
        rows(cx, "goal-banner-empty"),
        (px(26.), px(30.), px(57.)),
        "the empty prompt"
    );
    assert!(held.advance(ids::DEMO));
    settle(cx);
    assert_eq!(
        rows(cx, "goal-banner"),
        (px(26.), px(30.), px(57.)),
        "a goal"
    );
    assert!(held.advance(ids::DEMO));
    settle(cx);
    let line = cx.update(|window, _| window.pixel_snap(px(11. * 4. / 3.)));
    let summary = cx.debug_bounds("goal-banner-summary").expect("the summary");
    assert_eq!(summary.size.height, line, "one 11 px line");
    // pt-0.5, the goal's line, gap-0.5, the summary's, pb-2.
    let goal = px(2. + 16. + 2.) + line + px(8.);
    assert_eq!(
        rows(cx, "goal-banner"),
        (px(26.), goal, px(26.) + goal + px(1.)),
        "achieved"
    );
}

/// GF58: the rail's context bar names the tokens in use and the model's
/// window, from the status line's reading.
#[test]
fn the_context_bar_says_the_tokens_and_the_window() {
    let mut app = app();
    let (shell, _, cx) = open_status(&mut app, true, |chat| {
        chat.update(|s| {
            s.pending = false;
            s.replaying = false;
        });
        // Goes before the fixture's own reading, set as the session shows.
        chat.reply_to(
            "GET",
            &claudius_status::picker::context_url(ids::DEMO),
            200,
            json!({ "percentage": 62.0, "totalTokens": 124_000, "maxTokens": 200_000 }),
        );
    });
    cx.executor().advance_clock(Duration::from_millis(1_500));
    settle(cx);
    let title = cx.read(|cx| {
        let rail = shell.read(cx).rail_view().expect("the rail");
        rail.read(cx).model().expect("a chat").context.title.clone()
    });
    assert_eq!(title, "124,000 / 200,000 tokens (62.0%)");
}

/// GF100, GF197: with the tabs docked right, the Activity panel is behind
/// their column; its notifications drawer closes with the page.
#[test]
fn the_panel_is_behind_a_right_docked_column_and_its_drawer_goes_with_the_page() {
    use claudius_app::route::{Route, WorkspacePage};
    use claudius_app::tabs::TabPlacement;

    let mut app = app();
    let (shell, _, cx) = open(&mut app, true);
    shell.update(cx, |s, cx| s.set_tab_placement(TabPlacement::Right, cx));
    settle(cx);
    let chat = cx.debug_bounds("chat-session").expect("the chat");
    let tabs = cx.debug_bounds("session-tabs-right").expect("the tabs");
    let panel = cx.debug_bounds("right-rail").expect("the panel");
    assert!(chat.right() <= tabs.left() && tabs.right() <= panel.left());
    assert_eq!(panel.right(), px(1440.));
    assert_eq!(panel.size.height, tabs.size.height);

    let data = Arc::new(FixtureNotificationsData::demo());
    shell.update(cx, |s, cx| s.set_notifications_data(data, cx));
    settle(cx);
    let center = cx
        .read(|cx| shell.read(cx).notification_center())
        .expect("the center");
    cx.update(|window, cx| center.update(cx, |c, cx| c.toggle(window, cx)));
    settle(cx);
    assert!(cx.read(|cx| center.read(cx).drawer().open));
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(W1, WorkspacePage::Memory), cx);
    });
    settle(cx);
    assert!(!cx.read(|cx| center.read(cx).drawer().open));
}
