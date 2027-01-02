//! The MCP page in a headless window (`TestAppContext`, CoreText) over the
//! fixture: the reads on mount, the rows and their badges, every state
//! (loading, empty, the read's error, the live-status error, a save in
//! flight, a failed save), the add / remove / reconnect / enable-disable
//! requests and their delayed refreshes, and the Chat link. The e2e specs'
//! checks (reconnect all, the source, needs-auth and UI badges, the
//! whitespace warning) are here too. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-app/tests/support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_gpui_theme::tracking::{TRACKING_WIDE, letter_spacing, tracked_width};
use claudius_gpui_theme::{ThemeName, fonts};
use claudius_mcp::McpData;
use claudius_mcp::RouteInfo;
use claudius_mcp::fixture::{
    Call, DEMO_CWD, DEMO_SESSION, DEMO_SIGN_IN, DEMO_WORKSPACE, FixtureMcpData, Gate, demo_route,
};
use claudius_mcp::form::Transport;
use claudius_mcp::page::{McpPage, SIGN_IN_CHECK_MS};
use claudius_mcp::types::{ConfiguredServer, McpConfigFileError, Scope};
use claudius_mcp::view::{Field, FormSelect, McpEvent, McpScreen};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    screen: Entity<McpScreen>,
    data: FixtureMcpData,
    events: Arc<Mutex<Vec<McpEvent>>>,
    cx: VisualTestContext,
}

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

fn open(app: &mut TestAppContext, data: FixtureMcpData) -> Ui {
    let mcp: Arc<dyn McpData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| McpScreen::new(mcp, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(1600.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &McpEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&McpPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn fill(&mut self, field: Field, text: &str) {
        let screen = self.screen.clone();
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| s.fill(field, &text, window, cx));
        });
        self.settle();
    }

    fn advance(&mut self, ms: u64) {
        self.cx.executor().advance_clock(Duration::from_millis(ms));
        self.settle();
    }

    fn lists(&self) -> usize {
        self.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::List { .. }))
            .count()
    }
}

#[test]
fn mounting_reads_the_sessions_then_the_list_with_the_session() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    assert_eq!(
        ui.data.calls(),
        [
            Call::Sessions,
            Call::List {
                cwd: DEMO_CWD.into(),
                session: None
            },
            Call::List {
                cwd: DEMO_CWD.into(),
                session: Some(DEMO_SESSION.into())
            },
        ]
    );
    assert!(ui.drawn("mcp-screen"));
    assert!(ui.drawn("mcp-list"));
    assert!(!ui.drawn("mcp-loading"));
    assert!(!ui.drawn("mcp-no-session"));
    assert!(!ui.drawn("mcp-empty"));
    // Every row, its status badge; configured servers have Remove, while the
    // live-only SDK server shows a management hint instead of a dead Remove.
    for name in [
        "claudius_goal",
        "docs",
        "github",
        "linear",
        "postgres",
        "sentry",
        "widgets",
    ] {
        assert!(ui.drawn(&format!("mcp-row-{name}")), "{name}");
        assert!(ui.drawn(&format!("mcp-status-badge-{name}")), "{name}");
        if name == "claudius_goal" {
            assert!(!ui.drawn("mcp-remove-claudius_goal"));
            assert!(ui.drawn("mcp-remove-hint-claudius_goal"));
        } else {
            assert!(ui.drawn(&format!("mcp-remove-{name}")), "{name}");
        }
    }
    // The source badges (SDK 0.3.274), the reconnect / toggle buttons:
    // a disabled server has no Reconnect.
    assert!(ui.drawn("mcp-source-badge-claudius_goal"));
    assert!(ui.drawn("mcp-source-badge-linear"));
    assert!(ui.drawn("mcp-reconnect-github"));
    assert!(!ui.drawn("mcp-reconnect-sentry"));
    assert!(ui.drawn("mcp-toggle-sentry"));
    // "Reconnect all (2)": docs failed, linear needs auth (CC 2.1.284).
    assert!(ui.drawn("mcp-reconnect-all"));
    assert_eq!(ui.page(|p| p.needs_reconnect_count()), 2);
    let names: Vec<String> = ui.page(|p| p.rows().into_iter().map(|r| r.server.name).collect());
    assert_eq!(
        names,
        [
            "claudius_goal",
            "docs",
            "github",
            "linear",
            "postgres",
            "sentry",
            "widgets"
        ]
    );
}

#[test]
fn without_a_live_session_the_notice_shows_and_the_live_buttons_hide() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_sessions(json!([{"id": "x", "cwd": "/elsewhere"}]));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("mcp-no-session"));
    assert_eq!(ui.lists(), 1);
    // No session: no status, so no badges and no live buttons.
    assert!(ui.drawn("mcp-row-github"));
    assert!(!ui.drawn("mcp-status-badge-github"));
    assert!(!ui.drawn("mcp-reconnect-github"));
    assert!(!ui.drawn("mcp-toggle-github"));
    assert!(!ui.drawn("mcp-reconnect-all"));
    assert!(!ui.drawn("mcp-row-claudius_goal"));
}

#[test]
fn no_servers_is_the_empty_state() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::empty());
    assert!(ui.drawn("mcp-empty"));
    assert!(ui.drawn("mcp-no-session"));
    assert!(!ui.drawn("mcp-list"));
    assert!(!ui.drawn("mcp-reconnect-all"));
}

#[test]
fn loading_shows_until_the_list_answers() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("mcp-loading"));
    // Nothing read yet: the empty state under "loading…", as the TS.
    assert!(ui.drawn("mcp-empty"));
    data.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("mcp-loading"));
    assert!(ui.drawn("mcp-list"));
    // Refresh: loading again until it answers.
    data.hold(Gate::List);
    ui.click("mcp-refresh");
    assert!(ui.drawn("mcp-loading"));
    assert!(ui.drawn("mcp-list"));
    data.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("mcp-loading"));
}

#[test]
fn a_failed_read_shows_its_error_in_the_header() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.fail_list(Some("HTTP 500"));
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("mcp-error"));
    assert_eq!(ui.page(|p| p.error.clone()).as_deref(), Some("HTTP 500"));
    assert!(ui.drawn("mcp-empty"));
    data.fail_list(None);
    ui.click("mcp-refresh");
    assert!(!ui.drawn("mcp-error"));
    assert!(ui.drawn("mcp-list"));
}

#[test]
fn a_live_status_error_shows_beside_the_configured_rows() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_status_error(Some("Query closed before response received"));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("mcp-status-error"));
    assert_eq!(
        ui.page(|p| p.status_error.clone()).as_deref(),
        Some("Query closed before response received")
    );
    assert!(ui.drawn("mcp-row-github"));
    assert!(!ui.drawn("mcp-status-badge-github"));
}

