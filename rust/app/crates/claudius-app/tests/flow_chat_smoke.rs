//! Flow ports of three Playwright chat specs (U21d), on the headless driver
//! (`claudius-ui-driver`) over the engine in this process (a temporary HOME
//! and config dir, the fake CLI, the updater off): the spec's steps, by its
//! own test ids where the native UI kept them or the driver aliases them,
//! and its assertions in its order. Each test is one spec, named after it,
//! with the spec's lines cited; each runs in a process of its own (one
//! world per process, `world_extra::own_process`).
//!
//! - `cc-parity-2.1.326-slash-help` mocks the chat backend and counts the
//!   goal and input posts: its stream and replies are canned
//!   (`support/canned.rs`), the rest goes to the engine.
//! - `cc-parity-2.1.198-api-retry` streams a turn mid-retry: its events are
//!   the fake CLI's script (`support/streams.rs`), so the turn goes through
//!   the real engine.
//! - `app-functionality` mocks only the session POST and the stream in its
//!   first test (canned); the others run on the engine.
//!
//! A fourth test is no spec's: `mock_chat_backend` itself (the helper's
//! port, which later flow ports call) under a shell. A fifth (`U21d3`)
//! exercises a multi-turn `script_from_events` script with `match`ed typed
//! prompts through the real fake CLI and engine.
//!
//! What the native port reads from the model, where GPUI has no text query
//! (the drawn element is checked by its selector): the help card's lines
//! (`HelpModel::card`, which the overlay draws), the composer's toast and
//! value, the spinner tip's line (`TranscriptView::tip_line`), the
//! transcript's messages.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/canned.rs"]
mod canned;
#[path = "support/flow.rs"]
mod flow;
#[path = "support/streams.rs"]
mod streams;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::Arc;
use std::time::Duration;

use canned::{
    CannedShellData, CannedTransport, Reply, assistant_text, init_event, mock_chat_backend,
    user_text,
};
use claudius_app::data::{OpenTabs, OpenTabsPut, ShellData};
use claudius_app::route::Route;
use claudius_app::shell::Shell;
use claudius_chat::spinner::{Line, STATUS_LINK_TEXT};
use claudius_client::types::Role;
use claudius_overlays::help::TopicCard;
use claudius_overlays::view::help::HelpContent;
use claudius_settings::{SettingsData, TransportSettingsData};
use claudius_transport::{CookieJar, Request, Transport};
use claudius_ui_driver::{Drive as _, Name, Role as A11yRole, app};
use claudius_workspaces_ui::{TransportWorkspacesData, WorkspacesData};
use flow::{
    LIMIT, VIEWPORT, box_text, canned_page, close, fill, messages_saying, open_composer, page,
    ready_session, spec_backend,
};
use gpui::{Entity, VisualTestContext, px, size};
use serde_json::{Value, json};
use streams::script_from_events;
use world::World;
use world_extra::{own_process, world_env};

// ---- the page ---------------------------------------------------------------

/// ChatSurface's toast (`chat-toast`), which the native composer draws as
/// `composer-toast`: its text while drawn.
fn toast(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("composer-toast") {
        return None;
    }
    cx.read(|cx| {
        let c = shell.read(cx).composer()?;
        c.read(cx).toast().map(str::to_owned)
    })
}

/// No toast of the chat's: neither the composer's nor the cards'.
fn no_toast(cx: &mut VisualTestContext) -> bool {
    cx.hidden("composer-toast") && cx.hidden("chat-toast")
}

/// Playwright's text normalization: whitespace runs (NBSP too) as one
/// space, trimmed.
fn normalized(s: &str) -> String {
    s.split(|c: char| c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The help overlay's usage card as drawn (claudius-overlays
/// `view/help.rs` `card`): `help-usage-line`'s text, and the card's.
fn help_card(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<(String, String)> {
    let card = cx.read(|cx| {
        let v = shell.read(cx).help_overlay()?;
        match v.read(cx).content() {
            HelpContent::Commands(m) => m.card(),
            HelpContent::Shortcuts(_) => None,
        }
    })?;
    Some(match card {
        TopicCard::Missing { topic } => (
            String::new(),
            normalized(&format!("No command named\u{a0}/{topic}.")),
        ),
        TopicCard::Usage {
            usage,
            description,
            aliases,
        } => {
            let mut text = format!("USAGE {usage} {description}");
            if !aliases.is_empty() {
                let also: Vec<String> = aliases.iter().map(|a| format!("/{a}")).collect();
                text.push_str(&format!(" Also: {}", also.join(", ")));
            }
            (usage, normalized(&text))
        }
    })
}

/// The spinner tip's text as drawn (`working_view.rs` `tip_line_el`): the
/// retry's message and its status link, or the tip.
fn spinner_tip(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("spinner-tip") {
        return None;
    }
    let line = cx.read(|cx| {
        let s = shell.read(cx);
        let view = s.chat_view(&s.chat_tab()?)?;
        view.read(cx).tip_line()
    })?;
    Some(match line {
        Line::Retry(d) if d.show_status_link => format!("{}{STATUS_LINK_TEXT}", d.message),
        Line::Retry(d) => d.message,
        Line::Tip { prefix, text, .. } => format!("{prefix}: {text}"),
    })
}

// ---- cc-parity-2.1.326-slash-help ------------------------------------------

const SLASH_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-000002326a01";

/// `PRELUDE` (slash-help.spec.ts:29-33).
fn slash_prelude() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": SLASH_SID}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-init-326h", "model": "claude-sonnet-4-6"}}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
    ]
}

