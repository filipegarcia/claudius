//! The seven keys main's `useSession` returns since the 2026-12-20 merge
//! (R14z1a), and the events behind them:
//!
//! - `pendingBlockingPermission` / `pendingBlockingPermissionCount` /
//!   `pendingNonBlockingPermission` (CC 2.1.347, 7a0fa963): the permission
//!   queue split by `nonBlocking`, each half in arrival order;
//! - `spinnerVerbs` (CC 2.1.332, f150d78b): the `tips` frame's;
//! - `cwdMarkers` (CC 2.1.337, 9c2ce2ee): `cwd_changed` with `source: "cd"`;
//! - `observedPromptCacheTtl` / `promptCacheTouchedAt` (CC 2.1.347,
//!   36ffac72 / fb0e2da2): the main thread's cache writes and touches.
//!
//! The replay goldens recorded before the merge leave these keys out
//! (`UNRECORDED` in `client_session_golden.rs` / `e2e_streams_golden.rs`);
//! these tests pin them until the re-record, on both the typed fast path
//! (`on_message`) and the `Value` path (`apply`).

use claudius_client::FixedEnv;
use claudius_client::event::ServerEvent;
use claudius_client::state::ChatState;
use serde_json::{Value, json};

const NOW: f64 = 1_763_300_000_000.0;

fn fresh() -> (ChatState, FixedEnv) {
    (ChatState::new("tab-1"), FixedEnv::new(NOW))
}

/// Feed an event on the typed fast path when it has one (`on_message`).
fn feed(s: &mut ChatState, env: &mut FixedEnv, ev: &Value) {
    s.on_message(&ev.to_string(), env);
}

/// Feed an event through `ServerEvent` (the path an odd payload takes).
fn apply(s: &mut ChatState, env: &mut FixedEnv, ev: &Value) {
    s.apply(ServerEvent::from_value(ev.clone()), env);
}

fn snap(s: &ChatState, key: &str) -> Value {
    s.snapshot()[key].clone()
}

#[test]
fn the_snapshot_has_the_hooks_keys_in_its_order() {
    // `Object.keys(useSession(...))` minus the functions, at c0758cfa
    // (use-session.ts:7400-7520), plus U23's `resting` / `ownedElsewhere`
    // after `readOnly` (use-session.ts:7601-7604).
    let want = [
        "sessionId",
        "ready",
        "pending",
        "backgroundTasks",
        "turnStartedAt",
        "lastTurnCompletedAt",
        "observedPromptCacheTtl",
        "promptCacheTouchedAt",
        "readOnly",
        "resting",
        "ownedElsewhere",
        "messages",
        "systemEntries",
        "runningHook",
        "needsInput",
        "toolProgress",
        "queue",
        "pendingPermission",
        "pendingPermissionCount",
        "pendingBlockingPermission",
        "pendingBlockingPermissionCount",
        "pendingNonBlockingPermission",
        "pendingAsk",
        "pendingAskCount",
        "pendingElicitation",
        "pendingElicitationCount",
        "feedbackSurvey",
        "opusOverloadNudge",
        "apiRetry",
        "longContextCreditsNudge",
        "authFailedNudge",
        "tokenExpiringNudge",
        "tips",
        "spinnerVerbs",
        "sessionRecap",
        "errors",
        "processExited",
        "createError",
        "slashCommands",
        "agents",
        "mainAgent",
        "account",
        "transcriptPath",
        "skippedBootSession",
        // CC 2.1.354 (R15b): the resumed conversation is open in another process.
        "openElsewhereNotice",
        "accountsConfigured",
        "permissionMode",
        "model",
        "effort",
        "appliedEffort",
        "effortChangeWaits",
        "ultracode",
        "fastMode",
        "advisorModel",
        "sessions",
        "skills",
        "cwd",
        "agentCwd",
        "cwdMarkers",
        "usage",
        "planUsage",
        "tasks",
        "liveBackgroundTaskIds",
        "subagentMessages",
        "pendingPlan",
        "fastModeState",
        "fastModeDisabledReason",
        "fastModeNotice",
        "modelSwitchNotice",
        "chatCommandModelNotice",
        "advisorDisabledNotice",
        "autoModeOffNotice",
        "modeChangeRefusedNotice",
        "promptSuggestions",
        "suggestedUuids",
        "goalUuids",
        "replaying",
        "streamStatus",
        "hasMoreAbove",
        "catchingUp",
        "loadingOlder",
        "latestTodos",
        "todosStale",
        "recentEdits",
        "backgroundBashes",
        "scheduledLoops",
        "sdkQueuedTurns",
        "toolHistory",
        "sessionTitle",
        "goal",
        "todosAutoCleared",
    ];
    let snap = ChatState::new("tab-1").snapshot();
    let got: Vec<&str> = snap
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(got, want);
    for (k, v) in [
        ("observedPromptCacheTtl", json!(null)),
        ("promptCacheTouchedAt", json!(null)),
        ("pendingBlockingPermission", json!(null)),
        ("pendingBlockingPermissionCount", json!(0)),
        ("pendingNonBlockingPermission", json!(null)),
        ("spinnerVerbs", json!(null)),
        ("cwdMarkers", json!([])),
    ] {
        assert_eq!(snap[k], v, "{k}");
    }
}