/// GF904: a description's line breaks are spaces, as in a browser.
#[test]
fn a_tool_s_description_is_one_line() {
    let heights = [
        "first second",
        "first\nsecond\n\nthird\n- a\n- b\n- c\n- d\n- e\nend",
    ]
    .map(|text| {
        let mut app = app();
        let data = FixtureMcpData::demo();
        data.set_status(vec![json!({
            "name": "widgets", "status": "connected", "source": "project",
            "tools": [{"name": "t", "description": text}],
        })]);
        let mut ui = open(&mut app, data);
        ui.click("mcp-row-widgets");
        let tools = ui.cx.debug_bounds("mcp-tools-widgets").expect("drawn");
        tools.size.height
    });
    assert_eq!(heights[1], heights[0]);
}

#[test]
fn a_row_expands_to_its_target_error_warning_info_config_and_tools() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    assert!(!ui.drawn("mcp-details-widgets"));
    ui.click("mcp-row-widgets");
    assert!(ui.drawn("mcp-details-widgets"));
    assert!(ui.drawn("mcp-target-widgets"));
    assert!(ui.drawn("mcp-server-info"));
    assert!(ui.drawn("mcp-tools-widgets"));
    // The UI badge only on the tool with a `ui://` resource (SDK 0.3.280).
    assert!(ui.drawn("mcp-tool-ui-badge-render_dashboard"));
    assert!(!ui.drawn("mcp-tool-ui-badge-list_widgets"));
    // Raw config is closed until its summary is clicked.
    assert!(!ui.drawn("mcp-raw-config-widgets"));
    ui.click("mcp-raw-widgets");
    assert!(ui.drawn("mcp-raw-config-widgets"));
    // Collapsing the row closes it.
    ui.click("mcp-row-widgets");
    assert!(!ui.drawn("mcp-details-widgets"));
    ui.click("mcp-row-widgets");
    assert!(!ui.drawn("mcp-raw-config-widgets"));
    // The failed server's error, the whitespace warning (CC 2.1.218).
    ui.click("mcp-row-docs");
    assert!(ui.drawn("mcp-server-error"));
    assert!(!ui.drawn("mcp-whitespace-warning"));
    ui.click("mcp-row-postgres");
    assert!(ui.drawn("mcp-whitespace-warning"));
    // A live-only row has no target.
    ui.click("mcp-row-claudius_goal");
    assert!(ui.drawn("mcp-details-claudius_goal"));
    assert!(!ui.drawn("mcp-target-claudius_goal"));
}

#[test]
fn add_checks_the_form_then_posts_and_closes() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    assert!(!ui.drawn("mcp-form"));
    ui.click("mcp-add");
    assert!(ui.drawn("mcp-form"));
    assert!(ui.drawn("mcp-form-command"));
    assert!(!ui.drawn("mcp-form-url"));
    // Nothing typed.
    ui.click("mcp-form-save");
    assert!(ui.drawn("mcp-form-error"));
    assert_eq!(
        ui.page(|p| p.form.error.clone()).as_deref(),
        Some("Name required")
    );
    ui.fill(Field::Name, "filesystem");
    ui.click("mcp-form-save");
    assert_eq!(
        ui.page(|p| p.form.error.clone()).as_deref(),
        Some("Command required for stdio")
    );
    ui.fill(Field::Command, "npx");
    ui.fill(
        Field::Args,
        "-y @modelcontextprotocol/server-filesystem /tmp",
    );
    ui.fill(Field::Env, "{\"LOG\": 1}");
    ui.click("mcp-form-scope");
    ui.click("mcp-form-scope-user");
    ui.click("mcp-form-always-load");
    ui.data.clear_calls();
    ui.click("mcp-form-save");
    let calls = ui.data.calls();
    assert_eq!(
        calls[0],
        Call::Upsert {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            name: "filesystem".into(),
            config: json!({
                "type": "stdio",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"],
                "env": {"LOG": "1"},
                "alwaysLoad": true
            })
        }
    );
    // Ok: the list is read again and the form closes.
    assert!(matches!(calls[1], Call::List { .. }));
    assert!(!ui.drawn("mcp-form"));
    assert!(ui.drawn("mcp-row-filesystem"));
    // Opening it again starts empty.
    ui.click("mcp-add");
    let texts = ui.cx.read(|cx| ui.screen.read(cx).texts(cx));
    assert_eq!(texts, Default::default());
    assert!(!ui.page(|p| p.form.always_load));
}

#[test]
fn the_http_form_posts_headers_and_enter_submits() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-add");
    ui.click("mcp-form-transport");
    ui.click("mcp-form-transport-http");
    assert!(ui.drawn("mcp-form-url"));
    assert!(ui.drawn("mcp-form-headers"));
    assert!(!ui.drawn("mcp-form-command"));
    ui.fill(Field::Name, "api");
    ui.fill(Field::Url, "https://example.com/mcp");
    ui.fill(Field::Headers, "{\"Authorization\": Bearer}");
    ui.click("mcp-form-save");
    assert_eq!(
        ui.page(|p| p.form.error.clone()).as_deref(),
        Some("headers: Unexpected token 'B', ...\"ization\": Bearer}\" is not valid JSON")
    );
    ui.fill(Field::Headers, "{\"Authorization\": \"Bearer t\"}");
    ui.click("mcp-bare-elicitation");
    ui.data.clear_calls();
    // Enter in the URL field submits, as in a `<form>`.
    ui.click("mcp-form-url");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Upsert {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            name: "api".into(),
            config: json!({
                "type": "http",
                "url": "https://example.com/mcp",
                "headers": {"Authorization": "Bearer t"},
                "bareElicitationCapability": true
            })
        })
    );
    assert!(!ui.drawn("mcp-form"));
}

#[test]
fn a_save_in_flight_says_saving_and_sends_once() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.hold(Gate::Upsert);
    let mut ui = open(&mut app, data.clone());
    ui.click("mcp-add");
    ui.click("mcp-form-transport");
    ui.click("mcp-form-transport-sse");
    ui.fill(Field::Name, "events");
    ui.fill(Field::Url, "https://e/sse");
    ui.click("mcp-form-save");
    assert!(ui.page(|p| p.form.submitting));
    assert!(ui.drawn("mcp-form"));
    // Disabled: a second click sends nothing.
    ui.click("mcp-form-save");
    let upserts = |d: &FixtureMcpData| {
        d.calls()
            .iter()
            .filter(|c| matches!(c, Call::Upsert { .. }))
            .count()
    };
    assert_eq!(upserts(&data), 1);
    data.release(Gate::Upsert);
    ui.settle();
    assert!(!ui.drawn("mcp-form"));
    assert!(ui.drawn("mcp-row-events"));
}