/// `TOOL_ONLY_TURN` (:36-75): a finished turn whose reply is a tool call
/// with no text.
fn tool_only_turn() -> Vec<Value> {
    vec![
        json!({"type": "sdk", "at": 1_774_000_000_000_u64, "message": {
            "type": "user", "uuid": "user-326h-1", "parent_tool_use_id": null, "isSynthetic": false,
            "message": {"role": "user", "content": [{"type": "text", "text": "List the files."}]},
        }}),
        json!({"type": "sdk", "at": 1_774_000_001_000_u64, "message": {
            "type": "assistant", "uuid": "assistant-326h-1", "parent_tool_use_id": null,
            "message": {
                "id": "msg_326h_1", "model": "claude-sonnet-4-6",
                "content": [{"type": "tool_use", "id": "toolu_326h_1", "name": "Bash", "input": {"command": "ls"}}],
                "usage": {"input_tokens": 20, "output_tokens": 10},
            },
        }}),
        json!({"type": "sdk", "message": {
            "type": "result", "uuid": "result-326h-1", "subtype": "success", "total_cost_usd": 0.01,
            "num_turns": 1, "duration_ms": 300, "duration_api_ms": 200,
        }}),
    ]
}

/// The spec's own `mockChatBackend` (:79-109): `mock-chat.ts`'s routes
/// with no trailing `ready`, plus `/goal` and `/input`, which it counts.
fn slash_backend(w: &World, ws: &str, events: Vec<Value>) -> CannedTransport {
    let t = CannedTransport::new(Some(w.data.page(ws)));
    spec_backend(&t, SLASH_SID, events);
    t.route(&format!("**/api/sessions/{SLASH_SID}/goal"), |_| {
        Some(Reply::json(r#"{"ok":true}"#))
    });
    t.route(&format!("**/api/sessions/{SLASH_SID}/input"), |_| {
        Some(Reply::json(r#"{"ok":true}"#))
    });
    t
}

fn session_posts(t: &CannedTransport) -> usize {
    t.count(Some("POST"), "**/api/sessions")
}

fn goal_posts(t: &CannedTransport) -> usize {
    t.count(Some("POST"), &format!("**/api/sessions/{SLASH_SID}/goal"))
}

fn inputs(t: &CannedTransport) -> usize {
    t.count(None, &format!("**/api/sessions/{SLASH_SID}/input"))
}

#[test]
fn cc_parity_2_1_326_slash_help() {
    own_process("cc_parity_2_1_326_slash_help", slash_help);
}

fn slash_help() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();

    // ── "/clear --help shows usage instead of clearing the session" (:124-144)
    let t = slash_backend(&w, &ws, slash_prelude());
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-1.json");
    open_composer(&shell, cx);
    let posts_before = session_posts(&t);
    fill(cx, "/clear --help");
    cx.click("prompt-send");
    // :132-133
    cx.wait_until_real("help-usage", LIMIT, |cx| cx.drawn("help-usage"));
    // :134
    assert!(cx.drawn("help-usage-line"));
    let (line, usage) = help_card(&shell, cx).expect("the usage card");
    assert_eq!(line, "/clear");
    // :135-136
    assert!(usage.contains("Start a fresh session"), "{usage}");
    assert!(usage.contains("Also: /reset, /new"), "{usage}");
    // :138-140: no new session, no toast.
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert_eq!(session_posts(&t), posts_before);
    assert!(no_toast(cx));
    close(cx);

    // ── "/help <command> opens on that command's usage" (:146-159)
    let t = slash_backend(&w, &ws, slash_prelude());
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-2.json");
    open_composer(&shell, cx);
    fill(cx, "/help /goal");
    cx.click("prompt-send");
    // :152
    let line = cx.wait_until_real("the /goal usage", LIMIT, |cx| {
        cx.drawn("help-usage-line")
            .then(|| help_card(&shell, cx).map(|(l, _)| l))
            .flatten()
    });
    assert_eq!(line, "/goal [goal text | clear]");
    // :153-154
    cx.press("escape");
    assert_eq!(cx.count("help-usage"), 0);
    // :156-158
    fill(cx, "/help nosuchcommand");
    cx.click("prompt-send");
    let missing = cx.wait_until_real("help-usage-missing", LIMIT, |cx| {
        cx.drawn("help-usage-missing")
            .then(|| help_card(&shell, cx).map(|(_, t)| t))
            .flatten()
    });
    assert!(
        missing.contains("No command named /nosuchcommand"),
        "{missing}"
    );
    close(cx);

    // ── "/goal clear with no goal says so and sends nothing to Claude" (:161-171)
    let t = slash_backend(&w, &ws, slash_prelude());
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-3.json");
    open_composer(&shell, cx);
    fill(cx, "/goal clear");
    cx.click("prompt-send");
    // :167
    let said = cx.wait_until_real("the toast", LIMIT, |cx| toast(&shell, cx));
    assert!(said.contains("No goal to clear"), "{said}");
    // :168-170
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert_eq!(goal_posts(&t), 0);
    assert_eq!(inputs(&t), 0);
    close(cx);

    // ── "/copy on a reply with no text doesn't claim a copy" (:173-183)
    let mut events = slash_prelude();
    events.extend(tool_only_turn());
    let t = slash_backend(&w, &ws, events);
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-4.json");
    open_composer(&shell, cx);
    // :176
    cx.wait_until_real("the turn's prompt", LIMIT, |cx| {
        cx.drawn("transcript")
            && cx.read(|cx| {
                shell.read(cx).live_chat().is_some_and(|c| {
                    c.state().messages.iter().any(|m| {
                        m.role == Role::User
                            && format!("{:?}", m.blocks).contains("List the files.")
                    })
                })
            })
    });
    // :178-182
    fill(cx, "/copy");
    cx.click("prompt-send");
    let said = cx.wait_until_real("the toast", LIMIT, |cx| toast(&shell, cx));
    assert!(
        said.contains("The last response has no text to copy"),
        "{said}"
    );
    assert!(!said.contains("Copied"), "{said}");
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.198-api-retry -------------------------------------------

const RETRY_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-000000021198";

/// `PRELUDE` (api-retry.spec.ts:90-123): ready, init, the replay's end, the
/// turn running and its first assistant chunk.
fn retry_prelude() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": RETRY_SID}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-init-0", "model": "claude-sonnet-4-6"}}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        json!({"type": "turn_status", "status": "running"}),
        json!({"type": "sdk", "message": {
            "type": "assistant", "uuid": "a1", "parent_tool_use_id": null,
            "message": {
                "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": "Let me check that for you\u{2026}"}],
                "usage": {"input_tokens": 50, "output_tokens": 8},
            },
        }}),
    ]
}

