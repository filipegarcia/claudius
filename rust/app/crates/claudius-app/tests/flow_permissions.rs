//! Flow batch 2, permissions (U21g): the Playwright permission specs as
//! native flow tests on the headless driver (`claudius-ui-driver`) over the
//! engine in this process (a temporary HOME and config dir, the fake CLI,
//! the updater off). Each test is one spec, named after it, with the spec's
//! steps and assertions in its order and its lines cited; each runs in a
//! process of its own (`world_extra::own_process`). The conventions are
//! `flow_chat_smoke.rs`'s (U21d) and `flow_chat.rs`'s (U21f).
//!
//! The card specs feed the chat a canned stream (`support/canned.rs`), as
//! the specs' own `mockChatBackend` does. The /permissions specs put the
//! page's requests on a canned page (`TransportPermissionsData` over a
//! `CannedTransport`), as their `page.route` does; the /settings halves run
//! on the engine and check the user settings file on disk.
//!
//! What the native port reads from the model, where GPUI has no text query
//! (the drawn element is checked by its selector): the cards' texts
//! (`PermissionCard`, `ElicitationCard`, the ask's form), the page's rules,
//! banner and auto-mode lists (`PermissionsPage`), the settings drafts.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/canned.rs"]
mod canned;
#[path = "support/flow.rs"]
mod flow;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use canned::{CannedTransport, Reply, init_event, mock_chat_backend, user_text};
use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::Shell;
use claudius_permissions::page::{AutoMode, PermissionsPage};
use claudius_permissions::types::{Flag, IaScope, RuleKind, Section, classify_all_shell};
use claudius_permissions::{PermissionsData, TransportPermissionsData};
use claudius_prompts::ChatPrompts;
use claudius_prompts::permission::{PermissionCard, PermissionForm};
use claudius_prompts::view::{AskView, ElicitationView, PermissionView};
use claudius_transport::Transport as _;
use claudius_ui_driver::{Drive as _, Role, app};
use flow::{
    LIMIT, canned_page, click_at, close, fill_field, goto_settings, page, ready_session,
    save_settings, search_settings, side_routes, user_draft, user_settings, user_settings_file,
};
use gpui::{ClipboardItem, Entity, Focusable as _, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use world::World;
use world_extra::{own_process, world_env};

/// The specs' `toBeVisible({timeout: 5_000})` after an answer.
const SHORT: Duration = Duration::from_secs(5);

/// The bodies a spec's `posted` collects, in order.
type Posted = Arc<Mutex<Vec<Value>>>;

fn posted(p: &Posted) -> Vec<Value> {
    p.lock().unwrap().clone()
}

/// The card specs' own `mockChatBackend(page, events)`: the session POST
/// answers `session_id`; its stream is `events`, without the `ephemeral`
/// types from the second connection on (the specs' `EPHEMERAL_EVENT_TYPES`:
/// the mocked stream ends and is fetched again, and the real server never
/// replays an answered prompt); the side endpoints answer empty; and a
/// POST to each of `answer_paths` (`permission`, `elicitation`, `mode`)
/// answers `{ok: true}`, its body kept.
fn card_backend(
    t: &CannedTransport,
    session_id: &str,
    events: Vec<Value>,
    ephemeral: &'static [&'static str],
    answer_paths: &[&str],
) -> Posted {
    let id = session_id.to_owned();
    t.route("**/api/sessions", move |r| {
        (r.method == "POST").then(|| Reply::json(json!({ "id": id }).to_string()))
    });
    let connections = AtomicUsize::new(0);
    t.route(
        &format!("**/api/sessions/{session_id}/stream*"),
        move |_| {
            let first = connections.fetch_add(1, Ordering::SeqCst) == 0;
            let body: Vec<Value> = events
                .iter()
                .filter(|e| first || !ephemeral.contains(&e["type"].as_str().unwrap_or_default()))
                .cloned()
                .collect();
            Some(Reply::sse(&body))
        },
    );
    side_routes(t, session_id);
    let posted = Posted::default();
    for path in answer_paths {
        let log = posted.clone();
        t.route(&format!("**/api/sessions/{session_id}/{path}"), move |r| {
            if r.method != "POST" {
                return None;
            }
            let body = serde_json::from_str(r.body.as_deref().unwrap_or("null"));
            log.lock().unwrap().push(body.unwrap_or(Value::Null));
            Some(Reply::json(r#"{"ok":true}"#))
        });
    }
    posted
}

/// `PRELUDE`, the same in every card spec but for the init's uuid and
/// model.
fn prelude(session_id: &str, uuid: &str, model: &str) -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": session_id}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": uuid, "model": model}}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
    ]
}

fn with(mut events: Vec<Value>, more: impl IntoIterator<Item = Value>) -> Vec<Value> {
    events.extend(more);
    events
}

/// One of a spec's pages: `page.goto("/")` over a canned page.
fn card_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    store: &str,
    build: impl FnOnce(&CannedTransport) -> Posted,
) -> (Entity<Shell>, &'a mut VisualTestContext, Posted) {
    let ws = w.workspaces[0].id.clone();
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    let posted = build(&t);
    let (shell, cx) = canned_page(app, w, &t, store);
    (shell, cx, posted)
}

/// The shown chat's cards.
fn prompts(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<ChatPrompts> {
    cx.read(|cx| {
        let s = shell.read(cx);
        s.chat_prompts(&s.chat_tab()?)
    })
}

fn permission_view(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> Option<Entity<PermissionView>> {
    let p = prompts(shell, cx)?;
    cx.read(|cx| p.overlays.read(cx).permission().cloned())
}

/// `[data-permission-modal]`, visible: the card as drawn (its selector)
/// with what it shows (its model) and its form.
fn modal(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> Option<(PermissionCard, PermissionForm)> {
    if !cx.drawn("permission-modal") {
        return None;
    }
    let v = permission_view(shell, cx)?;
    Some(cx.read(|cx| (v.read(cx).card().clone(), v.read(cx).form().clone())))
}

/// `expect(modal).toBeVisible({timeout: 15_000})`.
fn wait_modal(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> (PermissionCard, PermissionForm) {
    cx.wait_until_real("the permission modal", LIMIT, |cx| modal(shell, cx))
}

/// The modal once `pred` holds for it (`toContainText` retries).
fn wait_modal_where(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    pred: impl Fn(&PermissionCard) -> bool,
) -> PermissionCard {
    cx.wait_until_real(what, LIMIT, |cx| {
        modal(shell, cx).map(|(c, _)| c).filter(|c| pred(c))
    })
}

/// `expect(modal).not.toBeVisible({timeout: 5_000})`.
fn wait_no_modal(cx: &mut VisualTestContext) {
    cx.wait_until_real("the permission modal to go", SHORT, |cx| {
        cx.hidden("permission-modal")
    });
}

/// `getByRole("button", {name})` on the card: the button's selector, with
/// the name checked against the card's own list of buttons.
fn card_button(name: &str) -> &'static str {
    match name {
        "Allow once" => "permission-allow-once",
        "Always (session)" => "permission-allow-session",
        "Always (project)" => "permission-allow-project",
        "Always (user)" => "permission-allow-user",
        "Deny without feedback" => "permission-deny-plain",
        other => panic!("no card button named {other}"),
    }
}

/// `getByRole("button", {name: "Allow once"}).click()`.
fn allow_once(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    let (card, form) = modal(shell, cx).expect("the permission modal");
    assert!(card.buttons(&form).contains(&"Allow once"));
    // A card that took another's place takes no click at first.
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.click(card_button("Allow once"));
}

// ---- prompt-card-close-focus (U22l3) ----------------------------------------

const CLOSE_FOCUS_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-0000022l3a01";

/// `permission(requestId, command)` (prompt-card-close-focus.spec.ts:29-38).
fn close_focus_permission(request_id: &str, command: &str) -> Value {
    json!({
        "type": "permission_request",
        "requestId": request_id,
        "toolName": "Bash",
        "toolUseId": format!("tu-{request_id}"),
        "input": {"command": command},
        "title": format!("Claude wants to run {command}"),
    })
}

/// `getByTestId("prompt-input")`: whether it is focused and enabled, and
/// its value.
fn composer_box(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (bool, bool, String) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let v = c.read(cx);
        (
            v.focus_handle(cx).is_focused(window),
            !v.model().input_disabled(v.session()),
            v.model().value().to_owned(),
        )
    })
}

#[test]
fn prompt_card_close_focus() {
    own_process("prompt_card_close_focus", prompt_card_close_focus_flow);
}

fn prompt_card_close_focus_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    // `mockBackend` (:45-64): the prompts on the stream's first connection
    // only; the permission POST answers `{ok: true}`.
    let backend = |t: &CannedTransport, prompts: Vec<Value>| {
        card_backend(
            t,
            CLOSE_FOCUS_SID,
            with(
                prelude(CLOSE_FOCUS_SID, "sys-u22l3", "claude-sonnet-4-6"),
                prompts,
            ),
            &["permission_request"],
            &["permission"],
        )
    };
    let answered = |p: &Posted| -> Vec<String> {
        posted(p)
            .iter()
            .map(|b| b["requestId"].as_str().unwrap_or_default().to_owned())
            .collect()
    };

    // ── "answering a permission card with the mouse leaves the focus in the
    // composer" (:70-89)
    let (shell, cx, posts) = card_page(&mut app, &w, "store-1.json", |t| {
        backend(
            t,
            vec![close_focus_permission("req-u22l3-a", "rm -rf build")],
        )
    });
    // :74-77
    wait_modal(&shell, cx);
    cx.wait_until_real("the composer, enabled", LIMIT, |cx| {
        composer_box(&shell, cx).1
    });
    // :79: from nowhere.
    cx.update(|window, cx| window.blur(cx));
    // :81-83
    allow_once(&shell, cx);
    wait_no_modal(cx);
    cx.wait_until_real("the answer", SHORT, |_| !posted(&posts).is_empty());
    assert_eq!(answered(&posts), ["req-u22l3-a"]);
    // :86-88: no click first.
    cx.wait_until_real("the composer, focused", SHORT, |cx| {
        composer_box(&shell, cx).0
    });
    cx.simulate_input("now run the tests");
    cx.wait_until_real("the typed prompt", SHORT, |cx| {
        composer_box(&shell, cx).2 == "now run the tests"
    });
    close(cx);

    // ── "the composer waits for the last queued card" (:91-115)
    let (shell, cx, posts) = card_page(&mut app, &w, "store-2.json", |t| {
        backend(
            t,
            vec![
                close_focus_permission("req-u22l3-b", "rm -rf build"),
                close_focus_permission("req-u22l3-c", "npm test"),
            ],
        )
    });
    // :98-102
    let (card, _) = wait_modal(&shell, cx);
    assert_eq!(card.queue_label.as_deref(), Some("1 of 2"));
    cx.update(|window, cx| window.blur(cx));
    // :104-108: the second card comes up, the box stays out of it.
    allow_once(&shell, cx);
    wait_modal_where(&shell, cx, "the second card", |c| {
        c.request_id == "req-u22l3-c"
    });
    cx.settle();
    assert!(!composer_box(&shell, cx).0, "the box waits");
    // :110-114
    allow_once(&shell, cx);
    wait_no_modal(cx);
    cx.wait_until_real("the composer, focused", SHORT, |cx| {
        composer_box(&shell, cx).0
    });
    assert_eq!(answered(&posts), ["req-u22l3-b", "req-u22l3-c"]);
    close(cx);
    w.shutdown();
}

