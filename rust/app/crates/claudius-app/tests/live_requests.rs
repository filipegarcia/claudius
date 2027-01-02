//! What a running session asks and is told, in a headless GPUI window over
//! the engine in this process (a temporary HOME, the fake CLI), where the
//! other tests inject the events (GF468):
//! - a question, a plan and an MCP server's form: answered, refused, and
//!   withdrawn by the CLI, which reads each answer;
//! - a background shell ended with `TaskStop`;
//! - another default account, and the move to the next one on a usage limit;
//! - another process that takes the session, and "Take over".
//!
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::state::ChatState;
use claudius_core::accounts::{AccountsStore, NewAccount};
use claudius_core::session_locks::{self as locks, LockIdentity, SessionLock};
use claudius_gpui_theme::ThemeName;
use claudius_transport::Request;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::{World, open_gate, world_env};

const LIMIT: Duration = Duration::from_secs(30);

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

struct Ui<'a> {
    w: World,
    ws: String,
    sid: String,
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
}

impl Ui<'_> {
    /// Settles until `f` answers, the engine working on its own threads.
    fn wait<T>(&mut self, what: &str, mut f: impl FnMut(&mut Self) -> Option<T>) -> T {
        let t0 = Instant::now();
        loop {
            settle(self.cx);
            if let Some(v) = f(self) {
                return v;
            }
            assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn state<T>(&mut self, f: impl FnOnce(&ChatState) -> T) -> Option<T> {
        let chat = self.cx.read(|cx| shell_chat(self.shell.read(cx)))?;
        Some(f(&chat))
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn until_drawn(&mut self, selector: &'static str) {
        self.wait(selector, |ui| ui.drawn(selector).then_some(()));
    }

    fn until_gone(&mut self, selector: &'static str) {
        self.wait(&format!("{selector} gone"), |ui| {
            (!ui.drawn(selector)).then_some(())
        });
    }

    /// A click, once a card that just came up takes one.
    fn click(&mut self, selector: &'static str) {
        self.cx.executor().advance_clock(Duration::from_secs(1));
        settle(self.cx);
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        settle(self.cx);
    }

    fn send(&self, text: &str) {
        self.w.input(&self.ws, &self.sid, text);
    }

    fn idle(&mut self) {
        self.wait("the turn's end", |ui| {
            ui.state(|s| !s.pending)?.then_some(())
        });
    }

    /// The CLI's `n`th answer so far, once it has read it, those to the
    /// requests it took back (`.._back`) left out: each is refused too.
    fn answer(&mut self, n: usize) -> Value {
        self.wait(&format!("answer {n}"), |ui| {
            ui.w.stdin_log()
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(|m| m["type"] == "control_response")
                .filter(|m| {
                    let id = m["response"]["request_id"].as_str();
                    !id.is_some_and(|id| id.ends_with("_back"))
                })
                .nth(n)
                .map(|m| m["response"]["response"].clone())
        })
    }

    /// `PATCH /api/accounts`, as the accounts page sends it.
    fn patch_accounts(&self, body: &Value) {
        let t = self.w.data.page(&self.ws);
        let req = Request::new("PATCH", "/api/accounts").json(body.to_string());
        let res = self
            .w
            .backend
            .handle()
            .block_on(async move { t.fetch(req).await })
            .unwrap();
        assert_eq!(res.status, 200, "{}", res.text());
    }
}

fn shell_chat(s: &Shell) -> Option<Arc<ChatState>> {
    Some(s.live_chat()?.state())
}

/// A turn of `steps`.
fn script(steps: Vec<Value>) -> String {
    format!("script:{}", json!({ "steps": steps, "result": "done" }))
}

/// A turn whose request `id` the CLI takes back once `gate` opens.
fn withdrawn(id: &str, mut request: Value, gate: &std::path::Path) -> String {
    request["$id"] = json!(id);
    script(vec![
        request,
        json!({ "$wait_file": gate }),
        json!({"type": "control_cancel_request", "request_id": id}),
        json!({"$text": "Never mind."}),
    ])
}

fn form() -> Value {
    json!({"subtype": "elicitation", "mcp_server_name": "tracker", "message": "Which project?",
        "mode": "form", "requested_schema": {"type": "object",
            "properties": {"project": {"type": "string", "title": "Project"}}}})
}

fn assistant(id: &str, content: Value) -> Value {
    json!({"type": "assistant", "parent_tool_use_id": null,
        "message": {"id": id, "type": "message", "role": "assistant", "model": "fake-model",
            "content": content}})
}

fn tool_result(id: &str, content: &str, result: Value) -> Value {
    json!({"type": "user", "parent_tool_use_id": null, "tool_use_result": result,
        "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": id, "content": content, "is_error": false}]}})
}

fn account(label: &str) -> NewAccount {
    NewAccount {
        label: Some(json!(label)),
        kind: Some(json!("api-key")),
        secret: Some(json!(format!("key-of-{label}"))),
        ..Default::default()
    }
}