#[test]
fn a_failed_save_keeps_the_form_with_save_enabled() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_upsert_ok(false);
    let mut ui = open(&mut app, data.clone());
    ui.click("mcp-add");
    ui.fill(Field::Name, "x");
    ui.fill(Field::Command, "x");
    let lists = ui.lists();
    ui.click("mcp-form-save");
    assert!(ui.drawn("mcp-form"));
    assert!(!ui.page(|p| p.form.submitting));
    // CC 2.1.327 — a failed save shows the error in the form, and doesn't re-read.
    assert!(ui.drawn("mcp-form-error"));
    assert_eq!(ui.lists(), lists);
    // What was typed stays; Save works again.
    let texts = ui.cx.read(|cx| ui.screen.read(cx).texts(cx));
    assert_eq!((texts.name.as_str(), texts.command.as_str()), ("x", "x"));
    data.set_upsert_ok(true);
    ui.click("mcp-form-save");
    assert!(!ui.drawn("mcp-form"));
}

#[test]
fn cancel_closes_the_form() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-add");
    ui.fill(Field::Name, "x");
    ui.click("mcp-form-cancel");
    assert!(!ui.drawn("mcp-form"));
    // The header's Add toggles it too.
    ui.click("mcp-add");
    assert!(ui.drawn("mcp-form"));
    ui.click("mcp-add");
    assert!(!ui.drawn("mcp-form"));
}

#[test]
fn remove_asks_first_then_deletes() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-remove-linear");
    assert!(ui.drawn("mcp-confirm"));
    assert_eq!(
        ui.page(|p| p.confirm.clone().map(|c| c.message)).as_deref(),
        Some("Remove MCP server \"linear\" from Project (.mcp.json)?")
    );
    ui.data.clear_calls();
    ui.click("mcp-confirm-cancel");
    assert!(!ui.drawn("mcp-confirm"));
    assert!(ui.data.calls().is_empty());
    ui.click("mcp-remove-linear");
    ui.click("mcp-confirm-ok");
    let calls = ui.data.calls();
    assert_eq!(
        calls[0],
        Call::Remove {
            scope: "project".into(),
            cwd: DEMO_CWD.into(),
            name: "linear".into()
        }
    );
    assert!(matches!(calls[1], Call::List { .. }));
    assert!(!ui.data.servers().iter().any(|s| s.name == "linear"));
    // A live-only row has no Remove button, only a management hint (CC 2.1.330).
    assert!(!ui.drawn("mcp-remove-claudius_goal"));
    assert!(ui.drawn("mcp-remove-hint-claudius_goal"));
    // A failed remove shows the error on that row.
    ui.data.set_remove_error(Some("file is read-only"));
    ui.click("mcp-remove-github");
    ui.click("mcp-confirm-ok");
    assert!(ui.drawn("mcp-remove-error-github"));
}

#[test]
fn reconnect_refreshes_800ms_later() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    let lists = ui.lists();
    ui.click("mcp-reconnect-docs");
    assert!(ui.data.calls().contains(&Call::Reconnect {
        name: "docs".into(),
        session: DEMO_SESSION.into()
    }));
    assert_eq!(ui.lists(), lists);
    ui.advance(799);
    assert_eq!(ui.lists(), lists);
    ui.advance(1);
    assert_eq!(ui.lists(), lists + 1);
    // After refresh, docs is still failed so its row stays open with cause.
    assert!(ui.drawn("mcp-details-docs"));
    // A refused reconnect also refreshes 800ms later and shows the call error.
    ui.click("mcp-row-docs");
    assert!(!ui.drawn("mcp-details-docs"));
    ui.data.set_reconnect_error(Some("spawn npx ENOENT"));
    ui.click("mcp-reconnect-docs");
    assert!(ui.drawn("mcp-details-docs"));
    assert!(ui.drawn("mcp-reconnect-error-docs"));
    ui.advance(800);
    assert_eq!(ui.lists(), lists + 2);
}

#[test]
fn reconnect_all_retries_the_failed_and_unauthenticated_servers() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    // Even refused retries end in a refresh.
    data.set_reconnect_ok(false);
    let mut ui = open(&mut app, data);
    ui.data.clear_calls();
    ui.click("mcp-reconnect-all");
    let mut names: Vec<String> = ui
        .data
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Reconnect { name, .. } => Some(name),
            _ => None,
        })
        .collect();
    names.sort();
    assert_eq!(names, ["docs", "linear"]);
    assert!(!ui.page(|p| p.reconnecting_all));
    assert_eq!(ui.lists(), 0);
    ui.advance(800);
    assert_eq!(ui.lists(), 1);
}

#[test]
fn the_button_is_hidden_when_every_server_is_connected() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_status(vec![
        json!({"name": "docs", "status": "connected", "tools": []}),
    ]);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("mcp-status-badge-docs"));
    assert!(!ui.drawn("mcp-reconnect-all"));
}

#[test]
fn disable_and_enable_send_the_flag_and_refresh_500ms_later() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    let lists = ui.lists();
    ui.click("mcp-toggle-github");
    assert!(ui.data.calls().contains(&Call::Toggle {
        name: "github".into(),
        session: DEMO_SESSION.into(),
        enabled: false
    }));
    ui.advance(500);
    assert_eq!(ui.lists(), lists + 1);
    // The refreshed status: github is disabled now, so it offers Enable
    // and no Reconnect.
    assert!(!ui.drawn("mcp-reconnect-github"));
    ui.click("mcp-toggle-sentry");
    assert!(ui.data.calls().contains(&Call::Toggle {
        name: "sentry".into(),
        session: DEMO_SESSION.into(),
        enabled: true
    }));
    ui.advance(500);
    // Refused: no refresh.
    ui.data.set_toggle_ok(false);
    let lists = ui.lists();
    ui.click("mcp-toggle-github");
    ui.advance(1000);
    assert_eq!(ui.lists(), lists);
}

#[test]
fn the_chat_link_navigates_home() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-chat-link");
    assert_eq!(
        ui.events.lock().unwrap().as_slice(),
        [McpEvent::Navigate("/".into())]
    );
}

#[test]
fn leaving_the_route_unmounts_and_drops_late_answers() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("mcp-row-github");
    ui.click("mcp-reconnect-docs");
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| s.sync(None, ThemeName::Dark, cx));
    });
    ui.settle();
    assert!(ui.cx.read(|cx| screen.read(cx).page().is_none()));
    assert!(!ui.drawn("mcp-list"));
    // The reconnect's refresh timer belongs to the old mount.
    let lists = ui.lists();
    ui.advance(1000);
    assert_eq!(ui.lists(), lists);
    // Coming back reads everything again, rows closed.
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Light, cx));
    });
    ui.settle();
    assert_eq!(ui.lists(), lists + 2);
    assert!(!ui.page(|p| p.is_open("github")));
    // The same workspace again changes nothing.
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Light, cx));
    });
    ui.settle();
    assert_eq!(ui.lists(), lists + 2);
    // A refresh timer from before a quick remount doesn't reach the new
    // mount either.
    ui.click("mcp-reconnect-docs");
    let lists = ui.lists();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(None, ThemeName::Light, cx);
            s.sync(Some(demo_route()), ThemeName::Light, cx)
        });
    });
    ui.settle();
    assert_eq!(ui.lists(), lists + 2);
    ui.advance(1000);
    assert_eq!(ui.lists(), lists + 2);
    // Another workspace remounts over its own cwd.
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(
                Some(RouteInfo {
                    workspace: "wks_7b41e05c92aa".into(),
                    cwd: "/other".into(),
                }),
                ThemeName::Light,
                cx,
            )
        });
    });
    ui.settle();
    assert!(ui.data.calls().contains(&Call::List {
        cwd: "/other".into(),
        session: None
    }));
    assert!(ui.drawn("mcp-no-session"));
}

