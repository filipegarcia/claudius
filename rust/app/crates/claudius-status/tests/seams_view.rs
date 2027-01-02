//! The status line's seams (U09c) in a headless GPUI window over a
//! [`FixtureStatus`]: each seam draws, opens, and does what the TS does
//! (the request it sends, the event it asks the page for, the
//! clipboard), and a bare `/fast`'s claim follows the session its model
//! list loaded for (U09g). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_chat::verbose::Verbose;
use claudius_gpui_theme::ThemeName;
use claudius_status::notify::Permission;
use claudius_status::seams::{Focus, Mark, WorkspaceEntry};
use claudius_status::view::Popup;
use claudius_status::{FixtureStatus, StatusEvent, StatusHost, StatusLineView, StatusTarget};
use gpui::{
    Entity, FocusHandle, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext,
    px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const T0: f64 = 1_795_683_600_000.0;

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

type Events = Arc<Mutex<Vec<StatusEvent>>>;

fn open<'a>(
    app: &'a mut TestAppContext,
    chat: &Arc<FixtureStatus>,
    host: StatusHost,
    width: f32,
) -> (Entity<StatusLineView>, &'a mut VisualTestContext, Events) {
    let target: Arc<dyn StatusTarget> = chat.clone();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = StatusLineView::new(target, ThemeName::Dark, cx);
        v.set_now(T0, cx);
        v
    });
    let events: Events = Arc::default();
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &StatusEvent, _| {
            sink.lock().unwrap().push(ev.clone())
        })
        .detach()
    });
    view.update(cx, |v, cx| v.set_host(host, cx));
    cx.simulate_resize(size(px(width), px(720.)));
    settle(cx);
    (view, cx, events)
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
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn advance(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    settle(cx);
}

fn taken(events: &Events) -> Vec<StatusEvent> {
    std::mem::take(&mut *events.lock().unwrap())
}

fn ws(id: &str, name: &str, root: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        id: id.into(),
        name: name.into(),
        root_path: root.into(),
        mark: Mark::Letter {
            letter: name[..1].into(),
            color: "#d97757".into(),
        },
        defaults: json!({ "model": "opus" }),
    }
}

fn host() -> StatusHost {
    let a = ws("wks_a", "Alpha", "/work");
    let b = ws("wks_b", "Beta", "/beta");
    StatusHost {
        workspace: Some(a.clone()),
        workspaces: vec![a, b].into(),
        active_id: Some("wks_a".into()),
        cycle_focus: true,
        notifications: Some(Permission::Granted),
        ..StatusHost::default()
    }
}

/// The status line's own requests to `url`, as `(method, body)`.
fn requests_to(chat: &FixtureStatus, url: &str) -> Vec<(String, Option<Value>)> {
    chat.requests()
        .into_iter()
        .filter(|(_, u, _)| u == url)
        .map(|(m, _, b)| (m, b.map(|b| serde_json::from_str(&b).unwrap())))
        .collect()
}

/// The chat actions' fetches to `url`, their bodies.
fn acted(chat: &FixtureStatus, what: &str) -> Vec<Option<Value>> {
    chat.posts()
        .into_iter()
        .filter(|(u, _)| u == what)
        .map(|(_, b)| b.map(|b| serde_json::from_str(&b).unwrap()))
        .collect()
}

#[gpui::test]
fn the_workspace_chip_switches_to_another_workspace_page() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let (view, cx, events) = open(&mut app, &chat, host(), 1200.);
    assert!(drawn(cx, "status-line-workspace"));
    let left = |cx: &mut VisualTestContext, s: &'static str| cx.debug_bounds(s).unwrap().left();
    assert!(
        left(cx, "status-line-workspace") < left(cx, "status-line-dot-idle"),
        "the breadcrumb leads the row"
    );

    click(cx, "status-line-workspace");
    assert!(drawn(cx, "status-line-workspace-menu"));
    assert!(drawn(cx, "status-line-workspace-option-wks_a"));
    assert!(drawn(cx, "status-line-workspace-option-wks_b"));

    // The active row only closes.
    click(cx, "status-line-workspace-option-wks_a");
    assert!(!drawn(cx, "status-line-workspace-menu"));
    assert!(taken(&events).is_empty());

    click(cx, "status-line-workspace");
    click(cx, "status-line-workspace-option-wks_b");
    assert_eq!(
        taken(&events),
        vec![StatusEvent::Navigate("/wks_b/workspace".into())]
    );
    assert_eq!(view.read_with(cx, |v, _| v.open()), None);
}