/// Answers from the cards reach the CLI, and its withdrawals the cards.
fn cards(ui: &mut Ui<'_>) {
    // ── the question
    ui.send("ask: which one");
    ui.until_drawn("ask-option-1");
    ui.click("ask-option-1");
    if ui.drawn("ask-submit") {
        ui.click("ask-submit");
    }
    let a = ui.answer(0);
    assert_eq!(a["behavior"], "allow");
    assert_eq!(a["updatedInput"]["answers"], json!({"Pick?": "B"}));
    ui.until_gone("ask-option-1");
    ui.idle();

    ui.send("ask: again");
    ui.until_drawn("ask-cancel");
    ui.click("ask-cancel");
    assert_eq!(ui.answer(1)["behavior"], "deny");
    ui.until_gone("ask-option-1");
    ui.idle();

    let gate = ui.w.root.path().join("gate-ask");
    let ask = json!({"$send": {"subtype": "can_use_tool", "tool_name": "AskUserQuestion",
        "tool_use_id": "toolu_back", "input": {"questions": [{"question": "Still?", "header": "H",
            "multiSelect": false, "options": [{"label": "A", "description": "a"},
                {"label": "B", "description": "b"}]}]}}});
    ui.send(&withdrawn("ask_back", ask, &gate));
    ui.until_drawn("ask-option-1");
    open_gate(&gate);
    ui.until_gone("ask-option-1");
    ui.idle();

    // ── the plan
    ui.send("plan: it");
    ui.until_drawn("plan-overlay-accept");
    ui.click("plan-overlay-accept");
    let a = ui.answer(2);
    assert_eq!(a["behavior"], "allow");
    assert_eq!(a["updatedInput"]["plan"], "1. do it");
    ui.until_gone("plan-overlay");
    ui.idle();

    ui.send("plan: another");
    ui.until_drawn("plan-overlay-reject");
    ui.click("plan-overlay-reject");
    assert_eq!(ui.answer(3)["behavior"], "deny");
    ui.until_gone("plan-overlay");
    ui.idle();

    let gate = ui.w.root.path().join("gate-plan");
    let plan = json!({"$send": {"subtype": "can_use_tool", "tool_name": "ExitPlanMode",
        "tool_use_id": "toolu_plan", "input": {"plan": "1. wait"}}});
    ui.send(&withdrawn("plan_back", plan, &gate));
    ui.until_drawn("plan-overlay");
    open_gate(&gate);
    ui.until_gone("plan-overlay");
    ui.idle();

    // ── the MCP server's form
    for (button, action) in [
        ("mcp-elicitation-submit", "accept"),
        ("mcp-elicitation-decline", "decline"),
    ] {
        let n = if action == "accept" { 4 } else { 5 };
        ui.send(&script(vec![json!({ "$control": form() })]));
        ui.until_drawn(button);
        ui.click(button);
        assert_eq!(ui.answer(n)["action"], action);
        ui.until_gone("mcp-elicitation-modal");
        ui.idle();
    }
    let gate = ui.w.root.path().join("gate-form");
    ui.send(&withdrawn("form_back", json!({ "$send": form() }), &gate));
    ui.until_drawn("mcp-elicitation-modal");
    open_gate(&gate);
    ui.until_gone("mcp-elicitation-modal");
    ui.idle();
}

/// The launch and the stop as Claude Code 2.1.358 writes them. The shell
/// keeps its row, as in the web app (GF466).
fn background_shell(ui: &mut Ui<'_>) {
    ui.send(&script(vec![
        assistant(
            "msg_bg",
            json!([{"type": "tool_use", "id": "toolu_bg", "name": "Bash",
                "input": {"command": "npm run dev", "run_in_background": true}}]),
        ),
        json!({"type": "system", "subtype": "task_started", "task_id": "b1", "tool_use_id": "toolu_bg",
            "description": "npm run dev", "task_type": "local_bash"}),
        tool_result(
            "toolu_bg",
            "Command running in background with ID: b1. Output is being written to: /tmp/b1.output",
            json!({"stdout": "", "stderr": "", "interrupted": false, "backgroundTaskId": "b1"}),
        ),
        assistant(
            "msg_stop",
            json!([{"type": "tool_use", "id": "toolu_stop", "name": "TaskStop",
                "input": {"task_id": "b1"}}]),
        ),
        tool_result(
            "toolu_stop",
            "Successfully stopped task: b1",
            json!({"message": "Successfully stopped task: b1", "task_id": "b1", "task_type": "local_bash"}),
        ),
        json!({"type": "system", "subtype": "task_notification", "task_id": "b1",
            "tool_use_id": "toolu_bg", "status": "stopped", "summary": "npm run dev"}),
    ]));
    ui.wait("the stopped shell", |ui| {
        ui.state(|s| {
            let task = s.tasks.values().find(|t| t.task_id == "b1")?;
            (task.status == "stopped" && !s.pending).then_some(())
        })?
    });
    let (shells, open) = ui
        .state(|s| {
            let open = s.tool_history.iter().filter(|t| t.ended_at.is_none());
            (s.background_bashes.len(), open.count())
        })
        .unwrap();
    assert_eq!((shells, open), (1, 0));
}