#[test]
fn servers_of_one_name_each_have_their_row() {
    let mut app = app();
    let data = FixtureMcpData::empty();
    let s = |scope: &str| ConfiguredServer::new(scope, "same", json!({"command": scope}));
    data.set_servers(vec![s("user"), s("project")]);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("mcp-row-same"));
    let rows = ui.page(|p| p.rows());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].server.scope, "project");
    assert!(ui.drawn("mcp-used-same"));
    let other = rows[1].key();
    assert!(ui.drawn(&format!("mcp-not-used-{other}")));
    // Each opens and is removed on its own.
    ui.click(&format!("mcp-row-{other}"));
    assert!(ui.page(|p| p.is_open(&other) && !p.is_open("same")));
    ui.click(&format!("mcp-remove-{other}"));
    let confirm = ui.page(|p| p.confirm.clone()).unwrap();
    assert_eq!(
        (confirm.scope.as_str(), confirm.name.as_str()),
        ("user", "same")
    );
}

#[test]
fn the_form_selects_take_the_browsers_keys() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-add");
    let open = |ui: &mut Ui| ui.cx.read(|cx| ui.screen.read(cx).select_open());
    // A press opens the scope list on the selected scope, in the TS's order
    // and words; Escape closes it.
    assert!(!ui.drawn("mcp-form-scope-list"));
    ui.click("mcp-form-scope");
    assert_eq!(open(&mut ui), Some(FormSelect::Scope));
    for s in ["project", "user", "local"] {
        assert!(ui.drawn(&format!("mcp-form-scope-{s}")), "{s}");
    }
    // On the Name field's line, and as Chromium draws the TS's `<select>`
    // with the field's `px-2 py-1.5 text-xs` (U21p13n): 32 px against the
    // field's 30, its 16 px line centred, its text 13 px in.
    let trigger = ui.cx.debug_bounds("mcp-form-scope").unwrap();
    let name = ui.cx.debug_bounds("mcp-form-name").unwrap();
    let text = ui.cx.debug_bounds("mcp-form-scope-text").unwrap();
    assert_eq!(
        (trigger.top(), trigger.size.height, name.size.height),
        (name.top(), gpui::px(32.), gpui::px(30.))
    );
    assert_eq!(
        (
            text.left() - trigger.left(),
            text.top() - trigger.top(),
            text.size.height
        ),
        (gpui::px(13.), gpui::px(8.), gpui::px(16.))
    );
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert_eq!(open(&mut ui), None);
    assert!(!ui.drawn("mcp-form-scope-list"));
    assert!(ui.drawn("mcp-form"), "the form stays");
    // Down opens it; Down Down Enter picks `local`.
    ui.cx.simulate_keystrokes("down down down enter");
    ui.settle();
    assert_eq!(ui.page(|p| p.form.scope), Scope::Local);
    assert_eq!(open(&mut ui), None);
    // Typing on the closed select picks: `u` is `user`.
    ui.cx.simulate_keystrokes("u");
    ui.settle();
    assert_eq!(ui.page(|p| p.form.scope), Scope::User);
    // The transport: a click opens, a click picks; the fields follow.
    ui.click("mcp-form-transport");
    assert_eq!(open(&mut ui), Some(FormSelect::Transport));
    ui.click("mcp-form-transport-sse");
    assert_eq!(open(&mut ui), None);
    assert_eq!(ui.page(|p| p.form.transport), Transport::Sse);
    assert!(ui.drawn("mcp-form-url"));
    // End Enter from the keyboard: `sse` again (the last); Home Enter: stdio.
    ui.cx.simulate_keystrokes("space home enter");
    ui.settle();
    assert_eq!(ui.page(|p| p.form.transport), Transport::Stdio);
    assert!(ui.drawn("mcp-form-command"));
    // Enter on the closed select submits the form (the checks first).
    ui.data.clear_calls();
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(
        ui.page(|p| p.form.error.clone()).as_deref(),
        Some("Name required")
    );
    ui.fill(Field::Name, "fs");
    ui.fill(Field::Command, "npx");
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.focus_select(FormSelect::Scope, window, cx))
    });
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Upsert {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            name: "fs".into(),
            config: json!({"type": "stdio", "command": "npx"})
        })
    );
    assert!(!ui.drawn("mcp-form"));
    // An open list whose form closes goes with it: by a press outside
    // (the header's Add) ...
    ui.click("mcp-add");
    ui.click("mcp-form-transport");
    assert_eq!(open(&mut ui), Some(FormSelect::Transport));
    ui.click("mcp-add");
    assert_eq!(open(&mut ui), None);
    ui.click("mcp-add");
    assert!(!ui.drawn("mcp-form-transport-list"));
    // ... or with no press at all (the model closed it).
    ui.click("mcp-form-transport");
    assert_eq!(open(&mut ui), Some(FormSelect::Transport));
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.act(McpPage::cancel_add, cx)));
    ui.settle();
    assert_eq!(open(&mut ui), None);
    ui.click("mcp-add");
    assert!(!ui.drawn("mcp-form-transport-list"));
}

#[test]
fn reconnect_all_spins_its_icon_while_in_flight() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("mcp-reconnect-all"));
    assert!(!ui.drawn("mcp-reconnect-all-spin"));

    data.hold(Gate::Reconnect);
    ui.click("mcp-reconnect-all");
    assert!(ui.page(|p| p.reconnecting_all));
    assert!(ui.drawn("mcp-reconnect-all-spin"));

    data.release(Gate::Reconnect);
    ui.settle();
    assert!(!ui.page(|p| p.reconnecting_all));
    assert!(!ui.drawn("mcp-reconnect-all-spin"));
}