/// `apiRetryEvent` (:125-146).
fn api_retry_event(uuid: &str, attempt: u32, max: u32, error: &str, status: u32) -> Value {
    json!({"type": "sdk", "message": {
        "type": "system", "subtype": "api_retry", "uuid": uuid, "session_id": RETRY_SID,
        "attempt": attempt, "max_retries": max, "retry_delay_ms": 2000,
        "error_status": status, "error": error,
    }})
}

/// The spec's stream (`PRELUDE` and one retry) as the fake CLI's script,
/// written where the world's `FAKE_CLAUDE_SCRIPT` points: the next session's
/// CLI plays it on its first prompt.
fn stream_retry(path: &std::path::Path, retry: Value) {
    let mut events = retry_prelude();
    events.push(retry);
    let s = script_from_events(&events);
    assert_eq!(s.prompts, [None], "one lead turn, any prompt");
    s.write(path);
}

/// The page's turn: a prompt goes in, the script's turn plays and stays
/// open (no result), and "Claude is working…" shows.
fn start_turn(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    open_composer(shell, cx);
    fill(cx, "Check the deploy");
    cx.click("prompt-send");
    // "Claude is working…" (:166-167).
    cx.wait_until_real("the working row", LIMIT, |cx| {
        cx.drawn("working-row-head") && cx.hidden("working-row-disconnected")
    });
}