/// The session keeps its account; the status line says when it isn't the
/// default one any more. Before the first change it names none: the `ready` a
/// new subscriber gets has no `account`, as in the TS.
fn accounts(ui: &mut Ui<'_>, store: &AccountsStore, first: &str, second: &str) {
    ui.patch_accounts(&json!({ "activeProfileId": second }));
    ui.until_drawn("status-line-account-drift");
    let drift = ui.state(|s| s.account.clone()).unwrap();
    let drift = serde_json::to_value(drift).unwrap();
    assert_eq!(drift["label"], "Work");
    assert_eq!(drift["driftFromActive"]["label"], "Home");
    ui.patch_accounts(&json!({ "activeProfileId": first }));
    ui.until_drawn("status-line-account");

    // A usage limit, with the move to the next account on.
    ui.patch_accounts(&json!({ "autoRotateOnRateLimit": true }));
    let mut limit = assistant(
        "msg_limit",
        json!([{"type": "text", "text": "You've hit your limit \u{b7} resets 5pm"}]),
    );
    limit["error"] = json!("rate_limit");
    ui.send(&script(vec![limit]));
    ui.wait("the next account", |_| {
        let active = store.get_active_profile().ok()??;
        (active.id() == second).then_some(())
    });
    ui.idle();
    // The next chat starts on it; this one goes on with its own.
    ui.send("still here");
    ui.idle();
    let kept = ui.state(|s| s.account.clone()).unwrap();
    assert_eq!(serde_json::to_value(kept).unwrap()["label"], "Work");
}

/// Another Claudius takes the session: the chat is for reading until "Take
/// over", which starts it here again.
fn takeover(ui: &mut Ui<'_>) {
    let cwd = ui.w.workspaces[0].root_path.clone();
    let line = json!({"type": "user", "cwd": cwd, "sessionId": ui.sid, "uuid": "u-1",
        "timestamp": "2026-12-26T10:00:00.000Z", "message": {"role": "user", "content": "hi"}});
    for root in ["config", "home/.claude"] {
        let root = ui.w.root.path().join(root).join("projects");
        let dir = root.join(claudius_core::paths::encode_project_dir(&cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{}.jsonl", ui.sid));
        std::fs::write(file, format!("{line}\n")).unwrap();
    }
    // The other one: any process that lives.
    let mut other = std::process::Command::new("sleep")
        .arg("600")
        .spawn()
        .unwrap();
    let pid = i64::from(other.id());
    let lock = SessionLock {
        who: LockIdentity {
            pid,
            pid_started_at: locks::pid_start_time(pid),
            host: locks::self_identity().host,
        },
        taken_at: 1_800_000_000_000.,
        cli: None,
    };
    let file = std::path::Path::new(&locks::session_locks_dir()).join(format!("{}.json", ui.sid));
    assert!(file.is_file(), "{file:?}");
    std::fs::write(&file, locks::lock_text(&lock)).unwrap();

    ui.until_drawn("tab-claim-banner");
    let owner = ui.state(|s| s.owned_elsewhere.clone()).unwrap().unwrap();
    assert_eq!(owner["pid"], pid);
    ui.click("tab-claim-take-over");
    ui.until_gone("tab-claim-banner");
    ui.wait("the session here", |ui| {
        let sid = ui.sid.clone();
        ui.state(|s| s.ready && s.resting_id.is_none() && s.session_id.as_deref() == Some(&sid))?
            .then_some(())
    });
    let now = locks::read_session_lock(&ui.sid).expect("a lock");
    assert_eq!(now.who.pid, i64::from(std::process::id()));
    ui.send("back again");
    ui.wait("the reply", |ui| {
        ui.w.stdin_log().contains("back again").then_some(())
    });
    ui.idle();
    other.kill().unwrap();
    other.wait().unwrap();
}

#[test]
fn a_session_s_requests_and_changes_reach_the_window() {
    let init = json!({"init": {"mcp_servers": [{"name": "tracker", "status": "connected"}]}});
    let w = world_env(
        test_bins::fake_claude(),
        &["Alpha"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", &init.to_string())],
    );
    let store = AccountsStore::from_env();
    let (_, first) = store.add_account(&account("Work")).unwrap();
    let (_, second) = store.add_account(&account("Home")).unwrap();
    store.set_active_account(first.id()).unwrap();
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let local = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), local, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1400.)));
    let ws = w.workspaces[0].id.clone();
    let mut ui = Ui {
        w,
        ws,
        sid: String::new(),
        shell,
        cx,
    };
    ui.sid = ui.wait("the session ready", |ui| {
        ui.state(|s| {
            (s.ready && !s.pending)
                .then(|| s.session_id.clone())
                .flatten()
        })?
    });
    cards(&mut ui);
    background_shell(&mut ui);
    accounts(&mut ui, &store, first.id(), second.id());
    takeover(&mut ui);
    ui.w.shutdown();
}