// ---- sdk-update-0.3.268-permission-hints -----------------------------------

const HINTS_SID: &str = "00000000-1111-2222-3333-agent0003268";

/// `permissionEvent(requestId, opts)` (sdk-update-0.3.268-permission-hints
/// .spec.ts:53-65).
fn hints_event(request_id: &str, opts: Value) -> Value {
    let mut e = json!({
        "type": "permission_request",
        "requestId": request_id,
        "toolName": "Bash",
        "toolUseId": format!("toolu_bash_3268_{request_id}"),
        "input": {"command": "rm -rf node_modules/.cache"},
        "title": "Run a shell command",
        "description": "Execute `rm -rf node_modules/.cache` in the project directory.",
        "displayName": "Run Bash",
    });
    for (k, v) in opts.as_object().unwrap() {
        e[k] = v.clone();
    }
    e
}

#[test]
fn sdk_update_0_3_268_permission_hints() {
    own_process("sdk_update_0_3_268_permission_hints", permission_hints_flow);
}

fn permission_hints_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    let backend = |t: &CannedTransport, event: Value| {
        // The spec replays its whole stream on every connection (:77-87).
        card_backend(
            t,
            HINTS_SID,
            with(prelude(HINTS_SID, "sys-3268", "claude-sonnet-4-6"), [event]),
            &[],
            &["permission", "mode"],
        )
    };

    // ── "defaultToNo opens on the decline panel, focused, with no
    // standing-grant affordances" (:137-171)
    let (shell, cx, _) = card_page(&mut app, &w, "store-1.json", |t| {
        backend(
            t,
            hints_event(
                "req-3268-deny",
                json!({"defaultToNo": true, "suppressAlwaysAllowRule": true}),
            ),
        )
    });
    // :146-148
    let (card, _) = wait_modal(&shell, cx);
    assert!(card.default_to_no, "data-default-to-no");
    // :152-154: the decline panel is open without a click, and "Deny
    // without feedback" has the focus.
    let view = permission_view(&shell, cx).expect("the card");
    cx.wait_until_real("Deny without feedback, focused", LIMIT, |cx| {
        cx.drawn(card_button("Deny without feedback"))
            && cx.update(|window, cx| view.read(cx).decline_handle().is_focused(window))
    });
    // :158-161: no standing grant, by button or by the auto-mode tip.
    let (card, form) = modal(&shell, cx).expect("the permission modal");
    assert!(form.show_deny);
    for name in ["Always (session)", "Always (project)", "Always (user)"] {
        assert!(!card.buttons(&form).contains(&name), "{name}");
        assert!(cx.hidden(card_button(name)), "{name}");
    }
    assert!(cx.hidden("permission-auto-mode-tip"));
    // :169-170
    cx.click(card_button("Deny without feedback"));
    wait_no_modal(cx);
    close(cx);

    // ── "suppressAlwaysAllowRule alone hides standing-grant buttons but
    // leaves the deny panel closed" (:173-192)
    let (shell, cx, _) = card_page(&mut app, &w, "store-2.json", |t| {
        backend(
            t,
            hints_event(
                "req-3268-suppress",
                json!({"suppressAlwaysAllowRule": true}),
            ),
        )
    });
    // :182-184
    let (card, form) = wait_modal(&shell, cx);
    assert!(!card.default_to_no, "data-default-to-no");
    // :187-189
    assert!(card.buttons(&form).contains(&"Allow once"));
    assert!(cx.drawn(card_button("Allow once")));
    assert!(!card.buttons(&form).contains(&"Always (session)"));
    assert!(cx.hidden(card_button("Always (session)")));
    assert!(cx.hidden("permission-auto-mode-tip"));
    // :191: the decline panel stays closed until clicked.
    assert!(!form.show_deny);
    assert!(cx.hidden(card_button("Deny without feedback")));
    close(cx);
    w.shutdown();
}

// ---- sdk-update-0.3.187-subagent-permission --------------------------------

const SUBAGENT_SID: &str = "00000000-1111-2222-3333-agent0000187";
const SUBAGENT_ID: &str = "agent-abc123";

/// `EPHEMERAL_EVENT_TYPES` (sdk-update-0.3.187-subagent-permission.spec.ts
/// :73-80).
const SUBAGENT_EPHEMERAL: &[&str] = &[
    "permission_request",
    "ask_user_question",
    "plan_approval_request",
    "feedback_survey",
    "opus_overload_nudge",
    "long_context_credits_required",
];

/// `SUBAGENT_PERMISSION_EVENT` (:49-59), with or without its `agentId`.
fn subagent_event(request_id: &str, agent_id: Option<&str>) -> Value {
    let mut e = json!({
        "type": "permission_request",
        "requestId": request_id,
        "toolName": "Bash",
        "toolUseId": "toolu_subagent_bash_001",
        "input": {"command": "ls -la /tmp"},
        "title": "Run a shell command",
        "description": "Execute `ls -la /tmp` in the project directory.",
        "displayName": "Run Bash",
    });
    if let Some(id) = agent_id {
        e["agentId"] = json!(id);
    }
    e
}

#[test]
fn sdk_update_0_3_187_subagent_permission() {
    own_process(
        "sdk_update_0_3_187_subagent_permission",
        subagent_permission_flow,
    );
}

fn subagent_permission_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    let backend = |t: &CannedTransport, event: Value| {
        card_backend(
            t,
            SUBAGENT_SID,
            with(
                prelude(SUBAGENT_SID, "sys-187", "claude-sonnet-4-6"),
                [event],
            ),
            SUBAGENT_EPHEMERAL,
            &["permission"],
        )
    };

    // ── "permission modal shows Subagent badge when agentId is present"
    // (:156-187)
    let (shell, cx, _) = card_page(&mut app, &w, "store-1.json", |t| {
        backend(
            t,
            subagent_event("req-00000000-perm-0000", Some(SUBAGENT_ID)),
        )
    });
    // :164-165
    let (card, _) = wait_modal(&shell, cx);
    // :168-171: the badge carries the id.
    assert!(cx.drawn("permission-agent-badge"));
    let badge = card.agent_badge.clone().expect("the agent badge");
    assert!(badge.contains(SUBAGENT_ID), "{badge}");
    assert!(badge.contains("Subagent"), "{badge}");
    // :174: the tool's name, in the input's header.
    assert!(cx.drawn("permission-input-toggle"));
    assert!(card.input_toggle_label().contains("Bash"));
    // :185-186
    allow_once(&shell, cx);
    wait_no_modal(cx);
    close(cx);

    // ── "permission modal without agentId shows no Subagent badge"
    // (:189-214)
    let (shell, cx, _) = card_page(&mut app, &w, "store-2.json", |t| {
        backend(t, subagent_event("req-00000001-perm-main", None))
    });
    // :204-205
    let (card, _) = wait_modal(&shell, cx);
    // :208-209
    assert!(cx.hidden("permission-agent-badge"));
    assert_eq!(card.agent_badge, None);
    // :212-213
    allow_once(&shell, cx);
    wait_no_modal(cx);
    close(cx);
    w.shutdown();
}

// ---- sdk-update-0.3.287-prompt-queue ---------------------------------------

const QUEUE_SID: &str = "00000000-1111-2222-3333-queue0000287";

/// `EPHEMERAL` (sdk-update-0.3.287-prompt-queue.spec.ts:57).
const QUEUE_EPHEMERAL: &[&str] = &[
    "permission_request",
    "mcp_elicitation_request",
    "prompt_settled",
];

/// `permission(requestId, command, agentId?)` (:42-52).
fn queue_permission(request_id: &str, command: &str, agent_id: Option<&str>) -> Value {
    let mut e = json!({
        "type": "permission_request",
        "requestId": request_id,
        "toolName": "Bash",
        "toolUseId": format!("tu-{request_id}"),
        "input": {"command": command},
        "title": format!("Run `{command}`"),
    });
    if let Some(id) = agent_id {
        e["agentId"] = json!(id);
    }
    e
}

/// The spec's `mockChatBackend(page, events, {replayPending})` (:65-108).
fn queue_backend(t: &CannedTransport, events: Vec<Value>, replay_pending: bool) -> Posted {
    let posted = card_backend(
        t,
        QUEUE_SID,
        with(prelude(QUEUE_SID, "sys-287", "claude-sonnet-5-5"), events),
        if replay_pending { &[] } else { QUEUE_EPHEMERAL },
        &["permission", "elicitation"],
    );
    // :90-96: this spec's pending-prompts has `elicitations` too.
    t.route(
        &format!("**/api/sessions/{QUEUE_SID}/pending-prompts"),
        |_| {
            Some(Reply::json(
                r#"{"asks":[],"permissions":[],"elicitations":[]}"#,
            ))
        },
    );
    posted
}