#[test]
fn the_permission_queue_splits_by_non_blocking() {
    let (mut s, mut env) = fresh();
    let ask = |id: &str, non_blocking: Value| {
        json!({ "type": "permission_request", "requestId": id, "toolName": "Bash",
                "input": {}, "nonBlocking": non_blocking })
    };
    feed(&mut s, &mut env, &ask("a", json!(true)));
    feed(&mut s, &mut env, &ask("b", json!(false)));
    // Truthiness, as `!p.nonBlocking` reads it.
    feed(&mut s, &mut env, &ask("c", json!(1)));
    feed(&mut s, &mut env, &ask("d", json!(null)));
    let id = |v: Value| v["requestId"].clone();
    assert_eq!(id(snap(&s, "pendingPermission")), "a");
    assert_eq!(snap(&s, "pendingPermissionCount"), 4);
    assert_eq!(id(snap(&s, "pendingBlockingPermission")), "b");
    assert_eq!(snap(&s, "pendingBlockingPermissionCount"), 2);
    assert_eq!(id(snap(&s, "pendingNonBlockingPermission")), "a");
    assert_eq!(s.pending_blocking_permission_count(), 2);

    let settled =
        |id: &str| json!({ "type": "prompt_settled", "kind": "permission", "requestId": id });
    feed(&mut s, &mut env, &settled("b"));
    assert_eq!(id(snap(&s, "pendingBlockingPermission")), "d");
    assert_eq!(snap(&s, "pendingBlockingPermissionCount"), 1);
    feed(&mut s, &mut env, &settled("a"));
    assert_eq!(id(snap(&s, "pendingNonBlockingPermission")), "c");
    feed(&mut s, &mut env, &settled("d"));
    assert_eq!(snap(&s, "pendingBlockingPermission"), Value::Null);
    assert_eq!(snap(&s, "pendingBlockingPermissionCount"), 0);
    assert_eq!(id(snap(&s, "pendingPermission")), "c");
}

#[test]
fn spinner_verbs_ride_the_tips_frame() {
    let (mut s, mut env) = fresh();
    let verbs = json!({ "verbs": ["Pondering"], "includeDefault": true });
    feed(
        &mut s,
        &mut env,
        &json!({ "type": "tips", "tips": [], "spinnerVerbs": verbs }),
    );
    assert_eq!(snap(&s, "spinnerVerbs"), verbs);
    // `ev.spinnerVerbs ?? null`.
    feed(&mut s, &mut env, &json!({ "type": "tips", "tips": [] }));
    assert_eq!(snap(&s, "spinnerVerbs"), Value::Null);
    feed(
        &mut s,
        &mut env,
        &json!({ "type": "tips", "spinnerVerbs": 5 }),
    );
    assert_eq!(snap(&s, "spinnerVerbs"), 5);
}

fn assistant(id: &str, usage: Value, parent: Value, at: f64) -> Value {
    json!({ "type": "sdk", "at": at, "message": {
        "type": "assistant", "uuid": format!("u-{id}"), "parent_tool_use_id": parent,
        "message": { "id": id, "model": "claude-opus-4-8", "content": [{ "type": "text", "text": "hi" }],
                     "usage": usage } } })
}

fn message_start(id: &str, parent: Value, at: f64) -> Value {
    json!({ "type": "sdk", "at": at, "message": {
        "type": "stream_event", "uuid": format!("s-{id}"), "parent_tool_use_id": parent,
        "event": { "type": "message_start", "message": { "id": id } } } })
}