#[test]
fn uppercase_badges_use_tracking_wide() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-row-widgets");

    let shaped_mono_10 = |ui: &mut Ui, text: &'static str| {
        ui.cx.update(|window, _cx| {
            let mut style = window.text_style();
            style.font_family = fonts::MONO.into();
            style.font_size = px(10.).into();
            let run = style.to_run(text.len());
            window
                .text_system()
                .shape_line(text.into(), px(10.), &[run], None)
                .width
        })
    };

    let spacing = letter_spacing(px(10.), TRACKING_WIDE);
    let chrome = px(14.); // border_1 (2px) + px(6.) * 2 (12px)

    let status_shaped = shaped_mono_10(&mut ui, "NEEDS-AUTH");
    let status_width = ui
        .cx
        .debug_bounds("mcp-status-badge-linear")
        .unwrap()
        .size
        .width;
    let status_expected = tracked_width(status_shaped, "NEEDS-AUTH".len(), spacing).ceil() + chrome;
    assert!(status_width > status_shaped.ceil() + chrome);
    assert_eq!(status_width, status_expected);

    let source_shaped = shaped_mono_10(&mut ui, "USER");
    let source_width = ui
        .cx
        .debug_bounds("mcp-source-badge-github")
        .unwrap()
        .size
        .width;
    let source_expected = tracked_width(source_shaped, "USER".len(), spacing).ceil() + chrome;
    assert!(source_width > source_shaped.ceil() + chrome);
    assert_eq!(source_width, source_expected);

    // Tool UI badge: LayoutPanelTop (10px) + gap (4px) + tracked("UI") + chrome (14px).
    let ui_shaped = shaped_mono_10(&mut ui, "UI");
    let ui_width = ui
        .cx
        .debug_bounds("mcp-tool-ui-badge-render_dashboard")
        .unwrap()
        .size
        .width;
    let ui_expected = tracked_width(ui_shaped, "UI".len(), spacing).ceil() + chrome + px(14.);
    assert!(ui_width > ui_shaped.ceil() + chrome + px(14.));
    assert_eq!(ui_width, ui_expected);
}

impl Ui {
    fn height(&mut self, selector: &str) -> f32 {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        f32::from(b.size.height)
    }

    /// A left-button drag from the centre of `selector` by `dy`, in steps.
    fn drag_by(&mut self, selector: &str, dy: f32) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let from = self.cx.debug_bounds(s).unwrap().center();
        self.cx
            .simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
        for step in 1..=4 {
            let at = from + gpui::point(px(0.), px(dy * step as f32 / 4.));
            self.cx
                .simulate_mouse_move(at, Some(gpui::MouseButton::Left), Modifiers::none());
            self.settle();
        }
        let to = from + gpui::point(px(0.), px(dy));
        self.cx
            .simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
        self.settle();
    }

    fn transport(&mut self, value: &str) {
        self.click("mcp-form-transport");
        self.click(&format!("mcp-form-transport-{value}"));
    }
}

/// The form's `<textarea>` is `resize: vertical` (Tailwind's preflight):
/// its corner drags its height. Env (stdio) and Headers (http, sse) are
/// two `<textarea>`s; http and sse share Headers.
#[test]
fn the_textarea_s_corner_drags_its_height() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-add");
    // page.tsx:509 `rows={2}`, `text-xs` (16 px lines), `py-1.5` and a
    // 1 px border: 46 px, its lines 16 px.
    assert_eq!(ui.height("mcp-form-env"), 46.);
    let screen = ui.screen.clone();
    let line = |ui: &mut Ui| {
        ui.cx.read(|cx| {
            let i = screen.read(cx).area_editor().unwrap();
            i.read(cx).line_height().map(f32::from)
        })
    };
    assert_eq!(line(&mut ui), Some(16.));
    // The browser's 15 px resizer, in the box's bottom right (inside its
    // 1 px border).
    let area = ui.cx.debug_bounds("mcp-form-env").unwrap();
    let corner = ui.cx.debug_bounds("mcp-form-env-resize").unwrap();
    assert_eq!(f32::from(corner.size.width), 15.);
    assert_eq!(f32::from(corner.size.height), 15.);
    assert_eq!(
        corner.bottom_right(),
        area.bottom_right() - gpui::point(px(1.), px(1.))
    );
    // Down, far up (Chromium's 15 px floor), down again.
    ui.drag_by("mcp-form-env-resize", 30.);
    assert_eq!(ui.height("mcp-form-env"), 76.);
    ui.drag_by("mcp-form-env-resize", -500.);
    assert_eq!(ui.height("mcp-form-env"), 15.);
    ui.drag_by("mcp-form-env-resize", 25.);
    assert_eq!(ui.height("mcp-form-env"), 40.);
    // A drag types nothing.
    let texts = ui.cx.read(|cx| ui.screen.read(cx).texts(cx));
    assert_eq!(texts, Default::default());
    // http: Headers, a new `<textarea>` at its own height.
    ui.transport("http");
    assert_eq!(ui.height("mcp-form-headers"), 46.);
    assert_eq!(line(&mut ui), Some(16.));
    ui.drag_by("mcp-form-headers-resize", 20.);
    assert_eq!(ui.height("mcp-form-headers"), 66.);
    // sse keeps it.
    ui.transport("sse");
    assert_eq!(ui.height("mcp-form-headers"), 66.);
    // Back to stdio: a new Env.
    ui.transport("stdio");
    assert_eq!(ui.height("mcp-form-env"), 46.);
    // A new form starts over.
    ui.drag_by("mcp-form-env-resize", 10.);
    assert_eq!(ui.height("mcp-form-env"), 56.);
    ui.click("mcp-add");
    assert!(!ui.drawn("mcp-form-env"));
    ui.click("mcp-add");
    assert_eq!(ui.height("mcp-form-env"), 46.);
}

// ---- U21p6i4: the mount rule ------------------------------------------------

/// A second workspace over the demo workspace's root.
const TWIN_WORKSPACE: &str = "wks_00000000a7e2";
/// The fixture's other root and its live session.
const OTHER_CWD: &str = "/Users/demo/src/other";
const OTHER_SESSION: &str = "0b9e4c11-7d2a-4f3e-9c55-1a2b3c4d5e6f";

impl Ui {
    fn sync(&mut self, route: Option<RouteInfo>) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync(route, ThemeName::Dark, cx));
        });
        self.settle();
    }
}

fn route_at(workspace: &str, cwd: &str) -> RouteInfo {
    RouteInfo {
        workspace: workspace.into(),
        cwd: cwd.into(),
    }
}

/// Another workspace over the same root is a new page, as its document is
/// in the TS (`select`, useWorkspaces.ts:157-181; `createWorkspace` lets
/// two workspaces share a root, workspaces-store.ts:385-413): the open
/// rows and the add form start over, and it reads again. The same
/// workspace's frames keep it (U21p6i4).
#[test]
fn another_workspace_over_the_same_root_is_a_new_page() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("mcp-row-github");
    ui.click("mcp-add");
    ui.fill(Field::Name, "fs");
    let shown = |ui: &mut Ui| ui.page(|p| (p.is_open("github"), p.show_add, p.form.clone()));
    let mine = shown(&mut ui);
    assert!(mine.0 && mine.1);
    let lists = ui.lists();
    ui.sync(Some(demo_route()));
    assert_eq!(shown(&mut ui), mine);
    assert_eq!(ui.lists(), lists);

    // The twin's page: a new one, over the same root, read again.
    ui.sync(Some(route_at(TWIN_WORKSPACE, DEMO_CWD)));
    assert_eq!(ui.page(|p| p.cwd().to_owned()), DEMO_CWD);
    let fresh = shown(&mut ui);
    assert!(!fresh.0 && !fresh.1);
    assert!(!ui.drawn("mcp-form"));
    assert_eq!(ui.lists(), lists + 2);

    // Back on claudius's: a new page again.
    ui.click("mcp-row-github");
    ui.sync(Some(demo_route()));
    assert_eq!(shown(&mut ui), fresh);
    assert_eq!(ui.lists(), lists + 4);
}

