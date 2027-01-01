//! The limits on subagents and web searches hold in every mode (GF819).
#![cfg(unix)]

#[path = "support/chat.rs"]
mod chat;

use chat::Chat;
use claudius_core::session::PermissionDecision;
use serde_json::{Value, json};

fn limit(c: &Chat, limits: Value) {
    let dir = claudius_core::paths::claudius_root().join("limits");
    std::fs::create_dir_all(&dir).unwrap();
    let name = claudius_core::paths::encode_project_dir(&c.cwd());
    let file = json!({"version": 1, "limits": limits, "audit": []});
    std::fs::write(dir.join(format!("{name}.json")), file.to_string()).unwrap();
}

/// The CLI runs the hook for the call `id`.
fn hook(tool: &str, id: &str) -> Value {
    json!({"$control": {"subtype": "hook_callback", "callback_id": "$HOOK:PreToolUse:1",
        "tool_use_id": id, "input": {"hook_event_name": "PreToolUse", "tool_name": tool,
            "tool_use_id": id, "tool_input": {}}}})
}

fn ask(tool: &str, id: &str) -> Value {
    json!({"$control": {"subtype": "can_use_tool", "tool_name": tool, "tool_use_id": id,
        "input": {"query": "x"}}})
}

/// What the host answered to each `hook` and `ask`.
fn answers(c: &Chat) -> Vec<Value> {
    let log = std::fs::read_to_string(c.root().join("read")).unwrap_or_default();
    log.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|v| v["type"] == "control_response")
        .map(|v| v["response"]["response"].clone())
        .collect()
}

fn denied(answer: &Value) -> bool {
    let hook = &answer["hookSpecificOutput"];
    hook["permissionDecision"] == "deny"
        && hook["permissionDecisionReason"]
            .as_str()
            .is_some_and(|r| r.contains("cap reached (2)"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_third_call_is_denied_without_asking() {
    for (tool, limits) in [
        ("Agent", json!({"maxSubagents": 2})),
        ("WebSearch", json!({"maxWebSearches": 2})),
    ] {
        let c = Chat::new();
        limit(&c, limits);
        // The same call seen twice counts once.
        let steps: Vec<Value> = ["a", "a", "b", "c"].map(|id| hook(tool, id)).into();
        let again = json!({"match": "again", "steps": [hook(tool, "d")]});
        c.cli(&json!({"turns": [{"match": "go", "steps": steps}, again]}));
        c.open().await;
        c.send("go").await;
        c.until("the turn", |c| answers(c).len() == 4 && c.is_idle())
            .await;
        let got: Vec<bool> = answers(&c).iter().map(denied).collect();
        assert_eq!(got, [false, false, false, true], "{tool}");
        // The same chat in a new process.
        c.mgr.restart_in_place(&c.id).await.unwrap();
        c.send("again").await;
        c.until("the turn", |c| answers(c).len() == 5 && c.is_idle())
            .await;
        assert!(denied(&answers(&c)[4]), "{tool}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_call_is_not_counted() {
    let c = Chat::new();
    limit(&c, json!({"maxWebSearches": 2}));
    let by_rule = json!({"type": "system", "subtype": "permission_denied",
        "tool_name": "WebSearch", "tool_use_id": "b"});
    c.cli(&json!({"turns": [{"steps": [
        hook("WebSearch", "a"), ask("WebSearch", "a"),
        hook("WebSearch", "b"), by_rule,
        hook("WebSearch", "c"), hook("WebSearch", "d"), hook("WebSearch", "e"),
    ]}]}));
    c.open().await;
    c.send("go").await;
    let session = c.mgr.get(&c.id).unwrap();
    c.until("the question", |_| !session.pending_prompts().1.is_empty())
        .await;
    let id = session.pending_prompts().1[0]["requestId"].clone();
    let deny = PermissionDecision::Deny { message: None };
    assert!(session.resolve_permission(id.as_str().unwrap(), deny));
    c.until("the turn", |c| answers(c).len() == 6 && c.is_idle())
        .await;
    let got: Vec<bool> = answers(&c).iter().map(denied).collect();
    assert_eq!(got, [false, false, false, false, false, true]);
}

/// A hook that fails must block the call.
#[tokio::test(flavor = "multi_thread")]
async fn the_limit_fails_closed() {
    for (limits, want) in [(json!({"maxSubagents": 2}), true), (json!({}), false)] {
        let c = Chat::new();
        limit(&c, limits);
        c.open().await;
        c.send("x").await;
        c.until("the turn", |c| c.read().len() == 1).await;
        let log = std::fs::read_to_string(c.root().join("read")).unwrap();
        let first: Value = log
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .find(|v| v["request"]["subtype"] == "initialize")
            .unwrap();
        let hooks = &first["request"]["hooks"]["PreToolUse"];
        assert_eq!(hooks.as_array().unwrap().len(), 1 + usize::from(want));
        if want {
            assert_eq!(hooks[1]["matcher"], "WebSearch|Task|Agent");
            assert_eq!(hooks[1]["onFailure"], "block");
        }
    }
}