#[gpui::test]
fn a_menus_trigger_closes_it_and_a_click_outside_does_too() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    click(cx, "status-line-workspace");
    assert_eq!(view.read_with(cx, |v, _| v.open()), Some(Popup::Workspace));
    click(cx, "status-line-workspace");
    assert_eq!(view.read_with(cx, |v, _| v.open()), None, "toggled closed");
    click(cx, "status-line-workspace");
    click(cx, "status-line-text");
    assert_eq!(view.read_with(cx, |v, _| v.open()), None, "closed outside");
    // Another trigger while one is open: that one opens.
    click(cx, "status-line-workspace");
    click(cx, "session-picker-button");
    assert_eq!(view.read_with(cx, |v, _| v.open()), Some(Popup::Session));
}

#[gpui::test]
fn the_session_picker_refreshes_lists_the_workspace_and_switches() {
    let mut app = app();
    let chat = FixtureStatus::new("s1-abcdefghij");
    chat.update(|s| {
        s.sessions = vec![
            json!({ "id": "s1-abcdefghij", "cwd": "/elsewhere", "model": "opus", "title": "  Bound  " }),
            json!({ "id": "s2-abcdefghij", "cwd": "/work", "title": "" }),
            json!({ "id": "s3-abcdefghij", "cwd": "/beta", "title": "Other workspace" }),
        ]
    });
    let (view, cx, events) = open(&mut app, &chat, host(), 1200.);
    assert!(drawn(cx, "session-picker-label"));
    click(cx, "session-picker-button");
    assert!(drawn(cx, "session-picker-menu"));
    // Opening refreshes the list (`refreshSessions`: both fetches).
    assert_eq!(acted(&chat, "GET /api/sessions").len(), 1);
    assert_eq!(acted(&chat, "GET /api/sessions/all?limit=25").len(), 1);
    let rows = view.read_with(cx, |v, _| v.session_rows());
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids,
        ["s1-abcdefghij", "s2-abcdefghij"],
        "the root's, and the bound one"
    );
    assert_eq!(rows[0].title.as_deref(), Some("Bound"));
    assert_eq!(rows[0].meta, "s1-abcde \u{b7} elsewhere \u{b7} opus");
    assert!(rows[0].active && !rows[1].active);
    assert_eq!(rows[1].title, None, "untitled");

    click(cx, "session-picker-refresh");
    assert_eq!(
        acted(&chat, "GET /api/sessions").len(),
        2,
        "refreshed again"
    );
    assert!(drawn(cx, "session-picker-menu"), "refresh keeps it open");

    click(cx, "session-picker-option-s1-abcdefghij");
    assert!(taken(&events).is_empty(), "the bound session only closes");
    assert!(!drawn(cx, "session-picker-menu"));

    click(cx, "session-picker-button");
    click(cx, "session-picker-option-s2-abcdefghij");
    assert_eq!(
        taken(&events),
        vec![StatusEvent::SwitchSession("s2-abcdefghij".into())]
    );
    click(cx, "session-picker-button");
    click(cx, "session-picker-new");
    assert_eq!(taken(&events), vec![StatusEvent::NewSession]);
    click(cx, "session-picker-button");
    click(cx, "session-picker-all");
    assert_eq!(
        taken(&events),
        vec![StatusEvent::Navigate("/sessions".into())]
    );
}