/// The same workspace over a new root keeps the page, as the TS's stays
/// mounted once `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136),
/// and runs its `[cwd]` effects again with no "loading…" (U21p6i4): the
/// session lookup (page.tsx:67-87), and the list with the session it has
/// (useMcp.ts:58-91), then with the new root's session once found. The
/// open rows, the add form and what was typed stay.
#[test]
fn the_same_workspace_over_a_new_root_keeps_the_page() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("mcp-row-github");
    ui.click("mcp-add");
    ui.fill(Field::Name, "fs");
    data.clear_calls();

    // The same root again: nothing.
    ui.sync(Some(demo_route()));
    assert_eq!(data.calls(), []);

    ui.sync(Some(route_at(DEMO_WORKSPACE, OTHER_CWD)));
    assert_eq!(
        data.calls(),
        [
            Call::Sessions,
            Call::List {
                cwd: OTHER_CWD.into(),
                session: Some(DEMO_SESSION.into())
            },
            Call::List {
                cwd: OTHER_CWD.into(),
                session: Some(OTHER_SESSION.into())
            },
        ]
    );
    ui.page(|p| {
        assert_eq!(p.cwd(), OTHER_CWD);
        assert_eq!(p.session_id(), Some(OTHER_SESSION));
        assert!(p.is_open("github") && p.show_add && !p.loading);
        assert_eq!(p.error, None);
    });
    assert!(ui.drawn("mcp-form"));
    assert!(!ui.drawn("mcp-loading"));

    // Its frames keep it.
    data.clear_calls();
    ui.sync(Some(route_at(DEMO_WORKSPACE, OTHER_CWD)));
    assert_eq!(data.calls(), []);
}

/// A list read sent before the root moved is dropped when it lands late
/// (U21p6i4; the effect's abort, useMcp.ts:59, :90).
#[test]
fn a_list_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data.clone());
    ui.sync(Some(route_at(DEMO_WORKSPACE, OTHER_CWD)));
    // The new root's last read lands first; the old root's then fail.
    data.release_newest(Gate::List);
    ui.settle();
    ui.page(|p| assert!(!p.loading && !p.configured.is_empty()));
    data.fail_list(Some("old root"));
    data.release(Gate::List);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.error, None);
        assert!(!p.configured.is_empty());
    });
    assert!(!ui.drawn("mcp-error"));
}

/// A sessions read sent before the root moved is dropped when it lands
/// late (U21p6i11; the lookup's `cancelled`, page.tsx:67-87): it neither
/// overwrites the new root's session nor triggers a stale list read.
#[test]
fn a_sessions_reply_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.hold(Gate::Sessions);
    let mut ui = open(&mut app, data.clone());
    ui.page(|p| assert_eq!(p.session_id(), None));
    assert!(ui.drawn("mcp-no-session"));

    // The root moves while the first sessions read is still in flight.
    ui.sync(Some(route_at(DEMO_WORKSPACE, OTHER_CWD)));
    // The new root's lookup lands first and reads the list with its session.
    data.release_newest(Gate::Sessions);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.cwd(), OTHER_CWD);
        assert_eq!(p.session_id(), Some(OTHER_SESSION));
        assert_eq!(p.error, None);
    });
    assert!(!ui.drawn("mcp-no-session"));
    assert!(ui.drawn("mcp-status-badge-github"));

    // The old root's lookup now lands with a different session for OTHER_CWD:
    // its stale generation drops it without changing session_id or re-reading.
    data.clear_calls();
    data.set_sessions(json!([{"id": "stale-session", "cwd": OTHER_CWD}]));
    data.release(Gate::Sessions);
    ui.settle();
    assert_eq!(data.calls(), []);
    ui.page(|p| {
        assert_eq!(p.session_id(), Some(OTHER_SESSION));
        assert_eq!(p.error, None);
    });
    assert!(!ui.drawn("mcp-no-session"));
    assert!(ui.drawn("mcp-status-badge-github"));
}

// ---- U50b parity view tests -------------------------------------------------

#[test]
fn add_form_displays_backend_error_on_refused_flat_mcp_json() {
    let mut app = app();
    let data = FixtureMcpData::empty();
    data.set_upsert_error(Some(
        ".mcp.json lists servers at the top level; wrap them in {\"mcpServers\": {...}}",
    ));
    let mut ui = open(&mut app, data);
    ui.click("mcp-add");
    ui.fill(Field::Name, "my-srv");
    ui.fill(Field::Command, "npx");
    ui.click("mcp-form-save");
    assert!(ui.drawn("mcp-form"));
    assert!(ui.drawn("mcp-form-error"));
    assert_eq!(
        ui.page(|p| p.form.error.clone()).as_deref(),
        Some(".mcp.json lists servers at the top level; wrap them in {\"mcpServers\": {...}}")
    );
}

#[test]
fn config_file_errors_and_broken_entry_badges_hide_not_loaded_hint() {
    let mut app = app();
    let data = FixtureMcpData::empty();
    data.set_sessions(json!([{"id": DEMO_SESSION, "cwd": DEMO_CWD}]));
    data.set_config_file_errors(vec![McpConfigFileError {
        display_path: ".mcp.json".into(),
        reason: "Unexpected token }".into(),
    }]);
    let mut broken = ConfiguredServer::new("user", "broken", json!({"url": "https://x"}));
    broken.config_errors = vec!["missing type".into()];
    data.set_servers(vec![broken]);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("mcp-config-file-error"));
    assert!(ui.drawn("mcp-config-error-badge-broken"));
    assert!(ui.drawn("mcp-config-error-hint-broken"));
    // d6a76b0e: a row with a config error does NOT also show "start a new chat".
    assert!(!ui.drawn("mcp-not-loaded-hint-broken"));
}

#[test]
fn non_editable_servers_show_management_hints_and_navigate_links() {
    let mut app = app();
    let data = FixtureMcpData::empty();
    data.set_sessions(json!([{"id": DEMO_SESSION, "cwd": DEMO_CWD}]));
    let mut cli = ConfiguredServer::new("user", "cli_srv", json!({"command": "npx"}));
    cli.source = Some("claude-json".into());
    data.set_servers(vec![cli]);
    data.set_status(vec![
        json!({"name": "claude.ai Linear", "status": "connected", "scope": "claudeai"}),
        json!({"name": "plugin:demo:srv", "status": "connected", "scope": "user"}),
    ]);
    let mut ui = open(&mut app, data);
    assert!(!ui.drawn("mcp-remove-cli_srv"));
    assert!(ui.drawn("mcp-remove-hint-cli_srv"));
    assert!(!ui.drawn("mcp-remove-claude.ai Linear"));
    assert!(ui.drawn("mcp-remove-hint-claude.ai Linear"));
    assert!(!ui.drawn("mcp-remove-plugin:demo:srv"));
    assert!(ui.drawn("mcp-remove-hint-plugin:demo:srv"));

    ui.click("mcp-remove-hint-claude.ai Linear");
    ui.click("mcp-remove-hint-plugin:demo:srv");
    assert_eq!(
        *ui.events.lock().unwrap(),
        [
            McpEvent::External("https://claude.ai/customize/connectors".into()),
            McpEvent::Navigate("/plugins".into()),
        ]
    );
}