fn elicitation_view(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> Option<Entity<ElicitationView>> {
    if !cx.drawn("mcp-elicitation-modal") {
        return None;
    }
    let p = prompts(shell, cx)?;
    cx.read(|cx| p.overlays.read(cx).elicitation().cloned())
}

/// `page.waitForEvent("popup")`'s URL: the last link the card opened.
fn popup(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    let p = prompts(shell, cx)?;
    cx.read(|cx| p.overlays.read(cx).opened().last().cloned())
}

#[test]
fn sdk_update_0_3_287_prompt_queue() {
    own_process("sdk_update_0_3_287_prompt_queue", prompt_queue_flow);
}

fn prompt_queue_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "stacked requests show oldest first with a count; answering
    // advances the queue" (:111-141)
    let (shell, cx, posts) = card_page(&mut app, &w, "store-1.json", |t| {
        queue_backend(
            t,
            vec![
                queue_permission("req-a", "ls -la", Some("agent-one")),
                queue_permission("req-b", "git status", Some("agent-two")),
                queue_permission("req-c", "npm test", None),
            ],
            false,
        )
    });
    // :120-123
    let card = wait_modal_where(&shell, cx, "the first of three", |c| {
        c.summary.contains("ls -la") && c.queue_label.is_some()
    });
    assert!(cx.drawn("permission-queue-count"));
    assert_eq!(card.queue_label.as_deref(), Some("1 of 3"));
    // :128-130
    allow_once(&shell, cx);
    let card = wait_modal_where(&shell, cx, "the second", |c| {
        c.summary.contains("git status")
    });
    assert!(cx.drawn("permission-queue-count"));
    assert_eq!(card.queue_label.as_deref(), Some("1 of 2"));
    // :132-134
    allow_once(&shell, cx);
    let card = wait_modal_where(&shell, cx, "the third", |c| c.summary.contains("npm test"));
    assert!(cx.hidden("permission-queue-count"));
    assert_eq!(card.queue_label, None);
    // :136-137
    allow_once(&shell, cx);
    wait_no_modal(cx);
    // :140: each answer went to its own request, oldest first.
    let ids = cx.wait_until_real("the three answers", LIMIT, |_| {
        let p = posted(&posts);
        (p.len() >= 3).then_some(p)
    });
    let ids: Vec<&str> = ids
        .iter()
        .map(|b| b["requestId"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(ids, ["req-a", "req-b", "req-c"]);
    close(cx);

    // ── "a prompt settled elsewhere is dropped from the queue" (:143-157)
    let (shell, cx, _) = card_page(&mut app, &w, "store-2.json", |t| {
        queue_backend(
            t,
            vec![
                queue_permission("req-x", "rm -rf build", None),
                queue_permission("req-y", "make release", None),
                json!({"type": "prompt_settled", "kind": "permission", "requestId": "req-x"}),
            ],
            false,
        )
    });
    // :152-156
    let card = wait_modal_where(&shell, cx, "the one still waiting", |c| {
        c.summary.contains("make release")
    });
    assert!(!format!("{card:?}").contains("rm -rf build"), "{card:?}");
    assert!(cx.hidden("permission-queue-count"));
    assert_eq!(card.queue_label, None);
    close(cx);

    // ── "URL sign-in prompt shows the destination and opens it on accept"
    // (:161-190)
    let (shell, cx, posts) = card_page(&mut app, &w, "store-3.json", |t| {
        queue_backend(
            t,
            vec![json!({
                "type": "mcp_elicitation_request",
                "requestId": "eli-url",
                "serverName": "linear",
                "message": "Sign in to Linear to let Claude read your issues.",
                "mode": "url",
                "url": "https://linear.app/oauth/authorize?client_id=abc",
                "elicitationId": "e-1",
            })],
            false,
        )
    });
    // :176-180
    let view = cx.wait_until_real("the elicitation modal", LIMIT, |cx| {
        elicitation_view(&shell, cx)
    });
    let card = cx.read(|cx| view.read(cx).card().clone());
    assert!(cx.drawn("mcp-elicitation-server"));
    assert_eq!(card.server_name, "linear");
    assert!(cx.drawn("mcp-elicitation-host"));
    assert_eq!(
        card.url.as_ref().map(|u| u.host.as_str()),
        Some("linear.app")
    );
    assert!(cx.drawn("mcp-elicitation-message"));
    let message = card.message.clone().unwrap_or_default();
    assert!(message.contains("Sign in to Linear"), "{message}");
    // :185-189: the link opens, the card goes, the accept is posted.
    cx.click("mcp-elicitation-open");
    let url = popup(&shell, cx).expect("the popup");
    assert!(url.contains("linear.app/oauth/authorize"), "{url}");
    cx.wait_until_real("the elicitation modal to go", SHORT, |cx| {
        cx.hidden("mcp-elicitation-modal")
    });
    let bodies = cx.wait_until_real("the accept", LIMIT, |_| {
        let p = posted(&posts);
        (!p.is_empty()).then_some(p)
    });
    assert_eq!(
        bodies,
        [json!({"requestId": "eli-url", "decision": {"action": "accept"}})]
    );
    close(cx);

    // ── "URL prompt with no elicitationId waits for 'I'm done, continue'"
    // (:195-241)
    let (shell, cx, posts) = card_page(&mut app, &w, "store-4.json", |t| {
        queue_backend(
            t,
            vec![json!({
                "type": "mcp_elicitation_request",
                "requestId": "eli-nocomplete",
                "serverName": "linear",
                "message": "Finish signing in, then come back.",
                "mode": "url",
                "url": "https://linear.app/oauth/authorize?client_id=abc",
            })],
            true,
        )
    });
    // :214-215
    cx.wait_until_real("the elicitation modal", LIMIT, |cx| {
        elicitation_view(&shell, cx)
    });
    // :217-222: opening the link doesn't answer the prompt.
    cx.click("mcp-elicitation-open");
    assert!(popup(&shell, cx).is_some(), "the popup");
    assert_eq!(posted(&posts), Vec::<Value>::new());
    assert!(cx.drawn("mcp-elicitation-modal"));
    // :230-236: "I'm done, continue" accepts. The mocked stream replays the
    // pending prompt, which can remount the card (its "opened" state gone):
    // open the link again then, as the spec does.
    cx.wait_until_real("the done button's click", LIMIT, |cx| {
        if !cx.drawn("mcp-elicitation-done") {
            if cx.drawn("mcp-elicitation-open") {
                cx.click("mcp-elicitation-open");
            }
            return false;
        }
        cx.click("mcp-elicitation-done");
        true
    });
    // :237-240
    cx.wait_until_real("the elicitation modal to go", SHORT, |cx| {
        cx.hidden("mcp-elicitation-modal")
    });
    let bodies = cx.wait_until_real("the accept", LIMIT, |_| {
        let p = posted(&posts);
        (!p.is_empty()).then_some(p)
    });
    assert_eq!(
        bodies[0],
        json!({"requestId": "eli-nocomplete", "decision": {"action": "accept"}})
    );
    close(cx);

    // ── "a non-http URL can't be opened — only declined" (:243-262)
    let (shell, cx, posts) = card_page(&mut app, &w, "store-5.json", |t| {
        queue_backend(
            t,
            vec![json!({
                "type": "mcp_elicitation_request",
                "requestId": "eli-bad",
                "serverName": "sketchy",
                "message": "Click to continue",
                "mode": "url",
                "url": "javascript:alert(document.cookie)",
            })],
            false,
        )
    });
    // :257-259: the warning shows and "Open link" is disabled (no link to
    // open; a click on it does nothing).
    let view = cx.wait_until_real("the elicitation modal", LIMIT, |cx| {
        elicitation_view(&shell, cx)
    });
    assert!(cx.drawn("mcp-elicitation-unsafe-url"));
    assert!(cx.drawn("mcp-elicitation-open"));
    assert_eq!(cx.read(|cx| view.read(cx).card().url.clone()), None);
    cx.click("mcp-elicitation-open");
    assert_eq!(popup(&shell, cx), None);
    assert_eq!(posted(&posts), Vec::<Value>::new());
    // :260-261
    cx.click("mcp-elicitation-decline");
    let bodies = cx.wait_until_real("the decline", LIMIT, |_| {
        let p = posted(&posts);
        (!p.is_empty()).then_some(p)
    });
    assert_eq!(
        bodies,
        [json!({"requestId": "eli-bad", "decision": {"action": "decline"}})]
    );
    close(cx);

    // ── "form prompt validates and sends typed content" (:264-303)
    let (shell, cx, posts) = card_page(&mut app, &w, "store-6.json", |t| {
        queue_backend(
            t,
            vec![json!({
                "type": "mcp_elicitation_request",
                "requestId": "eli-form",
                "serverName": "deploy",
                "message": "Which environment should I deploy to?",
                "mode": "form",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "env": {"type": "string", "title": "Environment", "enum": ["staging", "production"]},
                        "replicas": {"type": "integer", "title": "Replicas", "minimum": 1, "maximum": 10},
                    },
                    "required": ["env"],
                },
            })],
            false,
        )
    });
    // :285-286
    let view = cx.wait_until_real("the elicitation modal", LIMIT, |cx| {
        elicitation_view(&shell, cx)
    });
    // :289-291: the required field is missing: an error, nothing sent.
    cx.click("mcp-elicitation-submit");
    assert!(cx.drawn("mcp-elicitation-error-env"));
    assert_eq!(posted(&posts).len(), 0);
    // :293: `getByLabel("Environment").selectOption("staging")`. The
    // native `<select>` is a row of options: "Choose…", then the enum's.
    let fields = cx.read(|cx| view.read(cx).card().fields.clone());
    let env = fields.iter().find(|f| f.key == "env").expect("env");
    assert_eq!(env.label, "Environment");
    cx.click("mcp-elicitation-field-env");
    cx.click("mcp-elicitation-option-env-1");
    // :294
    cx.click("mcp-elicitation-field-replicas");
    cx.simulate_input("3");
    cx.settle();
    // :298-302
    cx.click("mcp-elicitation-submit");
    cx.wait_until_real("the elicitation modal to go", SHORT, |cx| {
        cx.hidden("mcp-elicitation-modal")
    });
    let bodies = cx.wait_until_real("the form's answer", LIMIT, |_| {
        let p = posted(&posts);
        (!p.is_empty()).then_some(p)
    });
    assert_eq!(
        bodies,
        [json!({
            "requestId": "eli-form",
            "decision": {"action": "accept", "content": {"env": "staging", "replicas": 3}},
        })]
    );
    close(cx);

    // ── "a fetch moved to the background shows 'Continuing in
    // background'" (:307-352)
    let (shell, cx, _) = card_page(&mut app, &w, "store-7.json", |t| {
        queue_backend(
            t,
            vec![
                json!({"type": "sdk", "message": {
                    "type": "assistant", "uuid": "a-287", "parent_tool_use_id": null,
                    "message": {
                        "id": "msg_287", "model": "claude-sonnet-5-5",
                        "content": [
                            {"type": "text", "text": "Fetching the changelog."},
                            {"type": "tool_use", "id": "toolu_fetch_287", "name": "WebFetch", "input": {"url": "https://example.com/changelog"}},
                        ],
                        "usage": {"input_tokens": 10, "output_tokens": 5},
                    },
                }}),
                json!({"type": "sdk", "message": {
                    "type": "user", "uuid": "tr-287", "parent_tool_use_id": null,
                    "message": {"role": "user", "content": [{
                        "type": "tool_result", "tool_use_id": "toolu_fetch_287",
                        "content": "This fetch is continuing in the background; its result will follow.",
                    }]},
                    "tool_use_result": {"detachedToolCall": true},
                }}),
            ],
            false,
        )
    });
    // :349-351: the WebFetch call's card, with its badge. The badge's text
    // is the view's own literal; the card's `detached` is what draws it.
    cx.wait_until_real("the WebFetch call", LIMIT, |cx| {
        cx.drawn("tool-call:WebFetch")
    });
    cx.wait_until_real("the detached badge", LIMIT, |cx| {
        cx.drawn("tool-call-detached-badge")
    });
    let rows = cx.read(|cx| {
        let s = shell.read(cx);
        let view = s
            .chat_tab()
            .and_then(|t| s.chat_view(&t))
            .expect("the chat");
        format!("{:?}", view.read(cx).transcript().rows)
    });
    assert!(rows.contains("WebFetch"), "{rows}");
    assert!(rows.contains("detached: true"), "{rows}");
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.301-hook-ask-reason -------------------------------------

const HOOK_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-000002301h01";
const HOOK_REASON: &str = "deploy-guard: production deploys need a human to confirm";

#[test]
fn cc_parity_2_1_301_hook_ask_reason() {
    own_process("cc_parity_2_1_301_hook_ask_reason", hook_ask_reason_flow);
}

fn hook_ask_reason_flow() {
    // `activateClaudiusWorkspace` (:27-29): the world's workspace.
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    // `helpers/mock-chat.ts`' `mockChatBackend`.
    let backend = |t: &CannedTransport, events: Vec<Value>| {
        mock_chat_backend(t, HOOK_SID, events, None);
        Posted::default()
    };
    let ready = || json!({"type": "ready", "sessionId": HOOK_SID});
    let replay_done = || json!({"type": "replay_done", "hasMoreAbove": false});

    // ── "a hook's ask shows the hook's reason on the permission prompt"
    // (:31-67)
    let (shell, cx, _) = card_page(&mut app, &w, "store-1.json", |t| {
        backend(
            t,
            vec![
                ready(),
                init_event("sys-init-301h"),
                user_text("u-1", "Ship the release to production."),
                json!({"type": "sdk", "message": {
                    "type": "assistant", "uuid": "a-1",
                    "message": {
                        "id": "msg_a-1", "role": "assistant",
                        "content": [{"type": "tool_use", "id": "toolu_deploy_301", "name": "Bash", "input": {"command": "./scripts/deploy.sh --prod"}}],
                    },
                }}),
                replay_done(),
                json!({
                    "type": "permission_request",
                    "requestId": "perm-301-hook",
                    "toolName": "Bash",
                    "toolUseId": "toolu_deploy_301",
                    "input": {"command": "./scripts/deploy.sh --prod"},
                    "hookAsk": {"reason": HOOK_REASON},
                }),
            ],
        )
    });
    // :60-63
    cx.wait_until_real("the hook's row", LIMIT, |cx| {
        cx.drawn("permission-hook-reason")
    });
    let (card, _) = modal(&shell, cx).expect("the permission modal");
    let row = card.hook_text().expect("the hook's text");
    assert!(row.contains("Asked by a hook:"), "{row}");
    assert!(row.contains(HOOK_REASON), "{row}");
    close(cx);

    // ── "a hook's ask without a reason still says a hook asked" (:69-87)
    let (shell, cx, _) = card_page(&mut app, &w, "store-2.json", |t| {
        backend(
            t,
            vec![
                ready(),
                init_event("sys-init-301h3"),
                replay_done(),
                json!({
                    "type": "permission_request",
                    "requestId": "perm-301-hook-bare",
                    "toolName": "Bash",
                    "toolUseId": "toolu_bare_301",
                    "input": {"command": "./scripts/deploy.sh --prod"},
                    "hookAsk": {},
                }),
            ],
        )
    });
    // :84-86
    cx.wait_until_real("the hook's row", LIMIT, |cx| {
        cx.drawn("permission-hook-reason")
    });
    let (card, _) = modal(&shell, cx).expect("the permission modal");
    assert_eq!(card.hook_text().as_deref(), Some("Asked by a hook"));
    close(cx);

    // ── "an ordinary ask shows no hook line" (:89-105)
    let (shell, cx, _) = card_page(&mut app, &w, "store-3.json", |t| {
        backend(
            t,
            vec![
                ready(),
                init_event("sys-init-301h2"),
                replay_done(),
                json!({
                    "type": "permission_request",
                    "requestId": "perm-301-plain",
                    "toolName": "Bash",
                    "toolUseId": "toolu_plain_301",
                    "input": {"command": "ls"},
                }),
            ],
        )
    });
    // :103-104
    let card = wait_modal_where(&shell, cx, "the plain ask", |c| {
        c.summary == "Claude wants to use Bash"
    });
    assert!(cx.drawn("permission-summary"));
    assert!(cx.hidden("permission-hook-reason"));
    assert_eq!(card.hook_text(), None);
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.310-permission-symlink-target ---------------------------

const SYMLINK_SID: &str = "00000000-1111-2222-3333-agent0002310";

/// `readPermission(id, filePath, symlink?)`
/// (cc-parity-2.1.310-permission-symlink-target.spec.ts:45-56).
fn read_permission(id: &str, file_path: &str, symlink: Option<Value>) -> Value {
    let mut e = json!({
        "type": "permission_request",
        "requestId": format!("req-2310-{id}"),
        "toolName": "Read",
        "toolUseId": format!("toolu_read_2310_{id}"),
        "input": {"file_path": file_path},
        "title": format!("Claude wants to read {file_path}"),
        "displayName": "Read",
    });
    if let Some(s) = symlink {
        e["symlink"] = s;
    }
    e
}

#[test]
fn cc_parity_2_1_310_permission_symlink_target() {
    own_process(
        "cc_parity_2_1_310_permission_symlink_target",
        permission_symlink_target_flow,
    );
}

fn permission_symlink_target_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    let backend = |t: &CannedTransport, event: Value| {
        card_backend(
            t,
            SYMLINK_SID,
            with(
                prelude(SYMLINK_SID, "sys-2310", "claude-sonnet-4-6"),
                [event],
            ),
            &[],
            &["permission"],
        )
    };

    // ── "a Read through a link leading outside the project names the real
    // file" (:110-141)
    let (shell, cx, _) = card_page(&mut app, &w, "store-1.json", |t| {
        backend(
            t,
            read_permission(
                "outside",
                "/Users/dev/project/notes.txt",
                Some(json!({
                    "target": "/Users/dev/.ssh/id_ed25519",
                    "outsideWorkingDirs": true,
                    "operation": "read",
                })),
            ),
        )
    });
    // :121-123
    let (card, _) = wait_modal(&shell, cx);
    assert!(card.summary.contains("notes.txt"), "{}", card.summary);
    // :125-130
    assert!(cx.drawn("permission-symlink-target"));
    let row = card.symlink.clone().expect("the symlink row");
    assert!(row.outside_working_dirs, "data-outside-working-dirs");
    assert_eq!(
        row.text(),
        "This will read /Users/dev/.ssh/id_ed25519 (outside working directory) via a symlink"
    );
    // :139-140: the row is display-only; the prompt still answers.
    allow_once(&shell, cx);
    wait_no_modal(cx);
    close(cx);

    // ── "a link inside the project shows the plain target line" (:143-158)
    let (shell, cx, _) = card_page(&mut app, &w, "store-2.json", |t| {
        backend(
            t,
            read_permission(
                "inside",
                "/Users/dev/project/current.log",
                Some(json!({
                    "target": "/Users/dev/project/logs/2026-10-24.log",
                    "outsideWorkingDirs": false,
                    "operation": "read",
                })),
            ),
        )
    });
    // :154-157
    cx.wait_until_real("the symlink row", LIMIT, |cx| {
        cx.drawn("permission-symlink-target")
    });
    let (card, _) = modal(&shell, cx).expect("the permission modal");
    let row = card.symlink.clone().expect("the symlink row");
    assert!(!row.outside_working_dirs, "data-outside-working-dirs");
    assert_eq!(
        row.text(),
        "Symlink target: /Users/dev/project/logs/2026-10-24.log"
    );
    close(cx);

    // ── "a regular file shows no symlink row" (:160-166)
    let (shell, cx, _) = card_page(&mut app, &w, "store-3.json", |t| {
        backend(
            t,
            read_permission("plain", "/Users/dev/project/README.md", None),
        )
    });
    let (card, _) = wait_modal(&shell, cx);
    assert!(cx.hidden("permission-symlink-target"));
    assert_eq!(card.symlink, None);
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.321-permission-mcp-name ---------------------------------

const MCP_SID: &str = "00000000-1111-2222-3333-agent0002321";

/// `mcpPermission(serverName)` (cc-parity-2.1.321-permission-mcp-name
/// .spec.ts:38-49).
fn mcp_permission(server_name: &str) -> Value {
    json!({
        "type": "permission_request",
        "requestId": "req-2321-mcp",
        "toolName": "mcp__tracker__create_issue",
        "toolUseId": "toolu_mcp_2321",
        "input": {"title": "Flaky retry test in auth.spec.ts"},
        "title": "Claude wants to use create_issue",
        "displayName": "create_issue",
        "mcpServer": {"name": server_name, "source": "plugin"},
    })
}

/// `permission-mcp-source-badge`'s text, once the badge is drawn.
fn mcp_badge(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("permission-mcp-source-badge") {
        return None;
    }
    modal(shell, cx)?.0.mcp_badge.map(|b| b.text)
}

/// `permission-hidden-chars`' text, when the banner is drawn.
fn hidden_chars_banner(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("permission-hidden-chars") {
        return None;
    }
    let (card, _) = modal(shell, cx)?;
    Some(claudius_prompts::permission::hidden_chars_text(
        card.hidden_char_count,
    ))
}

#[test]
fn cc_parity_2_1_321_permission_mcp_name() {
    own_process(
        "cc_parity_2_1_321_permission_mcp_name",
        permission_mcp_name_flow,
    );
}

fn permission_mcp_name_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    let backend = |t: &CannedTransport, server_name: &str| {
        card_backend(
            t,
            MCP_SID,
            with(
                prelude(MCP_SID, "sys-2321", "claude-sonnet-5-5"),
                [mcp_permission(server_name)],
            ),
            &[],
            &["permission"],
        )
    };

    // ── "the source badge shows the hidden character and the banner
    // counts it" (:79-98): "tracker" + RIGHT-TO-LEFT OVERRIDE + "kcehc".
    let (shell, cx, _) = card_page(&mut app, &w, "store-1.json", |t| {
        backend(t, "tracker\u{202E}kcehc")
    });
    // :84-85
    wait_modal(&shell, cx);
    // :87-88
    assert_eq!(
        mcp_badge(&shell, cx).as_deref(),
        Some("MCP \u{b7} tracker\u{2039}U+202E\u{203A}kcehc (plugin)")
    );
    // :89-91
    let banner = hidden_chars_banner(&shell, cx).expect("the hidden-characters banner");
    assert!(
        banner.contains("Contains 1 hidden/bidi character"),
        "{banner}"
    );
    // :96-97
    allow_once(&shell, cx);
    wait_no_modal(cx);
    close(cx);

    // ── "a look-alike name (Hangul filler, LRM) is caught by the name
    // rule too" (:100-107)
    let (shell, cx, _) = card_page(&mut app, &w, "store-2.json", |t| {
        backend(t, "tracker\u{3164}\u{200E}")
    });
    // :103-105
    let badge = cx.wait_until_real("the source badge", LIMIT, |cx| mcp_badge(&shell, cx));
    assert_eq!(
        badge,
        "MCP \u{b7} tracker\u{2039}U+3164\u{203A}\u{2039}U+200E\u{203A} (plugin)"
    );
    // :106
    let banner = hidden_chars_banner(&shell, cx).expect("the hidden-characters banner");
    assert!(
        banner.contains("Contains 2 hidden/bidi characters"),
        "{banner}"
    );
    close(cx);

    // ── "a clean server name shows as-is with no banner" (:109-116)
    let (shell, cx, _) = card_page(&mut app, &w, "store-3.json", |t| backend(t, "tracker"));
    // :112-114
    let badge = cx.wait_until_real("the source badge", LIMIT, |cx| mcp_badge(&shell, cx));
    assert_eq!(badge, "MCP \u{b7} tracker (plugin)");
    // :115
    assert!(cx.hidden("permission-hidden-chars"));
    assert_eq!(modal(&shell, cx).expect("the modal").0.hidden_char_count, 0);
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.314-ask-paste-other -------------------------------------

const ASK_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-00000314ask1";
const ASK_PASTED: &str = "Use the existing release script in scripts/release.sh, then tag";

/// `EVENTS` (cc-parity-2.1.314-ask-paste-other.spec.ts:30-76).
fn ask_events() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": ASK_SID}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-init-314ask", "model": "claude-sonnet-4-6"}}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        json!({"type": "sdk", "at": 1_774_000_000_000u64, "message": {
            "type": "user", "uuid": "user-ask-1", "parent_tool_use_id": null, "isSynthetic": false,
            "message": {"role": "user", "content": [{"type": "text", "text": "Cut the 0.4 release."}]},
        }}),
        json!({"type": "sdk", "at": 1_774_000_001_000u64, "message": {
            "type": "assistant", "uuid": "assistant-ask-1", "parent_tool_use_id": null,
            "message": {
                "id": "msg_ask_1", "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": "Before I start, one question about how you ship releases."}],
                "usage": {"input_tokens": 40, "output_tokens": 20},
            },
        }}),
        json!({
            "type": "ask_user_question",
            "requestId": "req-314-ask",
            "toolUseId": "toolu_314_ask",
            "questions": [{
                "question": "How should I publish the release?",
                "header": "Release",
                "multiSelect": false,
                "options": [
                    {"label": "GitHub release", "description": "Draft a GitHub release with generated notes."},
                    {"label": "npm publish", "description": "Bump the version and publish to npm."},
                ],
            }],
        }),
    ]
}