#[gpui::test]
fn the_agent_picker_loads_once_and_sets_the_agent() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.reply(
        "/api/sessions/s1/agents",
        200,
        json!({ "agents": [
            { "name": "reviewer", "description": "Reviews diffs", "model": "sonnet" },
            { "name": "writer", "description": "" },
        ] }),
    );
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    click(cx, "status-line-agent");
    assert!(drawn(cx, "agent-picker-menu"));
    assert!(drawn(cx, "agent-picker-default"));
    assert!(drawn(cx, "agent-picker-option-reviewer"));
    let agents = view
        .read_with(cx, |v, _| v.agents().map(<[_]>::to_vec))
        .unwrap();
    assert_eq!(agents[0].model.as_deref(), Some("sonnet"));
    assert_eq!(agents[1].description, None, "an empty description hides");

    click(cx, "agent-picker-option-reviewer");
    assert!(!drawn(cx, "agent-picker-menu"));
    assert_eq!(
        acted(&chat, "POST /api/sessions/s1/agent"),
        vec![Some(json!({ "agent": "reviewer" }))]
    );
    let pill = view.read_with(cx, |v, _| v.model().unwrap().agent);
    assert_eq!(pill.text, "reviewer");

    click(cx, "status-line-agent");
    click(cx, "agent-picker-default");
    assert_eq!(
        acted(&chat, "POST /api/sessions/s1/agent")[1],
        Some(json!({ "agent": null }))
    );
    assert_eq!(
        requests_to(&chat, "/api/sessions/s1/agents").len(),
        1,
        "fetched once"
    );
}

/// GF147: another workspace's chat, and one left and come back to, read
/// their own list; another session of the same workspace keeps it.
#[gpui::test]
fn the_agent_picker_reads_again_for_another_workspace() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.reply(
        "/api/sessions/s1/agents",
        200,
        json!({ "agents": [{ "name": "alpha-only" }] }),
    );
    let in_ws = |i: usize, tab: Option<&str>| {
        let mut h = host();
        h.workspace = Some(h.workspaces[i].clone());
        h.active_id = Some(h.workspaces[i].id.clone());
        h.tab = tab.map(str::to_owned);
        h
    };
    let (view, cx, _) = open(&mut app, &chat, in_ws(0, Some("s1")), 1200.);
    let names = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            v.agents()
                .map(|a| a.iter().map(|a| a.name.clone()).collect::<Vec<_>>())
        })
    };
    click(cx, "status-line-agent");
    assert_eq!(names(cx), Some(vec!["alpha-only".to_owned()]));
    click(cx, "status-line-agent");
    view.update(cx, |v, cx| v.set_host(in_ws(0, Some("s2")), cx));
    assert!(names(cx).is_some(), "a session switch keeps the list");
    view.update(cx, |v, cx| v.set_host(in_ws(1, Some("s2")), cx));
    assert_eq!(names(cx), None);
    chat.reply(
        "/api/sessions/s1/agents",
        200,
        json!({ "agents": [{ "name": "beta-only" }] }),
    );
    settle(cx);
    click(cx, "status-line-agent");
    assert_eq!(names(cx), Some(vec!["beta-only".to_owned()]));
    view.update(cx, |v, cx| v.set_host(in_ws(1, None), cx));
    assert_eq!(names(cx), None, "the chat was left");
}

#[gpui::test]
fn the_agent_picker_shows_none_for_a_failed_list_and_loads_without_a_session_never() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    click(cx, "status-line-agent");
    assert!(drawn(cx, "agent-picker-empty"), "a failed fetch lists none");
    assert_eq!(
        view.read_with(cx, |v, _| v.agents().map(<[_]>::len)),
        Some(0)
    );

    let mut app2 = self::app();
    let none = FixtureStatus::new("s1");
    none.update(|s| s.session_id = None);
    let (_, cx2, _) = open(&mut app2, &none, host(), 1200.);
    click(cx2, "status-line-agent");
    assert!(drawn(cx2, "agent-picker-loading"), "no session: loading");
    assert!(
        none.requests()
            .iter()
            .all(|(_, u, _)| !u.ends_with("/agents"))
    );
}