#[test]
fn a_cd_marks_where_the_links_move() {
    let (mut s, mut env) = fresh();
    let cd =
        |cwd: &str, source: Value| json!({ "type": "cwd_changed", "cwd": cwd, "source": source });
    // No reply yet: anchored on nothing (`"" || null`).
    feed(&mut s, &mut env, &cd("/r/a", json!("cd")));
    feed(
        &mut s,
        &mut env,
        &assistant("m1", json!(null), json!(null), 1.0),
    );
    feed(&mut s, &mut env, &cd("/r/b", json!("cd")));
    // A replayed repeat, and moves that aren't Claude's `cd`.
    feed(&mut s, &mut env, &cd("/r/b", json!("cd")));
    feed(&mut s, &mut env, &cd("/r/c", json!("worktree")));
    feed(
        &mut s,
        &mut env,
        &json!({ "type": "cwd_changed", "cwd": "/r/d" }),
    );
    assert_eq!(
        snap(&s, "cwdMarkers"),
        json!([{ "afterUuid": null, "cwd": "/r/a" }, { "afterUuid": "m1", "cwd": "/r/b" }])
    );
    // The worktree badge still follows every move.
    assert_eq!(snap(&s, "agentCwd"), "/r/d");
    // A missing `cwd` is a nested `undefined`: left out of the marker.
    feed(
        &mut s,
        &mut env,
        &json!({ "type": "cwd_changed", "source": "cd" }),
    );
    assert_eq!(snap(&s, "cwdMarkers")[2], json!({ "afterUuid": "m1" }));
    assert_eq!(snap(&s, "agentCwd"), json!({ "$undefined": true }));
}