/// A fresh session in the page (the strip's "+"), as the spec's next test
/// is a fresh page: its CLI starts now, on the script written last.
fn new_session(shell: &Entity<Shell>, cx: &mut VisualTestContext, before: &str) {
    cx.click_role(A11yRole::Button, "New session tab");
    cx.wait_until_real("the new session", LIMIT, |cx| {
        ready_session(shell, cx).filter(|s| s != before)
    });
}

#[test]
fn cc_parity_2_1_198_api_retry() {
    own_process("cc_parity_2_1_198_api_retry", api_retry);
}

fn api_retry() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("script.json");
    let script_env = script.display().to_string();
    stream_retry(
        &script,
        api_retry_event("retry-1", 1, 5, "server_error", 500),
    );
    let w = world_env(
        test_bins::fake_claude(),
        &["Claudius"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", &script_env)],
    );
    let mut app = app();
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = page(&mut app, &w, data, "store.json");

    // ── "first-attempt retry shows a generic line with no reason" (:153-172)
    let first = cx.wait_until_real("the boot's session", LIMIT, |cx| ready_session(&shell, cx));
    start_turn(&shell, cx);
    // :169-171
    let tip = cx.wait_until_real("the retry line", LIMIT, |cx| {
        spinner_tip(&shell, cx).filter(|t| t.starts_with("Retrying"))
    });
    assert_eq!(tip, "Retrying the request\u{2026}");
    assert_eq!(cx.count("spinner-tip-status-link"), 0);

    // ── "second-attempt retry names the reason and attempt count" (:174-198)
    stream_retry(&script, api_retry_event("retry-2", 2, 5, "rate_limit", 429));
    new_session(&shell, cx, &first);
    let second = ready_session(&shell, cx).unwrap();
    start_turn(&shell, cx);
    // :187-190
    let tip = cx.wait_until_real("the retry line", LIMIT, |cx| {
        spinner_tip(&shell, cx).filter(|t| t.starts_with("Retrying"))
    });
    assert!(
        tip.contains("Retrying after a rate limit (attempt 2/5)\u{2026}"),
        "{tip}"
    );
    assert_eq!(cx.count("spinner-tip-status-link"), 0);

    // ── "overload retry replaces the tip with a status-page link" (:200-227)
    stream_retry(
        &script,
        api_retry_event("retry-3", 1, 10, "overloaded", 529),
    );
    new_session(&shell, cx, &second);
    start_turn(&shell, cx);
    // :213-215
    let tip = cx.wait_until_real("the overload line", LIMIT, |cx| {
        spinner_tip(&shell, cx).filter(|t| t.contains("overloaded"))
    });
    assert!(tip.contains("overloaded"), "{tip}");
    // :217-219: the link is drawn and goes to the status page.
    assert!(cx.drawn("spinner-tip-status-link"));
    cx.click("spinner-tip-status-link");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://status.anthropic.com")
    );
    close(cx);
    w.shutdown();
}

// ---- app-functionality -----------------------------------------------------

const SMOKE_SID: &str = "11111111-2222-3333-4444-555555555555";