#[gpui::test]
fn the_notify_menu_reads_the_prefs_blocks_snoozes_and_tests() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let url = "/api/sessions/s1/notification-prefs";
    chat.reply_to(
        "GET",
        url,
        200,
        json!({ "sessionId": "s1", "blocked": false, "snoozeUntil": null }),
    );
    chat.reply_to(
        "POST",
        url,
        200,
        json!({ "sessionId": "s1", "blocked": true, "snoozeUntil": null }),
    );
    chat.reply_to("PATCH", "/api/workspaces/wks_a", 200, json!({}));
    let (view, cx, events) = open(&mut app, &chat, host(), 1200.);
    assert!(drawn(cx, "session-notify-bell-on"), "workspace on, granted");
    click(cx, "session-notify-trigger");
    assert!(drawn(cx, "session-notify-menu"));
    assert_eq!(requests_to(&chat, url), vec![("GET".into(), None)]);

    click(cx, "session-notify-block");
    assert_eq!(
        requests_to(&chat, url)[1],
        (
            "POST".into(),
            Some(json!({ "blocked": true, "snoozeMinutes": null }))
        )
    );
    assert!(view.read_with(cx, |v, _| v.notify_model().blocked));
    assert!(drawn(cx, "session-notify-bell-off"), "blocked: muted");
    assert_eq!(
        view.read_with(cx, |v, _| v.notify_model().trigger_title),
        "Notifications blocked for this session"
    );

    // A snooze from a new reply: 15 min, the check on its row.
    chat.reply_to(
        "POST",
        url,
        200,
        json!({ "sessionId": "s1", "blocked": false, "snoozeUntil": T0 + 15. * 60_000. }),
    );
    view.update(cx, |v, cx| {
        v.patch_notify(claudius_status::notify::Patch::snooze(15.), cx)
    });
    settle(cx);
    assert_eq!(
        requests_to(&chat, url)[2].1,
        Some(json!({ "snoozeMinutes": 15, "blocked": false }))
    );
    let m = view.read_with(cx, |v, _| v.notify_model());
    assert_eq!(m.snoozed_until, Some(T0 + 15. * 60_000.));
    assert!(m.snoozes[0].2, "15 min is checked");
    assert!(drawn(cx, "session-notify-clear"));
    assert_eq!(
        m.clear_label.as_deref(),
        Some("Clear snooze (resumes at 9:15:00 AM)")
    );

    click(cx, "session-notify-workspace");
    let patch: Vec<_> = requests_to(&chat, "/api/workspaces/wks_a")
        .into_iter()
        .filter(|r| r.0 == "PATCH")
        .collect();
    assert_eq!(
        patch,
        vec![(
            "PATCH".into(),
            Some(json!({ "defaults": { "model": "opus", "notifications": { "enabled": false } } }))
        )]
    );
    assert_eq!(taken(&events), vec![StatusEvent::RefreshWorkspaces]);

    click(cx, "session-notify-test");
    assert!(view.read_with(cx, |v, _| v.test_sent()));
    assert!(matches!(
        taken(&events).as_slice(),
        [StatusEvent::TestNotification { .. }]
    ));
    advance(cx, 3_000);
    assert!(!view.read_with(cx, |v, _| v.test_sent()), "Sent clears");
}

/// The focus a middle-button press on `selector` leaves: GPUI focuses a
/// focusable element on any button's press and only a left press clicks.
fn press_focus(cx: &mut VisualTestContext, selector: &'static str) -> Option<FocusHandle> {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_down(b.center(), MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(b.center(), MouseButton::Middle, Modifiers::none());
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// Tab (what gpui-kit's `Root` binds it to) from `from`.
fn tab_from(cx: &mut VisualTestContext, from: &FocusHandle) -> Option<FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        window.focus_next(cx);
    });
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