/// The live ask's card, once drawn.
fn ask_view(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Entity<AskView>> {
    if !cx.drawn("ask-user-question") {
        return None;
    }
    let p = prompts(shell, cx)?;
    cx.read(|cx| p.inline.read(cx).view().cloned())
}

/// `pasteIntoFocused(page, text)` (:106-113): a paste (Cmd+V) on whatever
/// has the focus.
fn paste_into_focused(cx: &mut VisualTestContext, text: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    cx.press("cmd-v");
}

/// `option.focus()`: the focus on the card's options, with no pick (the
/// native options aren't focus stops of their own; the card is).
fn focus_option(view: &Entity<AskView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let handle = view.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.settle();
    assert!(
        cx.update(|window, cx| view.read(cx).focus_handle(cx).is_focused(window)),
        "the option's focus"
    );
}

/// The "Other" box of the card: whether it is open, its value, and whether
/// it has the focus.
fn other(view: &Entity<AskView>, cx: &mut VisualTestContext) -> (bool, String, bool) {
    cx.update(|window, cx| {
        let v = view.read(cx);
        let w = v.form().working();
        (
            w.show_other,
            w.custom.to_owned(),
            v.other_focused(window, cx),
        )
    })
}

#[test]
fn cc_parity_2_1_314_ask_paste_other() {
    own_process("cc_parity_2_1_314_ask_paste_other", ask_paste_other_flow);
}

fn ask_paste_other_flow() {
    // `activateClaudiusWorkspace` and `mockChatBackend` (:115-118).
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "pasting while an option row has focus lands the text in Other"
    // (:120-151)
    let (shell, cx, _) = card_page(&mut app, &w, "store-1.json", |t| {
        flow::spec_backend(t, ASK_SID, ask_events());
        Posted::default()
    });
    // :122-123
    let view = cx.wait_until_real("the ask's card", LIMIT, |cx| ask_view(&shell, cx));
    // :125-127
    assert!(cx.drawn("ask-option-0"));
    focus_option(&view, cx);
    // :129
    paste_into_focused(cx, ASK_PASTED);
    // :133-136: Other is open, holds the paste, and has the focus. One of
    // the two Other boxes shows (`toHaveCount(1)`): with no option preview
    // it is the right pane's.
    let boxes = [
        cx.drawn("ask-other-input"),
        cx.drawn("ask-other-input-inline"),
    ];
    assert_eq!(boxes, [true, false]);
    assert_eq!(other(&view, cx), (true, ASK_PASTED.to_owned(), true));
    // :139-141: a second paste from an option appends (CRLF arrives as LF).
    focus_option(&view, cx);
    paste_into_focused(cx, "v0.4.0\r\nthen announce");
    let appended = format!("{ASK_PASTED} v0.4.0\nthen announce");
    assert_eq!(other(&view, cx).1, appended);
    // :145-147: a paste inside Other is the field's own; the card doesn't
    // take it too (no double insert, none of the card's joining space).
    // The spec's synthetic event inserts nothing; a real paste inserts
    // once, at the caret.
    let field = cx
        .read(|cx| view.read(cx).other_input())
        .expect("the Other box");
    cx.update(|window, cx| {
        let handle = field.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.settle();
    assert!(other(&view, cx).2, "Other's focus");
    paste_into_focused(cx, "ignored by the card");
    assert_eq!(other(&view, cx).1, format!("{appended}ignored by the card"));
    close(cx);
    w.shutdown();
}

// ---- the permissions page --------------------------------------------------

/// `field.locator("select").selectOption(..)` on a catalog row: the
/// native select is a trigger (`catalog-<key>`) and its options
/// (`catalog-<key>-<index>`, "Default" first).
fn select_catalog(cx: &mut VisualTestContext, key: &str, index: usize) {
    click_at(cx, &format!("catalog-{key}"));
    let option = format!("catalog-{key}-{index}");
    cx.wait_until_real("the select's options", LIMIT, |cx| cx.drawn(&option));
    cx.click(option.as_str());
}

/// `page.goto("/permissions")` with the page's requests on the canned page
/// `t` (the specs' `page.route`), the rest of the shell on the engine.
fn permissions_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    t: &CannedTransport,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = page(app, w, data, store);
    // An active window: a field's blur is only told to an active one.
    cx.update(|window, _| window.activate_window());
    let perms: Arc<dyn PermissionsData> = Arc::new(TransportPermissionsData::new(
        t.shared(),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| s.set_permissions_data(perms, cx));
    cx.wait_until_real("the workspace", LIMIT, |cx| {
        cx.read(|cx| shell.read(cx).state().active_workspace().is_some())
    });
    let ws = w.workspaces[0].id.clone();
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws, WorkspacePage::Permissions), cx)
    });
    cx.settle();
    (shell, cx)
}