/// `^wks_[a-f0-9]+$`.
fn is_workspace_id(id: &str) -> bool {
    id.strip_prefix("wks_").is_some_and(|hex| {
        !hex.is_empty()
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// A request on the engine, as `page.request` sends it.
fn api(w: &World, req: Request) -> (u16, Value) {
    let t = w.data.front().clone();
    let res = w
        .backend
        .handle()
        .block_on(async move { t.fetch(req).await })
        .unwrap();
    (
        res.status,
        serde_json::from_slice(&res.body).unwrap_or(Value::Null),
    )
}

fn listed(w: &World) -> Vec<Value> {
    let (status, list) = api(w, Request::get("/api/workspaces"));
    assert_eq!(status, 200);
    list["workspaces"].as_array().cloned().unwrap_or_default()
}

#[test]
fn app_functionality() {
    own_process("app_functionality", app_functionality_flow);
}

fn app_functionality_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();

    // ── "chat composer is interactive: typing and sending both reach React
    // handlers" (:42-136): the session POST mocked (:49-59), the session
    // stream a lone `{type: "ready"}` (the EventSource stub, :70-109).
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    t.route("**/api/sessions", |r| {
        (r.method == "POST").then(|| Reply::json(json!({ "id": SMOKE_SID }).to_string()))
    });
    t.route("**/api/sessions/*/stream*", |_| {
        Some(Reply::sse(&[json!({"type": "ready"})]))
    });
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-1.json");
    // :116-117
    cx.wait_until_real("prompt-input", LIMIT, |cx| cx.drawn("prompt-input"));
    open_composer(&shell, cx);
    // :122-124
    cx.click("prompt-input");
    fill(cx, "hello from e2e");
    assert_eq!(box_text(&shell, cx), "hello from e2e");
    // :129-131
    assert!(cx.drawn("prompt-send"));
    let input = format!("**/api/sessions/{SMOKE_SID}/input");
    assert_eq!(t.count(None, &input), 0);
    cx.click("prompt-send");
    // :135
    cx.wait_until_real("the session POST", LIMIT, |_| {
        t.count(Some("POST"), "**/api/sessions") > 0
    });
    // More than the spec asks: its POST is also the boot's (the page makes
    // its session as it loads), so the click's own request is checked too,
    // the prompt on its way to the session.
    let sent = cx.wait_until_real("the prompt's POST", LIMIT, |_| {
        t.requests()
            .into_iter()
            .find(|r| r.method == "POST" && r.url == format!("/api/sessions/{SMOKE_SID}/input"))
            .and_then(|r| r.body)
    });
    let sent: Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["text"], "hello from e2e");
    close(cx);
    // The mocked session's tab reached the engine's strip (the spec mocks
    // no open-tabs PUT); a fresh page would rest on it (U23) where the TS
    // resumes it, so the next page starts with the strip empty.
    let (status, _) = api(
        &w,
        Request::new("PUT", "/api/sessions/open-tabs")
            .header("cookie", format!("claudius.workspace={ws}"))
            .json(r#"{"tabs":[],"activeId":null}"#),
    );
    assert_eq!(status, 200);

    // ── the live pages: the engine behind every request.
    let front = CannedTransport::new(Some(w.data.front().clone()));
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = page(&mut app, &w, data, "store-2.json");
    // As main.rs: the settings and workspace forms over the engine (the
    // workspaces through a canned page that only watches, :273-282).
    let settings: Arc<dyn SettingsData> = Arc::new(TransportSettingsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let launch = w.root.path().display().to_string();
    let workspaces: Arc<dyn WorkspacesData> = Arc::new(TransportWorkspacesData::new(
        front.shared(),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| {
        s.set_settings_data(settings, launch, cx);
        s.set_workspaces_data(workspaces, cx);
    });

    // ── "workspace switcher opens on click of the rail toggle" (:138-160)
    cx.simulate_resize(size(px(768.), px(800.)));
    cx.settle();
    // :147-148
    cx.wait_until_real("sidenav-workspaces-toggle", LIMIT, |cx| {
        cx.drawn("sidenav-workspaces-toggle")
    });
    // :156-159: aria-expanded is the drawer's state.
    cx.click("sidenav-workspaces-toggle");
    assert!(cx.read(|cx| shell.read(cx).drawer_open()));
    assert!(cx.drawn("workspace-drawer"));
    cx.press("escape");
    cx.simulate_resize(size(px(VIEWPORT.0), px(VIEWPORT.1)));
    cx.settle();

    // ── "settings link navigates to /settings and renders the page" (:162-189)
    // :170-172: the boot bound a session.
    cx.wait_until_real("the boot's session", LIMIT, |cx| ready_session(&shell, cx));
    // :176-178: the rail's settings cog.
    assert!(cx.drawn("sys-Settings"));
    cx.click("sys-Settings");
    // :180
    let route = cx.read(|cx| shell.read(cx).state().route().clone());
    assert_eq!(route, Route::Settings);
    assert_eq!(route.pathname(), "/settings");
    // :186-188: the settings page mounted.
    cx.wait_until_real("the settings page", LIMIT, |cx| {
        cx.read(|cx| shell.read(cx).settings_screen().is_some()) && cx.drawn("settings-search")
    });

    // ── "POST /api/workspaces succeeds" (:191-245)
    // :201: the left nav is drawn.
    assert!(cx.drawn("nav-rail"));
    let iso = tempfile::tempdir().unwrap();
    let iso_path = iso.path().display().to_string();
    let body = json!({"name": "smoke-1", "rootPath": iso_path}).to_string();
    // :224-229
    let (status, created) = api(&w, Request::post("/api/workspaces").json(body));
    assert!((200..300).contains(&status), "{status} {created}");
    let id = created["id"].as_str().unwrap_or_default().to_owned();
    assert!(is_workspace_id(&id), "{id}");
    // :232-236
    let ids: Vec<String> = listed(&w)
        .iter()
        .filter_map(|x| x["id"].as_str().map(str::to_owned))
        .collect();
    assert!(ids.contains(&id), "{ids:?}");
    // :241
    api(&w, Request::new("DELETE", format!("/api/workspaces/{id}")));

    // ── "UI flow: clicking '+' in the rail → filling the form → Save creates
    // a workspace" (:263-360)
    // :288-290
    assert!(cx.has_role(A11yRole::Button, "New workspace"));
    cx.click_role(A11yRole::Button, "New workspace");
    // :298-299: the form's Name field.
    assert!(cx.drawn("ws-form") && cx.has_label("Name"));
    // :316-318: the spec's own folder, `mkdtemp(os.tmpdir() + "/claudius-e2e-uiws-")`.
    let ui_root = tempfile::Builder::new()
        .prefix("claudius-e2e-uiws-")
        .tempdir()
        .unwrap();
    let root = ui_root.path().display().to_string();
    // A real one's length (73 characters under macOS's temp dir; U21d
    // counted 59 requests for 59), not the 16 of U21d's `/tmp/u21d-XXXXXX`.
    assert!(root.chars().count() > 16, "{root}");
    let ws_name = "E2E workspace 1";
    // The form asks the engine which agents the root folder has, once per
    // change of the root (WorkspaceForm.tsx:201); none yet, the root empty.
    let agents = "**/api/agents?cwd=*";
    assert_eq!(front.count(None, agents), 0);
    // :325-328: `getByRole("textbox", { name: "Name" })` and `{ name: /root folder/i }`.
    cx.fill_label("Name", ws_name);
    cx.fill_label(Name::icase("root folder"), &root);
    // One change of the root, so one request, for the whole path.
    cx.wait_until_real("the agents request", LIMIT, |_| {
        front.count(Some("GET"), agents) > 0
    });
    let asked: Vec<String> = front
        .requests()
        .into_iter()
        .filter(|r| r.url.starts_with("/api/agents"))
        .map(|r| r.url)
        .collect();
    // `encodeURIComponent` of a temp path: only its slashes are escaped.
    assert!(
        root.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c)),
        "{root}"
    );
    assert_eq!(
        asked,
        [format!("/api/agents?cwd={}", root.replace('/', "%2F"))]
    );
    // :332-334: `getByRole("button", { name: /^save$/i })` inside the modal
    // (the Settings page behind the overlay also draws a "Save" button).
    let form = cx
        .read(|cx| shell.read(cx).workspace_form())
        .expect("the form");
    assert!(!cx.read(|cx| form.read(cx).model().save_disabled()));
    cx.click_role_in("ws-form", A11yRole::Button, "Save");
    // :338
    cx.wait_until_real("the form closed", LIMIT, |cx| {
        cx.hidden("ws-form") && cx.read(|cx| shell.read(cx).workspace_form().is_none())
    });
    // The form's whole life cost that one agents request.
    assert_eq!(front.count(None, agents), 1);
    // :343: the form POSTed a body.
    let posted = front
        .requests()
        .into_iter()
        .find(|r| r.method == "POST" && r.url == "/api/workspaces")
        .and_then(|r| r.body);
    assert!(posted.is_some_and(|b| b.contains(ws_name)));
    // :346-351
    let made = listed(&w)
        .into_iter()
        .find(|x| x["name"] == ws_name)
        .expect("the new workspace is listed");
    // :354-356
    let made_id = made["id"].as_str().unwrap().to_owned();
    api(
        &w,
        Request::new("DELETE", format!("/api/workspaces/{made_id}")),
    );
    close(cx);
    w.shutdown();
}

// ---- mock-chat.ts under a shell (no spec's) --------------------------------

const MOCK_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-00000000d21d";

/// `mock_chat_backend` (the port of `tests/e2e/helpers/mock-chat.ts`) as a
/// shell's page: the chat binds the mocked session, draws the canned stream
/// once however often the stream is replayed, and the strip's calls stay on
/// the canned page.
#[test]
fn mock_chat_backend_serves_a_shell() {
    own_process("mock_chat_backend_serves_a_shell", mock_chat_backend_flow);
}

fn mock_chat_backend_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    let events = vec![
        json!({"type": "ready", "sessionId": MOCK_SID}),
        init_event("sys-init-d21d"),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        user_text("user-d21d-1", "Say hello."),
        assistant_text("assistant-d21d-1", "Hello from the canned stream."),
    ];
    mock_chat_backend(&t, MOCK_SID, events, None);
    let canned = Arc::new(CannedShellData::new(w.data.clone(), t.clone()));
    let data: Arc<dyn ShellData> = canned.clone();
    let (shell, cx) = page(&mut app, &w, data, "store.json");
    open_composer(&shell, cx);

    // The session POST's id is the chat's session; one POST made it.
    assert_eq!(ready_session(&shell, cx).as_deref(), Some(MOCK_SID));
    assert_eq!(session_posts(&t), 1);
    // The stream's messages are the transcript.
    let stream = format!("**/api/sessions/{MOCK_SID}/stream*");
    cx.wait_until_real("the canned reply", LIMIT, |cx| {
        cx.drawn("transcript") && messages_saying(&shell, cx, "Hello from the canned stream.") == 1
    });
    assert_eq!(messages_saying(&shell, cx, "Say hello."), 1);
    // The mocked stream ends after its bare `ready`, so the EventSource
    // comes back (3 s later) and gets the same events: nothing doubles and
    // the chat stays ready.
    cx.wait_until_real("the stream again", LIMIT, |_| {
        t.count(Some("GET"), &stream) >= 2
    });
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert_eq!(
        messages_saying(&shell, cx, "Hello from the canned stream."),
        1
    );
    assert_eq!(messages_saying(&shell, cx, "Say hello."), 1);
    assert_eq!(ready_session(&shell, cx).as_deref(), Some(MOCK_SID));

    // The strip wrote its tabs to the canned page (the helper answers `{}`),
    // so the engine's strip never saw the mocked session.
    cx.wait_until_real("the strip's PUT", LIMIT, |_| {
        t.requests()
            .into_iter()
            .find(|r| r.method == "PUT" && r.url == "/api/sessions/open-tabs")
            .and_then(|r| r.body)
            .filter(|b| b.contains(MOCK_SID))
    });
    let (status, stored) = api(
        &w,
        Request::get("/api/sessions/open-tabs")
            .header("cookie", format!("claudius.workspace={ws}")),
    );
    assert_eq!(status, 200);
    assert_eq!(stored["tabs"], json!([]), "{stored}");

    // The strip's "+" asks the canned page for a session too.
    cx.click_role(A11yRole::Button, "New session tab");
    cx.wait_until_real("the second session POST", LIMIT, |_| session_posts(&t) == 2);
    close(cx);

    // `CannedShellData`'s own calls, as the shell makes them with no chat
    // open: the helper's replies over the route's defaults.
    let tabs = futures::executor::block_on(canned.open_tabs(&ws)).unwrap();
    assert_eq!(tabs, OpenTabs::default());
    // `opts.activeId` reaches the strip.
    let active = CannedTransport::new(None);
    mock_chat_backend(&active, MOCK_SID, vec![], Some(MOCK_SID));
    let with_active = CannedShellData::new(w.data.clone(), active);
    let tabs = futures::executor::block_on(with_active.open_tabs(&ws)).unwrap();
    assert_eq!(
        tabs,
        OpenTabs {
            active_id: Some(MOCK_SID.into()),
            ..OpenTabs::default()
        }
    );
    let before = session_posts(&t);
    let made = futures::executor::block_on(canned.create_session(&ws)).unwrap();
    assert_eq!(made, MOCK_SID);
    assert_eq!(session_posts(&t), before + 1);
    let puts = t.count(Some("PUT"), "**/api/sessions/open-tabs");
    let put = OpenTabsPut {
        tabs: Some(vec!["x".into()]),
        ..OpenTabsPut::default()
    };
    futures::executor::block_on(canned.put_open_tabs(&ws, put)).unwrap();
    assert_eq!(t.count(Some("PUT"), "**/api/sessions/open-tabs"), puts + 1);
    assert_eq!(
        t.requests().last().and_then(|r| r.body.clone()).as_deref(),
        Some(r#"{"tabs":["x"]}"#)
    );
    // A reply that isn't ok is the call's error: the reply's `error`, or
    // its status.
    let bare = CannedTransport::new(None);
    let on_bare = CannedShellData::new(w.data.clone(), bare.clone());
    let err = futures::executor::block_on(on_bare.create_session(&ws)).unwrap_err();
    assert_eq!(err.to_string(), "not mocked: POST /api/sessions");
    bare.route("**/api/sessions", |_| {
        Some(Reply {
            status: 500,
            headers: vec![],
            body: "down".into(),
        })
    });
    let err = futures::executor::block_on(on_bare.create_session(&ws)).unwrap_err();
    assert_eq!(err.to_string(), "HTTP 500");
    w.shutdown();
}

// ---- multi-turn script_from_events through the fake CLI (U21d3) -------------

/// A multi-turn `script_from_events` script where each turn `match`es a typed
/// prompt, played end-to-end through the real fake CLI, in-process engine,
/// `Shell`, and composer.
#[test]
fn script_from_events_multi_turn_match() {
    own_process(
        "script_from_events_multi_turn_match",
        script_from_events_multi_turn_match_flow,
    );
}

fn script_from_events_multi_turn_match_flow() {
    let events = vec![
        json!({"type": "ready", "sessionId": "aaaaaaaa-bbbb-cccc-dddd-0000000u21d3"}),
        init_event("sys-init-u21d3"),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        user_text("u-u21d3-1", "First scripted prompt"),
        assistant_text("a-u21d3-1", "First matched reply from script."),
        json!({"type": "sdk", "message": {
            "type": "result", "uuid": "r-u21d3-1", "subtype": "success",
            "total_cost_usd": 0.01, "num_turns": 1, "duration_ms": 100, "duration_api_ms": 80,
        }}),
        user_text("u-u21d3-2", "Second scripted prompt"),
        assistant_text("a-u21d3-2", "Second matched reply from script."),
        json!({"type": "sdk", "message": {
            "type": "result", "uuid": "r-u21d3-2", "subtype": "success",
            "total_cost_usd": 0.02, "num_turns": 1, "duration_ms": 120, "duration_api_ms": 90,
        }}),
    ];
    let scripted = script_from_events(&events);
    assert_eq!(
        scripted.prompts,
        [
            Some("First scripted prompt".to_owned()),
            Some("Second scripted prompt".to_owned()),
        ]
    );
    assert_eq!(
        scripted.script["turns"][0]["match"],
        "First scripted prompt"
    );
    assert_eq!(
        scripted.script["turns"][1]["match"],
        "Second scripted prompt"
    );

    let dir = tempfile::tempdir().unwrap();
    let script_path = dir.path().join("multi-turn-script.json");
    scripted.write(&script_path);
    let script_env = script_path.display().to_string();

    let w = world_env(
        test_bins::fake_claude(),
        &["Claudius"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", &script_env)],
    );
    let mut app = app();
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = page(&mut app, &w, data, "store-u21d3.json");

    cx.wait_until_real("the boot's session", LIMIT, |cx| ready_session(&shell, cx));
    open_composer(&shell, cx);

    // Turn 1: send the first typed prompt and wait for its matched reply + idle.
    let first_prompt = scripted.prompts[0].as_deref().expect("first prompt");
    fill(cx, first_prompt);
    cx.click("prompt-send");
    cx.wait_until_real("first matched reply", LIMIT, |cx| {
        cx.drawn("transcript")
            && messages_saying(&shell, cx, "First matched reply from script.") == 1
            && cx.hidden("working-row-head")
    });
    assert_eq!(
        messages_saying(&shell, cx, "Second matched reply from script."),
        0
    );

    // Turn 2: send the second typed prompt and wait for its matched reply + idle.
    open_composer(&shell, cx);
    let second_prompt = scripted.prompts[1].as_deref().expect("second prompt");
    fill(cx, second_prompt);
    cx.click("prompt-send");
    cx.wait_until_real("second matched reply", LIMIT, |cx| {
        cx.drawn("transcript")
            && messages_saying(&shell, cx, "Second matched reply from script.") == 1
            && cx.hidden("working-row-head")
    });

    // Both turns' prompts and matched assistant replies rendered in order.
    let observed: Vec<(Role, String)> = cx.read(|cx| {
        shell
            .read(cx)
            .live_chat()
            .expect("live chat")
            .state()
            .messages
            .iter()
            .map(|m| (m.role, format!("{:?}", m.blocks)))
            .collect()
    });
    assert_eq!(observed.len(), 4, "expected 4 messages, got: {observed:?}");
    assert_eq!(observed[0].0, Role::User);
    assert!(
        observed[0].1.contains("First scripted prompt"),
        "{observed:?}"
    );
    assert_eq!(observed[1].0, Role::Assistant);
    assert!(
        observed[1].1.contains("First matched reply from script."),
        "{observed:?}"
    );
    assert_eq!(observed[2].0, Role::User);
    assert!(
        observed[2].1.contains("Second scripted prompt"),
        "{observed:?}"
    );
    assert_eq!(observed[3].0, Role::Assistant);
    assert!(
        observed[3].1.contains("Second matched reply from script."),
        "{observed:?}"
    );

    close(cx);
    w.shutdown();
}