#[gpui::test]
fn blocked_snooze_rows_leave_the_tab_order() {
    // `<button disabled={blocked || loading}>` (SessionNotifyMenu.tsx:304)
    // is no Tab stop (T07b2d6): Tab from "Block this session" reaches the
    // first snooze row, and passes all four by once the session is blocked.
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let url = "/api/sessions/s1/notification-prefs";
    chat.reply_to(
        "GET",
        url,
        200,
        json!({ "sessionId": "s1", "blocked": false }),
    );
    chat.reply_to(
        "POST",
        url,
        200,
        json!({ "sessionId": "s1", "blocked": true }),
    );
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    click(cx, "session-notify-trigger");
    let block = press_focus(cx, "session-notify-block").expect("Block is focusable");
    let rows: Vec<FocusHandle> = [
        "session-notify-snooze-15",
        "session-notify-snooze-60",
        "session-notify-snooze-120",
        "session-notify-snooze-720",
    ]
    .into_iter()
    .map(|row| press_focus(cx, row).unwrap_or_else(|| panic!("{row} is focusable")))
    .collect();
    assert_eq!(tab_from(cx, &block), Some(rows[0].clone()));
    assert_eq!(tab_from(cx, &rows[0]), Some(rows[1].clone()));

    click(cx, "session-notify-block");
    assert!(view.read_with(cx, |v, _| v.notify_model().snooze_disabled));
    assert!(drawn(cx, "session-notify-menu"));
    let next = tab_from(cx, &block);
    assert!(next.is_some() && next != Some(block.clone()));
    assert!(
        !rows.contains(next.as_ref().unwrap()),
        "Tab passes the disabled snooze rows by"
    );

    chat.reply_to(
        "POST",
        url,
        200,
        json!({ "sessionId": "s1", "blocked": false }),
    );
    click(cx, "session-notify-block");
    assert!(!view.read_with(cx, |v, _| v.notify_model().snooze_disabled));
    assert_eq!(tab_from(cx, &block), Some(rows[0].clone()));
}

#[gpui::test]
fn a_failed_prefs_post_fetches_them_again() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let url = "/api/sessions/s1/notification-prefs";
    chat.reply_to("GET", url, 200, json!({ "blocked": false }));
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    click(cx, "session-notify-trigger");
    click(cx, "session-notify-block");
    let methods: Vec<String> = requests_to(&chat, url).into_iter().map(|r| r.0).collect();
    assert_eq!(
        methods,
        ["GET", "POST", "GET"],
        "the POST failed: refetched"
    );
    // The refetch's prefs replace the optimistic ones.
    assert!(!view.read_with(cx, |v, _| v.notify_model().blocked));
}

#[gpui::test]
fn the_prefs_load_on_each_open_not_on_each_change() {
    // `fetchKey = open && sessionId ? sessionId : null` bumps the trigger
    // when it changes (SessionNotifyMenu.tsx:98): one GET per opening for
    // the session, none for a change of the chat that keeps it; the
    // snooze rows are enabled once it lands (`disabled={blocked ||
    // loading}`, :304).
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let url = "/api/sessions/s1/notification-prefs";
    chat.reply_to("GET", url, 200, json!({ "blocked": false }));
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    let gets = |chat: &FixtureStatus| requests_to(chat, url).len();
    click(cx, "session-notify-trigger");
    assert_eq!(gets(&chat), 1);
    assert!(!view.read_with(cx, |v, _| v.notify_model().snooze_disabled));
    chat.update(|s| s.model = json!("claude-sonnet-4-5"));
    settle(cx);
    assert_eq!(gets(&chat), 1, "the same session: no refetch");
    click(cx, "session-notify-trigger");
    assert!(!drawn(cx, "session-notify-menu"));
    click(cx, "session-notify-trigger");
    assert_eq!(gets(&chat), 2, "opened again: fetched again");
}