/// The Permissions page's state, once it is drawn.
fn permissions(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<PermissionsPage> {
    if !cx.drawn("permissions-screen") {
        return None;
    }
    cx.read(|cx| {
        shell
            .read(cx)
            .permissions_screen()?
            .read(cx)
            .page()
            .cloned()
    })
}

/// The page once its first read landed.
fn loaded_permissions(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> PermissionsPage {
    cx.wait_until_real("the permissions page", LIMIT, |cx| {
        permissions(shell, cx).filter(|p| !p.loading)
    })
}

/// A canned page for a /permissions spec: what no route takes goes to the
/// engine, as to the dev server.
fn permissions_routes(w: &World) -> CannedTransport {
    CannedTransport::new(Some(w.data.page(&w.workspaces[0].id)))
}

/// `EMPTY_RULES` for every scope, on the rules GET.
fn empty_rules_route(t: &CannedTransport, empty: Value) {
    let body = json!({"user": empty, "project": empty, "local": empty}).to_string();
    t.route("**/api/settings/permissions**", move |r| {
        (r.method == "GET").then(|| Reply::json(body.clone()))
    });
}

/// `page.route("**/api/sessions**")`: a GET answers `[]`.
fn no_sessions_route(t: &CannedTransport) {
    t.route("**/api/sessions**", |r| {
        (r.method == "GET").then(|| Reply::json("[]"))
    });
}

/// The specs' `/api/settings/auto-mode` mock: a GET answers the config, a
/// POST merges its `patch` into it and answers `{ok, autoMode}`. The last
/// patch is kept (`lastAutoModePatch`).
fn auto_mode_route(t: &CannedTransport, config: Value) -> Arc<Mutex<Option<Value>>> {
    let config = Arc::new(Mutex::new(config));
    let last = Arc::new(Mutex::new(None));
    let kept = last.clone();
    t.route("**/api/settings/auto-mode**", move |r| {
        let mut config = config.lock().unwrap();
        match r.method.as_str() {
            "GET" => Some(Reply::json(json!({"autoMode": *config}).to_string())),
            "POST" => {
                let body: Value = serde_json::from_str(r.body.as_deref().unwrap_or("null"))
                    .unwrap_or(Value::Null);
                let patch = body["patch"].clone();
                for (k, v) in patch.as_object().into_iter().flatten() {
                    config[k] = v.clone();
                }
                *kept.lock().unwrap() = Some(patch);
                Some(Reply::json(
                    json!({"ok": true, "autoMode": *config}).to_string(),
                ))
            }
            _ => None,
        }
    });
    last
}

/// `expect.poll(() => lastAutoModePatch).toEqual(want)`.
fn wait_patch(cx: &mut VisualTestContext, last: &Arc<Mutex<Option<Value>>>, want: Value) {
    let t0 = std::time::Instant::now();
    loop {
        cx.settle();
        let got = last.lock().unwrap().clone();
        if got.as_ref() == Some(&want) {
            return;
        }
        assert!(
            t0.elapsed() < LIMIT,
            "the last auto-mode patch stayed {got:?}, not {want}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `getByRole("radio", {name: "Account"}).click()`, then the Auto mode tab
/// (`permissions-tab-auto-mode`), once it shows; the tab's first read.
fn open_auto_mode_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> AutoMode {
    cx.click_role(Role::RadioButton, "Account");
    cx.wait_until_real("the Auto mode tab", LIMIT, |cx| {
        cx.drawn("permissions-tab-auto-mode")
    });
    cx.click("permissions-tab-auto-mode");
    auto_mode(shell, cx, "the auto-mode config", |a| !a.loading)
}

/// The Auto mode tab's state once `pred` holds.
fn auto_mode(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    pred: impl Fn(&AutoMode) -> bool,
) -> AutoMode {
    cx.wait_until_real(what, LIMIT, |cx| {
        permissions(shell, cx)?.auto.filter(|a| pred(a))
    })
}

// ---- cc-parity-2.1.207-disable-auto-mode -----------------------------------

#[test]
fn cc_parity_2_1_207_disable_auto_mode() {
    own_process(
        "cc_parity_2_1_207_disable_auto_mode",
        disable_auto_mode_flow,
    );
}

fn disable_auto_mode_flow() {
    // `activateClaudiusWorkspace` (:65): the world's workspace.
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    // `clearDisableAutoMode` (:68): the world's HOME is new, so the user
    // settings have no `disableAutoMode` to clear.
    assert_eq!(user_settings(&w).get("disableAutoMode"), None);
    // :75-85: the open-tabs PUT is stubbed, so the second `goto("/")` has no
    // tab to restore and binds a session of its own.
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    t.route("**/api/sessions/open-tabs", |r| {
        (r.method == "PUT").then(|| Reply::json(r#"{"ok":true}"#))
    });

    // ── "the Permissions catalog exposes disableAutoMode and it hides Auto
    // from the mode picker" (:92-148)
    // 1. Before setting anything, Auto is offered (:96-103).
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-1.json");
    let first = cx.wait_until_real("the bound session", LIMIT, |cx| ready_session(&shell, cx));
    cx.wait_until_real("the mode selector", LIMIT, |cx| {
        cx.drawn("mode-selector-trigger")
    });
    cx.click("mode-selector-trigger");
    cx.wait_until_real("Auto in the menu", LIMIT, |cx| {
        cx.drawn("mode-selector-option-auto")
    });
    cx.press("escape");
    cx.wait_until_real("the menu to close", SHORT, |cx| {
        cx.hidden("mode-selector-menu")
    });

    // 2. Flip the setting on the Settings page (:106-111).
    let screen = goto_settings(&shell, cx, &w);
    search_settings(&screen, cx, "disableAutoMode");
    cx.wait_until_real("the catalog row", LIMIT, |cx| {
        cx.drawn("catalog-field-disableAutoMode")
    });
    // `selectOption("disable")`: "Default", then the key's one option.
    select_catalog(cx, "disableAutoMode", 1);
    assert_eq!(user_draft(&screen, cx)["disableAutoMode"], json!("disable"));
    save_settings(&screen, cx);
    // :114-120: it round-trips through the API (and is in the file).
    cx.wait_until_real("the saved setting", LIMIT, |_| {
        user_settings(&w)["disableAutoMode"] == json!("disable")
    });
    assert_eq!(user_settings_file()["disableAutoMode"], json!("disable"));
    // :127-128: the row shows again under the same search.
    search_settings(&screen, cx, "disableAutoMode");
    cx.wait_until_real("the catalog row", LIMIT, |cx| {
        cx.drawn("catalog-field-disableAutoMode")
    });
    close(cx);

    // 3. Back in chat, "Auto" is gone from the picker (:136-141).
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-1.json");
    let second = cx.wait_until_real("the bound session", LIMIT, |cx| ready_session(&shell, cx));
    assert_ne!(second, first, "a new page binds its own session");
    cx.wait_until_real("the mode selector", LIMIT, |cx| {
        cx.drawn("mode-selector-trigger")
    });
    cx.click("mode-selector-trigger");
    cx.wait_until_real("the menu without Auto", LIMIT, |cx| {
        cx.drawn("mode-selector-option-default") && cx.hidden("mode-selector-option-auto")
    });
    // It stays gone (the setting's read has landed, not just not yet).
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert!(cx.drawn("mode-selector-option-default"));
    assert!(cx.hidden("mode-selector-option-auto"));
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.326-permissions-save-error ------------------------------

/// `MESSAGE` (cc-parity-2.1.326-permissions-save-error.spec.ts:25-26).
const SAVE_ERROR: &str = "Not saved: couldn't write /Users/me/project/.claude/settings.json \u{2014} permission denied (EACCES).";

#[test]
fn cc_parity_2_1_326_permissions_save_error() {
    own_process(
        "cc_parity_2_1_326_permissions_save_error",
        permissions_save_error_flow,
    );
}

fn permissions_save_error_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "a rule that couldn't be written is rolled back and the banner
    // names the file" (:29-79)
    let t = permissions_routes(&w);
    // :30-49
    let gets = Arc::new(AtomicUsize::new(0));
    let fail_next = Arc::new(AtomicBool::new(true));
    let (seen, failing) = (gets.clone(), fail_next.clone());
    t.route("**/api/settings/permissions**", move |r| {
        let empty = json!({"allow": [], "ask": [], "deny": []});
        match r.method.as_str() {
            "GET" => {
                seen.fetch_add(1, Ordering::SeqCst);
                Some(Reply::json(
                    json!({
                        "user": empty,
                        "project": {"allow": ["Bash(npm test)"], "ask": [], "deny": []},
                        "local": empty,
                    })
                    .to_string(),
                ))
            }
            "POST" if failing.swap(false, Ordering::SeqCst) => Some(Reply {
                status: 500,
                headers: vec![("content-type", "application/json".into())],
                body: json!({"error": SAVE_ERROR}).to_string(),
            }),
            "POST" => Some(Reply::json(r#"{"ok":true}"#)),
            _ => None,
        }
    });
    // :50-55
    no_sessions_route(&t);
    // :56-57
    let (shell, cx) = permissions_page(&mut app, &w, &t, "store-1.json");
    cx.wait_until_real("the project's rule", LIMIT, |cx| {
        let p = permissions(&shell, cx)?;
        (p.list(RuleKind::Allow) == &["Bash(npm test)"] && cx.drawn("permission-rule-allow-0"))
            .then_some(())
    });
    // :59-61: the first "add rule" field is the Allow column's.
    fill_field(cx, "permission-rule-input-allow", "Bash(git status)");
    cx.press("enter");
    // :63-65
    let banner = cx.wait_until_real("the save-error banner", LIMIT, |cx| {
        let p = permissions(&shell, cx)?;
        p.save_error.filter(|_| cx.drawn("permissions-save-error"))
    });
    assert_eq!(banner, SAVE_ERROR);
    // :68-71: the refetch rolled the optimistic rule back, and the banner
    // outlived it.
    let all_rules = |p: &PermissionsPage| -> Vec<String> {
        RuleKind::ALL
            .into_iter()
            .flat_map(|k| p.list(k).clone())
            .collect()
    };
    cx.wait_until_real("the rollback read", LIMIT, |cx| {
        let p = permissions(&shell, cx)?;
        (gets.load(Ordering::SeqCst) > 1 && !p.loading && all_rules(&p) == ["Bash(npm test)"])
            .then_some(())
    });
    assert!(cx.hidden("permission-rule-allow-1"));
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert!(cx.drawn("permissions-save-error"));
    let p = permissions(&shell, cx).expect("the page");
    assert_eq!(p.save_error.as_deref(), Some(SAVE_ERROR));
    // :76-78: the next save that lands clears it.
    fill_field(cx, "permission-rule-input-allow", "Bash(git status)");
    cx.press("enter");
    cx.wait_until_real("the banner to clear", LIMIT, |cx| {
        let p = permissions(&shell, cx)?;
        (p.save_error.is_none() && cx.hidden("permissions-save-error")).then_some(())
    });
    assert!(!fail_next.load(Ordering::SeqCst));
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.246-auto-mode-tab ---------------------------------------

#[test]
fn cc_parity_2_1_246_auto_mode_tab() {
    own_process("cc_parity_2_1_246_auto_mode_tab", auto_mode_tab_flow);
}

fn auto_mode_tab_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // `beforeEach` (:35-84)
    let t = permissions_routes(&w);
    empty_rules_route(&t, json!({"allow": [], "ask": [], "deny": []}));
    let last = auto_mode_route(
        &t,
        json!({
            "environment": ["$defaults", "Source control: github.example.com/acme-corp"],
            "allow": ["$defaults"],
            "soft_deny": [],
            "hard_deny": [],
        }),
    );
    no_sessions_route(&t);
    let (shell, cx) = permissions_page(&mut app, &w, &t, "store-1.json");

    // ── "appears only in Account scope, loads the classifier config, and
    // saves edits" (:86-133)
    // 1. Workspace scope, the page's default: no Auto mode tab (:90).
    let p = loaded_permissions(&shell, cx);
    assert_eq!(p.ia_scope, IaScope::Workspace);
    assert!(cx.hidden("permissions-tab-auto-mode"));
    // 2. Account scope: the tab strip shows (:99-104).
    let auto = open_auto_mode_tab(&shell, cx);
    // 3. The loaded config, in the Environment section (:107-110).
    assert!(cx.drawn("auto-mode-environment"));
    assert_eq!(
        auto.section(Section::Environment).draft,
        "Source control: github.example.com/acme-corp"
    );
    assert!(cx.drawn("auto-mode-environment-keep-defaults"));
    assert!(auto.keep_defaults(Section::Environment));
    // 4. Editing the Allow section and leaving it saves the patch
    // (:113-120).
    assert!(cx.drawn("auto-mode-allow-keep-defaults"));
    assert!(auto.keep_defaults(Section::Allow));
    fill_field(
        cx,
        "auto-mode-allow",
        "Deploying to the staging namespace is allowed",
    );
    click_at(cx, "auto-mode-soft-deny");
    wait_patch(
        cx,
        &last,
        json!({"allow": ["$defaults", "Deploying to the staging namespace is allowed"]}),
    );
    // 5. "Keep built-in rules" adds and drops the `$defaults` sentinel
    // (:123-126). With no rule listed the built-in ones apply, so the box
    // starts checked (GF219).
    let auto = auto_mode(&shell, cx, "the saved Allow list", |a| !a.loading);
    assert!(auto.keep_defaults(Section::SoftDeny));
    click_at(cx, "auto-mode-soft-deny-keep-defaults");
    auto_mode(&shell, cx, "the box, unchecked", |a| {
        !a.keep_defaults(Section::SoftDeny)
    });
    click_at(cx, "auto-mode-soft-deny-keep-defaults");
    wait_patch(cx, &last, json!({"soft_deny": ["$defaults"]}));
    auto_mode(&shell, cx, "the box, checked", |a| {
        a.keep_defaults(Section::SoftDeny)
    });
    click_at(cx, "auto-mode-soft-deny-keep-defaults");
    wait_patch(cx, &last, json!({"soft_deny": []}));
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.319-deny-instead-of-prompting ---------------------------

#[test]
fn cc_parity_2_1_319_deny_instead_of_prompting() {
    own_process(
        "cc_parity_2_1_319_deny_instead_of_prompting",
        deny_instead_of_prompting_flow,
    );
}

fn deny_instead_of_prompting_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "Account scope offers 'Deny instead of prompting'; Workspace scope
    // doesn't" (:28-73)
    let t = permissions_routes(&w);
    // :20-26, :29-43
    let posts: Posted = Posted::default();
    let log = posts.clone();
    t.route("**/api/settings/permissions**", move |r| {
        let empty = json!({
            "allow": [], "ask": [], "deny": [],
            "blockReadsOutsideWorkingDirectories": false,
            "blockWritesOutsideWorkingDirectories": false,
        });
        match r.method.as_str() {
            "GET" => Some(Reply::json(
                json!({"user": empty, "project": empty, "local": empty}).to_string(),
            )),
            "POST" => {
                let body = serde_json::from_str(r.body.as_deref().unwrap_or("null"));
                log.lock().unwrap().push(body.unwrap_or(Value::Null));
                Some(Reply::json(r#"{"ok":true}"#))
            }
            _ => None,
        }
    });
    // :44-49
    no_sessions_route(&t);
    // :50
    let (shell, cx) = permissions_page(&mut app, &w, &t, "store-1.json");
    // :53-54: the Workspace side has the working-directory flags only.
    loaded_permissions(&shell, cx);
    cx.wait_until_real("the block-writes flag", LIMIT, |cx| {
        cx.drawn("block-writes-outside-working-dirs")
    });
    assert!(cx.hidden("deny-instead-of-prompting"));
    // :56-59: `getByRole("radio", { name: "Account" }).click()`.
    cx.click_role(Role::RadioButton, "Account");
    let p = cx.wait_until_real("the Account side's flag", LIMIT, |cx| {
        let p = permissions(&shell, cx)?;
        (cx.drawn("deny-instead-of-prompting") && !p.loading).then_some(p)
    });
    let flag = Flag::DenyInsteadOfPrompting;
    assert_eq!(flag.id(), "deny-instead-of-prompting");
    assert!(p.flags().contains(&flag));
    assert!(!p.flag(flag), "not checked");
    // :60-62: its label (the title and the note the row draws).
    let label = format!("{} {}", flag.title(), flag.note());
    assert!(label.contains("Deny instead of prompting"), "{label}");
    assert!(label.contains("~/.claude/settings.json"), "{label}");
    // :64-66
    cx.click("deny-instead-of-prompting");
    cx.wait_until_real("the box, checked", LIMIT, |cx| {
        permissions(&shell, cx).is_some_and(|p| p.flag(flag))
    });
    let last = cx.wait_until_real("the save", LIMIT, |_| posted(&posts).last().cloned());
    // The Account scope's save sends no `cwd` (`permissionsBody`, CC
    // 2.1.354; main's spec expects `{ scope: "user", patch }`).
    assert_eq!(
        last,
        json!({"scope": "user", "patch": {"denyInsteadOfPrompting": true}})
    );
    // :71-72: `uncheck()` clicks a checked box.
    let p = cx.wait_until_real("the save to settle", LIMIT, |cx| {
        permissions(&shell, cx).filter(|p| !p.loading)
    });
    assert!(p.flag(flag), "still checked");
    cx.click("deny-instead-of-prompting");
    cx.wait_until_real("the second save", LIMIT, |_| {
        (posted(&posts).len() >= 2).then_some(())
    });
    assert_eq!(
        posted(&posts).last(),
        Some(&json!({"scope": "user", "patch": {"denyInsteadOfPrompting": false}}))
    );
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.193-recent-denials --------------------------------------

const DENIALS_SID: &str = "cc193-dddd-eeee-ffff-recent-denials";

/// The spec's `beforeEach` (cc-parity-2.1.193-recent-denials.spec.ts
/// :24-74), on a new page.
fn recent_denials_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let t = permissions_routes(w);
    // :27-41: the session list holds a session in the active workspace's
    // root (`process.cwd()` in the spec); the denials sub-route falls
    // through.
    let cwd = w.workspaces[0].root_path.clone();
    t.route("**/api/sessions**", move |r| {
        if r.url.contains("/denials") || r.method != "GET" {
            return None;
        }
        Some(Reply::json(
            json!([{"id": DENIALS_SID, "cwd": cwd, "model": null, "title": null, "status": "idle"}])
                .to_string(),
        ))
    });
    // :44-61
    t.route(
        &format!("**/api/sessions/{DENIALS_SID}/denials"),
        |r| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64;
            (r.method == "GET").then(|| {
                Reply::json(
                    json!({"denials": [{"toolName": "Bash", "reasonType": "auto_deny", "at": now - 5_000}]})
                        .to_string(),
                )
            })
        },
    );
    // :64-70
    t.route("**/api/sessions/all**", |_| {
        Some(Reply::json(r#"{"sessions":[]}"#))
    });
    // :73
    permissions_page(app, w, &t, store)
}

#[test]
fn cc_parity_2_1_193_recent_denials() {
    own_process("cc_parity_2_1_193_recent_denials", recent_denials_flow);
}

fn recent_denials_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "Recent Denials section appears and shows the seeded denial"
    // (:76-87)
    let (shell, cx) = recent_denials_page(&mut app, &w, "store-1.json");
    // :78-80: the section (its "Recent Denials" heading is the view's own
    // literal).
    cx.wait_until_real("the Recent Denials section", LIMIT, |cx| {
        cx.drawn("recent-denials-section")
    });
    // :83-86: the first entry names the tool and the reason.
    let p = cx.wait_until_real("the seeded denial", LIMIT, |cx| {
        let p = permissions(&shell, cx)?;
        (cx.drawn("recent-denial-entry") && !p.denials.is_empty()).then_some(p)
    });
    assert_eq!(p.session_id.as_deref(), Some(DENIALS_SID));
    let first = p.denials_newest_first()[0].clone();
    assert_eq!(first.tool_name, "Bash");
    assert_eq!(first.reason_type, "auto_deny");
    assert_eq!(cx.count("recent-denial-entry"), 1);
    close(cx);

    // ── "screenshot — Recent Denials section on /permissions (CC
    // 2.1.193)" (:89-97): the section shows on a fresh page; the
    // screenshot isn't taken.
    let (_shell, cx) = recent_denials_page(&mut app, &w, "store-2.json");
    cx.wait_until_real("the Recent Denials section", LIMIT, |cx| {
        cx.drawn("recent-denials-section")
    });
    close(cx);
    w.shutdown();
}

// ---- sdk-update-0.3.312-auto-mode-settings ---------------------------------

#[test]
fn sdk_update_0_3_312_auto_mode_settings() {
    own_process(
        "sdk_update_0_3_312_auto_mode_settings",
        auto_mode_settings_flow,
    );
}

fn auto_mode_settings_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "renders the toggle, reflects loaded state, and saves a boolean
    // patch" (:24-88)
    let t = permissions_routes(&w);
    // :28-63
    empty_rules_route(&t, json!({"allow": [], "ask": [], "deny": []}));
    let last = auto_mode_route(&t, json!({"allow": ["$defaults"]}));
    no_sessions_route(&t);
    // :65-71
    let (shell, cx) = permissions_page(&mut app, &w, &t, "store-1.json");
    loaded_permissions(&shell, cx);
    let auto = open_auto_mode_tab(&shell, cx);
    // :73-75
    assert!(cx.drawn("auto-mode-classify-all-shell"));
    assert!(!classify_all_shell(&auto.config), "not checked");
    // :77-79
    click_at(cx, "auto-mode-classify-all-shell");
    wait_patch(cx, &last, json!({"classifyAllShell": true}));
    let auto = auto_mode(&shell, cx, "the box, checked", |a| {
        classify_all_shell(&a.config)
    });
    // :81: a saved boolean is non-default config, so Reset is enabled.
    assert!(cx.drawn("auto-mode-reset"));
    assert!(auto.has_config());
    close(cx);

    // ── "skipAutoPermissionPrompt and useAutoModeDuringPlan render and
    // round-trip" (:114-144)
    // `beforeEach` (:106-109): the world's workspace; its new HOME has
    // neither key to clear.
    let user = user_settings(&w);
    assert_eq!(user.get("skipAutoPermissionPrompt"), None);
    assert_eq!(user.get("useAutoModeDuringPlan"), None);
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = page(&mut app, &w, data, "store-2.json");
    // :117-118
    let screen = goto_settings(&shell, cx, &w);
    search_settings(&screen, cx, "auto");
    // :120-125: both rows show, on "Default" (the key absent).
    cx.wait_until_real("the two catalog rows", LIMIT, |cx| {
        cx.drawn("catalog-field-skipAutoPermissionPrompt")
            && cx.drawn("catalog-field-useAutoModeDuringPlan")
    });
    let draft = user_draft(&screen, cx);
    assert_eq!(draft.get("skipAutoPermissionPrompt"), None);
    assert_eq!(draft.get("useAutoModeDuringPlan"), None);
    // :127-128: "Default", "On (true)", "Off (false)".
    select_catalog(cx, "skipAutoPermissionPrompt", 1);
    select_catalog(cx, "useAutoModeDuringPlan", 2);
    let draft = user_draft(&screen, cx);
    assert_eq!(draft["skipAutoPermissionPrompt"], json!(true));
    assert_eq!(draft["useAutoModeDuringPlan"], json!(false));
    // :137-143
    save_settings(&screen, cx);
    cx.wait_until_real("the saved settings", LIMIT, |_| {
        let s = user_settings(&w);
        (
            s["skipAutoPermissionPrompt"].clone(),
            s["useAutoModeDuringPlan"].clone(),
        ) == (json!(true), json!(false))
    });
    let file = user_settings_file();
    assert_eq!(file["skipAutoPermissionPrompt"], json!(true));
    assert_eq!(file["useAutoModeDuringPlan"], json!(false));
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.327-settings (Auto mode) --------------------------------

/// The spec's third test, "Auto mode save failure stays on screen"; its
/// two /settings tests are `flow_settings.rs::cc_parity_2_1_327_settings`.
#[test]
fn cc_parity_2_1_327_auto_mode_save_error() {
    own_process(
        "cc_parity_2_1_327_auto_mode_save_error",
        auto_mode_save_error_flow,
    );
}

/// The Auto mode tab's save error as drawn: the strip's Alert node
/// (`auto-mode-save-error`) and its value, `None` while it isn't drawn.
fn auto_mode_strip(cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("auto-mode-save-error") {
        return None;
    }
    let node = cx.update(|window, _| probe::find(window, "auto-mode-save-error"))?;
    assert_eq!(node.role(), Some(claudius_a11y::Role::Alert));
    node.value().map(str::to_owned)
}

fn auto_mode_save_error_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    probe::enable();

    // ── "the error names the file and survives the rollback refetch"
    // (cc-parity-2.1.327-settings.spec.ts:140-204)
    // :141
    let message = "Not saved: couldn't write /Users/me/.claude/settings.json \u{2014} permission denied (EACCES).";
    let t = permissions_routes(&w);
    // :144-152
    empty_rules_route(&t, json!({"allow": [], "ask": [], "deny": []}));
    // :153-171
    let gets = Arc::new(AtomicUsize::new(0));
    let fail_next = Arc::new(AtomicBool::new(true));
    let (seen, failing) = (gets.clone(), fail_next.clone());
    t.route("**/api/settings/auto-mode**", move |r| {
        match r.method.as_str() {
            "GET" => {
                seen.fetch_add(1, Ordering::SeqCst);
                Some(Reply::json(r#"{"autoMode":{}}"#))
            }
            "POST" if failing.swap(false, Ordering::SeqCst) => Some(Reply {
                status: 500,
                headers: vec![("content-type", "application/json".into())],
                body: json!({"error": message}).to_string(),
            }),
            "POST" => Some(Reply::json(
                json!({"ok": true, "autoMode": {"classifyAllShell": true}}).to_string(),
            )),
            _ => None,
        }
    });
    // :172-177
    no_sessions_route(&t);
    // :179-185
    let (shell, cx) = permissions_page(&mut app, &w, &t, "store-1.json");
    loaded_permissions(&shell, cx);
    let auto = open_auto_mode_tab(&shell, cx);
    // :187-188
    assert!(cx.drawn("auto-mode-classify-all-shell"));
    assert!(!classify_all_shell(&auto.config), "not checked");
    // :189-190
    let gets_before = gets.load(Ordering::SeqCst);
    click_at(cx, "auto-mode-classify-all-shell");
    // :192-193: the strip says the route's message.
    let shown = cx.wait_until_real("the auto-mode save error", LIMIT, auto_mode_strip);
    assert_eq!(shown, message);
    // :194-198: rolled back by the refetch, and the message outlived it.
    cx.wait_until_real("the rollback read", LIMIT, |_| {
        gets.load(Ordering::SeqCst) > gets_before
    });
    let auto = auto_mode(&shell, cx, "the rolled-back config", |a| !a.loading);
    assert!(!classify_all_shell(&auto.config), "rolled back");
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert_eq!(auto_mode_strip(cx).as_deref(), Some(message));
    let p = permissions(&shell, cx).expect("the page");
    assert_eq!(p.auto_mode_save_error.as_deref(), Some(message));
    // :201-203: the next save that lands clears it.
    click_at(cx, "auto-mode-classify-all-shell");
    cx.wait_until_real("the strip to clear", LIMIT, |cx| {
        let p = permissions(&shell, cx)?;
        (p.auto_mode_save_error.is_none() && cx.hidden("auto-mode-save-error")).then_some(())
    });
    assert!(!fail_next.load(Ordering::SeqCst));
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.352-mcp-param-rules -------------------------------------

/// `RULE` (cc-parity-2.1.352-mcp-param-rules.spec.ts:25).
const MCP_PARAM_RULE: &str = "mcp__github__create_pull_request(repo:acme*)";

#[test]
fn cc_parity_2_1_352_mcp_param_rules() {
    own_process("cc_parity_2_1_352_mcp_param_rules", mcp_param_rules_flow);
}

/// `getByTestId("permission-rule-refused")`: each column's refusal as
/// drawn, its Alert node's value (`None` for a column with none).
fn refusals(cx: &mut VisualTestContext) -> Vec<(RuleKind, Option<String>)> {
    RuleKind::ALL
        .into_iter()
        .map(|k| {
            let id = format!("permission-rule-refused-{}", k.as_str());
            if !cx.drawn(&id) {
                return (k, None);
            }
            let node = cx
                .update(|window, _| probe::find(window, &id))
                .unwrap_or_else(|| panic!("{id} has no node"));
            assert_eq!(node.role(), Some(claudius_a11y::Role::Alert));
            (k, Some(node.value().unwrap_or_default().to_owned()))
        })
        .collect()
}

fn mcp_param_rules_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    probe::enable();

    // ── "/permissions adds a deny rule on one MCP tool's parameter" (:27-83)
    let t = permissions_routes(&w);
    // :28-48
    let posts = Posted::default();
    let log = posts.clone();
    t.route("**/api/settings/permissions**", move |r| {
        let empty = json!({"allow": [], "ask": [], "deny": []});
        match r.method.as_str() {
            "GET" => Some(Reply::json(
                json!({
                    "user": empty,
                    "project": {"allow": [], "ask": ["mcp__linear__create_issue(team:ENG)"], "deny": []},
                    "local": empty,
                })
                .to_string(),
            )),
            "POST" => {
                let body = serde_json::from_str(r.body.as_deref().unwrap_or("null"));
                log.lock().unwrap().push(body.unwrap_or(Value::Null));
                Some(Reply::json(r#"{"ok":true}"#))
            }
            _ => None,
        }
    });
    // :49-54
    no_sessions_route(&t);
    // :56
    let (shell, cx) = permissions_page(&mut app, &w, &t, "store-1.json");
    // :58-60: the ask rule in the file shows, and isn't flagged skipped.
    cx.wait_until_real("the project's ask rule", LIMIT, |cx| {
        let p = permissions(&shell, cx)?;
        (p.list(RuleKind::Ask) == &["mcp__linear__create_issue(team:ENG)"]
            && cx.drawn("permission-rule-ask-0"))
        .then_some(())
    });
    assert!(cx.hidden("permission-rule-skipped-icon-ask-0"));
    for k in RuleKind::ALL {
        assert!(cx.hidden(&format!("permission-rule-skipped-icon-{}-0", k.as_str())));
    }
    // :62-69: an allow rule with parentheses is still refused, with the
    // reason, and nothing is posted.
    fill_field(cx, "permission-rule-input-allow", MCP_PARAM_RULE);
    cx.press("enter");
    let refused = cx.wait_until_real("the allow refusal", LIMIT, |cx| {
        refusals(cx)
            .into_iter()
            .find_map(|(k, r)| (k == RuleKind::Allow).then_some(r).flatten())
    });
    assert!(
        refused.contains("Parentheses in an MCP rule work only in deny and ask rules on one tool"),
        "{refused}"
    );
    assert_eq!(
        cx.field_value("permission-rule-input-allow").as_deref(),
        Some(MCP_PARAM_RULE),
        "the refused draft is kept"
    );
    assert!(posted(&posts).is_empty());
    // :70
    fill_field(cx, "permission-rule-input-allow", "");
    // :72-75: the third box is Deny; the rule is fine there.
    fill_field(cx, "permission-rule-input-deny", MCP_PARAM_RULE);
    assert!(
        refusals(cx).iter().all(|(_, r)| r.is_none()),
        "{:?}",
        refusals(cx)
    );
    // :76-79
    cx.press("enter");
    cx.wait_until_real("the POST", LIMIT, |_| posted(&posts).len() == 1);
    let body = posted(&posts).remove(0);
    assert_eq!(body["scope"], json!("project"), "{body}");
    assert_eq!(body["ruleDelta"]["kind"], json!("deny"), "{body}");
    assert_eq!(body["ruleDelta"]["add"], json!([MCP_PARAM_RULE]), "{body}");
    cx.wait_until_real("the deny box to clear", LIMIT, |cx| {
        cx.field_value("permission-rule-input-deny").as_deref() == Some("")
    });
    std::thread::sleep(Duration::from_millis(200));
    cx.settle();
    assert_eq!(posted(&posts).len(), 1);
    close(cx);
    w.shutdown();
}