#[test]
fn reconnect_all_opens_failed_and_needs_auth_rows_with_causes() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_reconnect_error_for("docs", Some("spawn npx ENOENT"));
    let mut ui = open(&mut app, data);
    assert!(!ui.drawn("mcp-details-docs"));
    assert!(!ui.drawn("mcp-details-linear"));

    ui.click("mcp-reconnect-all");
    // docs had a reconnect call error -> opens immediately with error.
    assert!(ui.drawn("mcp-details-docs"));
    assert!(ui.drawn("mcp-reconnect-error-docs"));
    // linear had no call error yet -> stays closed until refresh arrives.
    assert!(!ui.drawn("mcp-details-linear"));

    ui.advance(800);
    // After refresh, linear still has status needs-auth -> opens with still-failing notice.
    assert!(ui.drawn("mcp-details-linear"));
    assert!(ui.drawn("mcp-reconnect-still-failing-linear"));

    // Collapsing linear dismisses its reconnect cause.
    ui.click("mcp-row-linear");
    assert!(!ui.drawn("mcp-details-linear"));
}

#[test]
fn pending_approval_and_rejected_project_servers_show_hints_and_settings_links() {
    let mut app = app();
    let data = FixtureMcpData::empty();
    data.set_sessions(json!([{"id": DEMO_SESSION, "cwd": DEMO_CWD}]));
    let mut rejected = ConfiguredServer::new("project", "rej", json!({"command": "npx"}));
    rejected.rejected = true;
    let mut pending = ConfiguredServer::new("project", "pend", json!({"command": "npx"}));
    pending.pending_approval = true;
    let plain = ConfiguredServer::new("project", "plain", json!({"command": "npx"}));
    data.set_servers(vec![rejected, pending, plain]);
    let mut ui = open(&mut app, data);

    assert!(ui.drawn("mcp-rejected-hint-rej"));
    assert!(!ui.drawn("mcp-not-loaded-hint-rej"));
    assert!(ui.drawn("mcp-not-loaded-hint-pend"));
    assert!(ui.drawn("mcp-pending-hint-pend"));
    assert!(ui.drawn("mcp-not-loaded-hint-plain"));
    assert!(!ui.drawn("mcp-pending-hint-plain"));

    ui.click("mcp-rejected-settings-rej");
    ui.click("mcp-pending-settings-pend");
    ui.click("mcp-not-loaded-settings-plain");
    assert_eq!(
        *ui.events.lock().unwrap(),
        [
            McpEvent::Navigate("/settings#mcp".into()),
            McpEvent::Navigate("/settings#mcp".into()),
            McpEvent::Navigate("/settings#mcp".into()),
        ]
    );
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl Ui {
    /// The box `selector` draws, and the line of the text field inside it
    /// (its editor, as `claudius_a11y`'s probe finds it).
    fn text_box(
        &mut self,
        selector: &str,
    ) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let frame = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        let line = self.cx.update(|window, _| {
            claudius_a11y::probe::fields(window)
                .into_iter()
                .find(|f| frame.contains(&f.bounds.center()))
                .map(|f| f.bounds)
        });
        (
            frame,
            line.unwrap_or_else(|| panic!("{selector} holds no text field")),
        )
    }

    /// U21p13n: `selector` is the TS's box as headless Chromium draws it
    /// (`rust/scripts/text-inputs-chromium.test.mjs`): `height` tall, its
    /// text `left` px in, on a `line` px line `top` px down. GPUI lays the
    /// line out at a whole pixel, centred on the TS's.
    #[track_caller]
    fn assert_text_box(&mut self, selector: &str, height: f32, left: f32, top: f32, line: f32) {
        let (frame, editor) = self.text_box(selector);
        let at = |v: gpui::Pixels| f32::from(v);
        let (h, x, l, y) = (
            at(frame.size.height),
            at(editor.left() - frame.left()),
            at(editor.size.height),
            at(editor.top() - frame.top()),
        );
        let top = top + (line - line.round()) / 2.;
        let drawn = format!(
            "{selector}: {h} px tall, its text {x} px in on a {l} px line {y} px down; the TS's {height}, {left}, {line}, {top}"
        );
        assert_eq!(h, height, "{drawn}");
        assert!((x - left).abs() <= 0.5, "{drawn}");
        assert_eq!(l, line.round(), "{drawn}");
        assert!((y - top).abs() <= 0.5, "{drawn}");
    }
}

/// U21p13n: the form's fields are the TS's `px-2 py-1.5 font-mono text-xs`
/// boxes (page.tsx:760-799): 30 px, the text 9 px in on a 16 px line 7 px
/// down; not a 34 px frame around gpui-component's own bordered 32 px input.
#[test]
fn the_form_s_fields_are_the_ts_s_boxes() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-add");
    for sel in ["mcp-form-name", "mcp-form-command", "mcp-form-args"] {
        ui.assert_text_box(sel, 30., 9., 7., 16.);
    }
}

/// GF905: a caret blink replays the list; a change builds it anew.
#[test]
fn a_caret_blink_builds_no_row() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_servers(
        (0..300)
            .map(|i| ConfiguredServer::new("user", format!("s{i:03}"), json!({"command": "x"})))
            .collect(),
    );
    let mut ui = open(&mut app, data);
    let built = claudius_a11y::rows::built;
    ui.click("mcp-add");
    let before = built();
    ui.screen
        .update(&mut ui.cx, |s, cx| s.act(|_| Vec::new(), cx));
    ui.cx.run_until_parked();
    let all = built() - before;
    // The change's own draw measures the list; the next one's picture is
    // the one replayed.
    ui.screen.update(&mut ui.cx, |_, cx| cx.notify());
    ui.cx.run_until_parked();
    let before = built();
    for _ in 0..10 {
        ui.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(500));
        ui.cx.run_until_parked();
        // As the field's own draw has the page drawn.
        ui.screen.update(&mut ui.cx, |_, cx| cx.notify());
        ui.cx.run_until_parked();
    }
    eprintln!(
        "300 servers: {all} rows for a change, {} in 10 redraws",
        built() - before
    );
    assert_eq!(built() - before, 0);
    assert!(all >= 300, "{all}");
    // A row that opens pushes the next one down by its details.
    let top = |ui: &mut Ui| ui.cx.debug_bounds("mcp-row-s001").unwrap().top();
    let closed = top(&mut ui);
    ui.click("mcp-row-s000");
    ui.cx.run_until_parked();
    let open = top(&mut ui);
    assert!(open > closed + px(20.));
    ui.click("mcp-row-s000");
    assert_eq!(top(&mut ui), closed);
}