#[gpui::test]
fn a_refused_prefs_post_keeps_the_optimistic_prefs() {
    // `if (res.ok) { setPrefs(data) }` with no else, the refetch only in
    // the `catch` (SessionNotifyMenu.tsx:183): a non-2xx answer neither
    // replaces the optimistic prefs nor refetches them.
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let url = "/api/sessions/s1/notification-prefs";
    chat.reply_to("GET", url, 200, json!({ "blocked": false }));
    chat.reply_to("POST", url, 500, json!({ "error": "nope" }));
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    click(cx, "session-notify-trigger");
    click(cx, "session-notify-block");
    let methods: Vec<String> = requests_to(&chat, url).into_iter().map(|r| r.0).collect();
    assert_eq!(methods, ["GET", "POST"]);
    assert!(view.read_with(cx, |v, _| v.notify_model().blocked));
}

#[gpui::test]
fn copy_session_id_writes_the_clipboard_and_says_copied() {
    let mut app = app();
    let chat = FixtureStatus::new("s1-session");
    let (view, cx, _) = open(&mut app, &chat, host(), 1400.);
    assert!(drawn(cx, "status-line-copy-label"), "wide: labelled");
    click(cx, "status-line-copy");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some("s1-session".into())
    );
    assert!(view.read_with(cx, |v, _| v.copied()));
    advance(cx, 1_400);
    assert!(view.read_with(cx, |v, _| v.copied()));
    advance(cx, 100);
    assert!(!view.read_with(cx, |v, _| v.copied()), "1.5 s later");

    let mut app2 = self::app();
    let none = FixtureStatus::new("s1");
    none.update(|s| s.session_id = None);
    let (_, cx2, _) = open(&mut app2, &none, host(), 1400.);
    assert!(!drawn(cx2, "status-line-copy"), "no session: no button");
}

#[gpui::test]
fn the_focus_toggle_cycles_and_zen_keeps_only_it() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let (view, cx, events) = open(&mut app, &chat, host(), 1200.);
    assert!(drawn(cx, "focus-toggle-off"));
    click(cx, "focus-toggle");
    assert_eq!(taken(&events), vec![StatusEvent::CycleFocus]);

    let zen = StatusHost {
        focus: Focus::Zen,
        ..host()
    };
    view.update(cx, |v, cx| v.set_host(zen, cx));
    settle(cx);
    assert!(drawn(cx, "focus-toggle-zen"));
    assert!(drawn(cx, "focus-toggle-label"), "zen: always labelled");
    for gone in [
        "mode-selector-trigger",
        "verbose-selector",
        "status-line-copy",
        "session-notify-trigger",
    ] {
        assert!(!drawn(cx, gone), "{gone} hides in zen");
    }
    assert!(drawn(cx, "status-line-workspace"), "the left side stays");
    assert!(drawn(cx, "session-picker-button"));
}

#[gpui::test]
fn the_verbose_selector_reads_the_cache_then_the_server_and_saves() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.reply_to(
        "GET",
        "/api/workspaces/wks_a",
        200,
        json!({ "id": "wks_a", "defaults": { "verbose": "verbose", "model": "x" } }),
    );
    let h = StatusHost {
        verbose_cache: Some("compact".into()),
        ..host()
    };
    let (view, cx, events) = open(&mut app, &chat, h, 1200.);
    // The server's level wins over the cache, and is cached.
    assert_eq!(
        view.read_with(cx, |v, _| v.verbose_level()),
        Verbose::Verbose
    );
    assert_eq!(
        taken(&events),
        vec![StatusEvent::Store {
            key: "claudius.verbose.wks_a".into(),
            value: "verbose".into()
        }]
    );
    assert!(drawn(cx, "verbose-selector-verbose"));
    click(cx, "verbose-selector");
    assert!(drawn(cx, "verbose-selector-menu"));
    assert!(drawn(cx, "verbose-option-ultra-compact"));
    click(cx, "verbose-option-ultra-compact");
    assert!(!drawn(cx, "verbose-selector-menu"));
    assert_eq!(
        view.read_with(cx, |v, _| v.verbose_level()),
        Verbose::UltraCompact
    );
    assert_eq!(
        taken(&events),
        vec![StatusEvent::Store {
            key: "claudius.verbose.wks_a".into(),
            value: "ultra-compact".into()
        }]
    );
    let reqs = requests_to(&chat, "/api/workspaces/wks_a");
    assert_eq!(reqs.len(), 3, "the reconcile, the read, the PATCH");
    assert_eq!(
        reqs[2],
        (
            "PATCH".into(),
            Some(json!({ "defaults": { "verbose": "ultra-compact", "model": "x" } }))
        )
    );
    // The same level only closes.
    click(cx, "verbose-selector");
    click(cx, "verbose-option-ultra-compact");
    assert_eq!(requests_to(&chat, "/api/workspaces/wks_a").len(), 3);
}