/// The chip's two cells over a turn sequence, on either path.
fn cache_run(feed: fn(&mut ChatState, &mut FixedEnv, &Value)) -> Vec<(Value, Value)> {
    let (mut s, mut env) = fresh();
    let mut seen = Vec::new();
    let mut step = |s: &mut ChatState, env: &mut FixedEnv, ev: Value| {
        feed(s, env, &ev);
        seen.push((
            snap(s, "observedPromptCacheTtl"),
            snap(s, "promptCacheTouchedAt"),
        ));
    };
    let write_1h = json!({ "input_tokens": 3, "cache_creation_input_tokens": 9,
        "cache_creation": { "ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 9 } });
    let write_mixed = json!({ "cache_creation_input_tokens": 9,
        "cache_creation": { "ephemeral_5m_input_tokens": 2, "ephemeral_1h_input_tokens": 7 } });
    let hit = json!({ "input_tokens": 3, "cache_read_input_tokens": 50, "cache_creation": null });
    // 0: a streamed main-thread call: touched at its stream's start.
    step(&mut s, &mut env, message_start("m1", json!(null), 1000.0));
    step(
        &mut s,
        &mut env,
        assistant("m1", write_1h.clone(), json!(null), 2000.0),
    );
    // 2: a subagent's write and start count for nothing.
    step(
        &mut s,
        &mut env,
        message_start("m2", json!("toolu_1"), 3000.0),
    );
    step(
        &mut s,
        &mut env,
        assistant("m2", write_mixed.clone(), json!("toolu_1"), 3500.0),
    );
    // 4: a pure hit keeps the bucket; no stream start: the envelope's `at`.
    step(
        &mut s,
        &mut env,
        assistant("m3", hit.clone(), json!(null), 5000.0),
    );
    // 5: an older touch doesn't move it back.
    step(
        &mut s,
        &mut env,
        assistant("m4", hit.clone(), json!(null), 4000.0),
    );
    // 6: `<synthetic>` never touches the cache (its bucket still reads:
    // only `promptCacheTouchAt` checks the model).
    let mut synthetic = assistant("m5", write_mixed.clone(), json!(null), 9000.0);
    synthetic["message"]["message"]["model"] = json!("<synthetic>");
    step(&mut s, &mut env, synthetic);
    // 7: a mixed write is "5m", and touches.
    step(
        &mut s,
        &mut env,
        assistant("m6", write_mixed, json!(null), 6000.0),
    );
    // 8: a compaction drops the timestamp, not the bucket.
    step(
        &mut s,
        &mut env,
        json!({ "type": "sdk", "message": { "type": "system", "subtype": "compact_boundary",
            "uuid": "cb1", "compact_metadata": { "trigger": "auto", "pre_tokens": 10 } } }),
    );
    // 9: a call with no cache tokens doesn't touch it.
    step(
        &mut s,
        &mut env,
        assistant("m7", json!({ "input_tokens": 9 }), json!(null), 7000.0),
    );
    step(&mut s, &mut env, assistant("m8", hit, json!(null), 7500.0));
    seen
}

#[test]
fn the_cache_chip_follows_the_main_threads_calls() {
    let want: Vec<(Value, Value)> = [
        (json!(null), json!(null)),
        (json!("1h"), json!(1000)),
        (json!("1h"), json!(1000)),
        (json!("1h"), json!(1000)),
        (json!("1h"), json!(5000)),
        (json!("1h"), json!(5000)),
        (json!("5m"), json!(5000)),
        (json!("5m"), json!(6000)),
        (json!("5m"), json!(null)),
        (json!("5m"), json!(null)),
        (json!("5m"), json!(7500)),
    ]
    .into();
    assert_eq!(cache_run(feed), want, "fast path");
    assert_eq!(cache_run(apply), want, "Value path");
}

#[test]
fn a_reset_or_a_compaction_record_drops_the_touch() {
    let hit = json!({ "cache_read_input_tokens": 50 });
    for (name, ev) in [
        (
            "conversation_reset",
            json!({ "type": "sdk", "message": { "type": "conversation_reset", "uuid": "r1",
                "trigger": "clear" } }),
        ),
        (
            "isCompactSummary record",
            json!({ "type": "sdk", "message": { "type": "user", "uuid": "c1",
                "isCompactSummary": true,
                "message": { "role": "user", "content": "This session is being continued" } } }),
        ),
        (
            "compact summary text",
            json!({ "type": "sdk", "message": { "type": "user", "uuid": "c2",
                "message": { "role": "user", "content":
                "This session is being continued from a previous conversation that ran out of context. Summary." } } }),
        ),
    ] {
        let (mut s, mut env) = fresh();
        feed(
            &mut s,
            &mut env,
            &assistant("m1", hit.clone(), json!(null), 2000.0),
        );
        assert_eq!(snap(&s, "promptCacheTouchedAt"), 2000, "{name}");
        feed(&mut s, &mut env, &ev);
        assert_eq!(snap(&s, "promptCacheTouchedAt"), Value::Null, "{name}");
    }
}

#[test]
fn an_odd_bucket_throws_where_the_ts_does() {
    // `Number({ toString: 1 })` throws inside `promptCacheTtlFromUsage`:
    // a bad payload, with what the handler set before it kept.
    let (mut s, mut env) = fresh();
    let usage = json!({ "cache_read_input_tokens": 5,
        "cache_creation": { "ephemeral_5m_input_tokens": { "toString": 1 } } });
    let fx = s.on_message(
        &assistant("m1", usage, json!(null), 2000.0).to_string(),
        &mut env,
    );
    assert!(
        fx.iter()
            .any(|e| matches!(e, claudius_client::effect::Effect::BadPayload { .. })),
        "{fx:?}"
    );
    assert_eq!(snap(&s, "promptCacheTouchedAt"), Value::Null);
    assert_eq!(snap(&s, "messages"), json!([]));
}

#[test]
fn a_session_switch_forgets_them() {
    let (mut s, mut env) = fresh();
    feed(
        &mut s,
        &mut env,
        &json!({ "type": "tips", "tips": [], "spinnerVerbs": { "verbs": ["x"] } }),
    );
    feed(
        &mut s,
        &mut env,
        &json!({ "type": "cwd_changed", "cwd": "/r/a", "source": "cd" }),
    );
    feed(&mut s, &mut env, &message_start("m1", json!(null), 1000.0));
    let usage = json!({ "cache_creation": { "ephemeral_1h_input_tokens": 9 } });
    feed(
        &mut s,
        &mut env,
        &assistant("m1", usage.clone(), json!(null), 2000.0),
    );
    assert_eq!(snap(&s, "promptCacheTouchedAt"), 1000);
    s.switch_session("other", &mut env);
    for k in [
        "observedPromptCacheTtl",
        "promptCacheTouchedAt",
        "spinnerVerbs",
    ] {
        assert_eq!(snap(&s, k), Value::Null, "{k}");
    }
    assert_eq!(snap(&s, "cwdMarkers"), json!([]));
    // The stream starts went too: the same id now touches at its `at`.
    feed(
        &mut s,
        &mut env,
        &assistant("m1", usage, json!(null), 2000.0),
    );
    assert_eq!(snap(&s, "promptCacheTouchedAt"), 2000);
}