/// GF602: a long load error gives way to the header's buttons.
#[test]
fn a_long_error_leaves_the_header_s_buttons_alone() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_status_error(Some(&fits::long_text()));
    let mut ui = open(&mut app, data);
    fits::check(&mut ui.cx, "mcp-status-error", &["mcp-refresh", "mcp-add"]);
}

/// GF907: a long server name wraps beside the row's buttons.
#[test]
fn a_long_name_leaves_the_row_s_buttons_in_the_window() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    let name = "a-server-with-a-very-long-name-".repeat(12);
    data.set_servers(vec![ConfiguredServer::new(
        "user",
        &name,
        json!({"command": "npx"}),
    )]);
    let mut ui = open(&mut app, data);
    ui.cx.simulate_resize(size(px(800.), px(900.)));
    ui.settle();
    let sel: &'static str = Box::leak(format!("mcp-remove-{name}").into_boxed_str());
    let remove = ui.cx.debug_bounds(sel).expect("the remove button");
    assert!(remove.right() <= px(800.), "{remove:?}");
    let sel: &'static str = Box::leak(format!("mcp-row-name-{name}").into_boxed_str());
    let name = ui.cx.debug_bounds(sel).unwrap();
    assert!(name.right() <= remove.left(), "{name:?} {remove:?}");
}

/// GF618: a raw configuration's long line scrolls sideways.
#[test]
fn a_long_raw_config_line_scrolls_sideways() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    let config = json!({"command": "long/".repeat(80)});
    data.set_servers(vec![ConfiguredServer::new("user", "github", config)]);
    let mut ui = open(&mut app, data);
    ui.click("mcp-row-github");
    ui.click("mcp-raw-github");
    let frame = ui.cx.debug_bounds("mcp-raw-config-github").unwrap();
    let was = ui.cx.debug_bounds("mcp-raw-config-github-line").unwrap();
    assert!(was.right() > frame.right(), "{was:?} in {frame:?}");
    ui.cx.simulate_event(gpui::ScrollEvent {
        position: frame.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(-10_000.), px(0.))),
        ..Default::default()
    });
    ui.settle();
    let end = ui.cx.debug_bounds("mcp-raw-config-github-line").unwrap();
    assert!((end.right() - frame.right()).abs() < px(1.), "{end:?}");
}

/// "Sign in" on a server that wants one (GF505): the page opens in the
/// browser, and the row follows the server until it is connected.
#[test]
fn signing_in_opens_the_page_and_ends_when_the_server_connects() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    assert!(!ui.drawn("mcp-sign-in-docs"), "only where one is wanted");
    ui.click("mcp-sign-in-linear");
    let call = Call::SignIn {
        name: "linear".into(),
        session: DEMO_SESSION.into(),
    };
    assert!(ui.data.calls().contains(&call));
    assert_eq!(
        *ui.events.lock().unwrap(),
        [McpEvent::SignIn(DEMO_SIGN_IN.into())]
    );
    assert!(ui.drawn("mcp-sign-in-address"));
    ui.data
        .set_status(vec![json!({"name": "linear", "status": "connected"})]);
    ui.cx
        .executor()
        .advance_clock(Duration::from_millis(SIGN_IN_CHECK_MS + 10));
    ui.settle();
    assert!(!ui.drawn("mcp-sign-in"), "done");
}

/// The box takes the address the browser ended on, and only a web address.
#[test]
fn the_address_the_browser_ended_on_finishes_a_sign_in() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-sign-in-linear");
    let type_address = |ui: &mut Ui, text: &'static str| {
        let input = ui.cx.read(|cx| {
            let input = ui.screen.read(cx).callback_input();
            input.expect("the box").clone()
        });
        ui.cx
            .update(|window, cx| input.update(cx, |i, cx| i.set_value(text, window, cx)));
        ui.click("mcp-sign-in-send");
    };
    let sent = |ui: &Ui| {
        let calls = ui.data.calls();
        let sent = calls.iter().filter_map(|c| match c {
            Call::FinishSignIn { callback, .. } => Some(callback.clone()),
            _ => None,
        });
        sent.collect::<Vec<_>>()
    };
    type_address(&mut ui, "file:///tmp/x");
    assert!(ui.drawn("mcp-sign-in-error"));
    assert!(sent(&ui).is_empty());

    ui.data.set_finish_sign_in(Err("No active OAuth flow"));
    type_address(&mut ui, " http://localhost:4000/callback?a=1 ");
    assert_eq!(sent(&ui), ["http://localhost:4000/callback?a=1"]);
    assert!(ui.drawn("mcp-sign-in-error") && ui.drawn("mcp-sign-in-address"));

    ui.data.set_finish_sign_in(Ok(()));
    type_address(&mut ui, "http://localhost:4000/callback?a=2");
    assert!(!ui.drawn("mcp-sign-in"));
    let reconnect = Call::Reconnect {
        name: "linear".into(),
        session: DEMO_SESSION.into(),
    };
    assert!(ui.data.calls().contains(&reconnect));
}

#[test]
fn a_sign_in_opens_only_web_pages_and_says_why_it_failed() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    for reply in [Ok(Some("vscode://x")), Err("Server not found: linear")] {
        ui.data.set_sign_in(reply);
        ui.click("mcp-sign-in-linear");
        assert!(ui.drawn("mcp-sign-in-error"), "{reply:?}");
        assert!(!ui.drawn("mcp-sign-in-address"));
    }
    assert!(ui.events.lock().unwrap().is_empty());
    // It has one that works: the server is only connected again.
    ui.data.set_sign_in(Ok(None));
    ui.click("mcp-sign-in-linear");
    assert!(!ui.drawn("mcp-sign-in"));
    assert!(matches!(
        ui.data.calls().last(),
        Some(Call::Reconnect { .. })
    ));
}

/// Drags over `selector` from its first character past its last:
/// what Cmd+C copies.
fn drag_copy(cx: &mut VisualTestContext, selector: &'static str) -> String {
    let b = cx.debug_bounds(selector).expect("on screen");
    let end = b.bottom_right() - point(px(1.), px(2.));
    cx.simulate_mouse_down(
        b.origin + point(px(0.), px(2.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(end, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(gpui_kit::base::TextSelection::selected_text)
}

/// GF269: an error cut at the header's edge is copied whole.
#[test]
fn the_header_s_errors_are_copied_whole() {
    let long = format!("HTTP 500: {}", "a long reason ".repeat(40).trim_end());
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.fail_list(Some(&long));
    let mut ui = open(&mut app, data);
    assert_eq!(drag_copy(&mut ui.cx, "mcp-error"), long);
    let data = FixtureMcpData::demo();
    data.set_status_error(Some(&long));
    let mut ui = open(&mut app, data);
    assert_eq!(
        drag_copy(&mut ui.cx, "mcp-status-error"),
        format!("live status: {long}")
    );
}