#[gpui::test]
fn another_workspace_reads_its_own_level() {
    // `useVerbose(workspaceId)`'s effects run again for a new id
    // (useVerbose.ts:100-140): its cache, then its server level.
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.reply_to(
        "GET",
        "/api/workspaces/wks_a",
        200,
        json!({ "defaults": { "verbose": "compact" } }),
    );
    chat.reply_to(
        "GET",
        "/api/workspaces/wks_b",
        200,
        json!({ "defaults": { "verbose": "verbose" } }),
    );
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    assert_eq!(
        view.read_with(cx, |v, _| v.verbose_level()),
        Verbose::Compact
    );
    let h = host();
    let b = h.workspaces[1].clone();
    view.update(cx, |v, cx| {
        v.set_host(
            StatusHost {
                workspace: Some(b),
                active_id: Some("wks_b".into()),
                ..h
            },
            cx,
        )
    });
    settle(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.verbose_level()),
        Verbose::Verbose
    );
    assert_eq!(requests_to(&chat, "/api/workspaces/wks_b").len(), 1);
}

#[gpui::test]
fn a_failed_reconcile_keeps_the_cached_level() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let h = StatusHost {
        verbose_cache: Some("compact".into()),
        ..host()
    };
    let (view, cx, events) = open(&mut app, &chat, h, 1200.);
    assert_eq!(
        view.read_with(cx, |v, _| v.verbose_level()),
        Verbose::Compact
    );
    assert!(taken(&events).is_empty());
}

#[gpui::test]
fn the_done_time_reads_the_clock_settings() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.update(|s| {
        s.cwd = json!("/work");
        s.last_turn_completed_at = Some(T0);
    });
    chat.reply(
        &claudius_status::picker::settings_url(Some("/work")).unwrap(),
        200,
        json!({ "settings": { "timeFormat": "24-hour", "timeZone": "Asia/Kolkata" } }),
    );
    let (view, cx, _) = open(&mut app, &chat, host(), 1400.);
    assert_eq!(
        view.read_with(cx, |v, _| v.model().unwrap().done_at),
        Some("14:30".into())
    );
    assert!(drawn(cx, "status-line-done"));
}

fn models(fast: bool) -> Value {
    json!({ "models": [{ "value": "opus", "supportsFastMode": fast }] })
}

#[gpui::test]
fn a_fast_claim_follows_the_session_its_model_list_loaded_for() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.model = json!("opus"));
    chat.reply("/api/sessions/s1/model", 200, models(false));
    chat.reply("/api/sessions/s2/model", 200, models(true));
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    assert!(
        view.read_with(cx, |v, _| v.claims_fast()),
        "nothing loaded: claims"
    );
    click(cx, "status-line-model");
    assert!(
        !view.read_with(cx, |v, _| v.claims_fast()),
        "s1's list: opus has no fast mode"
    );
    // Another session (the picker closed: an open one would fetch the new
    // session's list, U09j): s1's list doesn't count for it.
    view.update(cx, |v, cx| v.close(cx));
    chat.update(|s| s.session_id = Some("s2".into()));
    settle(cx);
    assert!(
        view.read_with(cx, |v, _| v.claims_fast()),
        "s2: unknown, claims"
    );
    // A failed load keeps the last list (and its session).
    view.update(cx, |v, cx| v.close(cx));
    chat.fail("/api/sessions/s2/model");
    click(cx, "status-line-model");
    assert_eq!(
        view.read_with(cx, |v, _| v.fast_models().map(|f| f.0.clone())),
        Some(Some("s1".into()))
    );
    assert!(view.read_with(cx, |v, _| v.claims_fast()));
    // Back on s1, its list counts again.
    chat.update(|s| s.session_id = Some("s1".into()));
    settle(cx);
    assert!(!view.read_with(cx, |v, _| v.claims_fast()));
}

#[gpui::test]
fn a_model_list_that_lands_after_a_switch_is_not_remembered() {
    // The picker's fetch is aborted by the switch (ModelPicker's effect
    // cleanup), so `onModelsLoaded` never records it as the old
    // session's list (SessionCard.tsx:336).
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.model = json!("opus"));
    chat.reply("/api/sessions/s1/model", 200, models(false));
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    view.update(cx, |v, cx| {
        v.toggle(Popup::Model, cx);
        // The switch reaches the line before the list does.
        chat.update(|s| s.session_id = Some("s2".into()));
        v.set_host(
            StatusHost {
                tab: Some("s2".into()),
                ..host()
            },
            cx,
        );
    });
    settle(cx);
    assert_eq!(view.read_with(cx, |v, _| v.fast_models().cloned()), None);
    // (Closed first: the open picker would fetch s1's list again, U09j.)
    view.update(cx, |v, cx| v.close(cx));
    chat.update(|s| s.session_id = Some("s1".into()));
    settle(cx);
    assert!(
        view.read_with(cx, |v, _| v.claims_fast()),
        "s1's aborted list counts for nothing: unknown, claims"
    );
}

/// GF657: one resize across 1024 px, and no redraw but the view's own.
#[test]
fn one_resize_gives_the_row_its_other_form() {
    let mut app = app();
    let (_view, cx, _) = open(&mut app, &FixtureStatus::new("s1"), host(), 1400.);
    assert!(drawn(cx, "mode-selector-label"));
    for (width, wide) in [(900., false), (1400., true)] {
        cx.simulate_resize(size(px(width), px(720.)));
        cx.run_until_parked();
        // Nothing of the window is old (GF670).
        claudius_a11y::redraw::assert_shown(cx, "after the resize");
        assert_eq!(drawn(cx, "mode-selector-label"), wide, "{width}");
    }
}

/// GF142: a level that couldn't be read is asked for again when the chat is
/// next shown, and coming back to a chat reads what changed meanwhile.
#[gpui::test]
fn a_level_that_was_not_read_is_asked_for_again() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let url = "/api/workspaces/wks_a";
    chat.reply_to("GET", url, 500, json!({ "error": "not yet" }));
    let (view, cx, _) = open(&mut app, &chat, host(), 1200.);
    let level = |v: &StatusLineView, _: &gpui::App| v.verbose_level();
    let first = view.read_with(cx, level);
    assert_ne!(first, Verbose::Compact);
    let answer = json!({ "defaults": { "verbose": "compact" } });
    chat.reply_to("GET", url, 200, answer);
    let tab = |id: &str| StatusHost {
        tab: Some(id.into()),
        ..host()
    };
    view.update(cx, |v, cx| v.set_host(tab("s2"), cx));
    settle(cx);
    assert_eq!(view.read_with(cx, level), Verbose::Compact);
    // Read: another tab of the same workspace doesn't ask.
    let asked = requests_to(&chat, url).len();
    view.update(cx, |v, cx| v.set_host(tab("s3"), cx));
    settle(cx);
    assert_eq!(requests_to(&chat, url).len(), asked);

    // Another page (no chat), then back: what the server has now.
    let away = StatusHost {
        workspace: None,
        ..host()
    };
    view.update(cx, |v, cx| v.set_host(away, cx));
    settle(cx);
    let answer = json!({ "defaults": { "verbose": "verbose" } });
    chat.reply_to("GET", url, 200, answer);
    view.update(cx, |v, cx| v.set_host(host(), cx));
    settle(cx);
    assert_eq!(view.read_with(cx, level), Verbose::Verbose);
}
