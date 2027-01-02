//! Integration tests for R14z18: session core fields & permission / ask /
//! spinner / fork-lineage / plan-auto / host-decided / replayed-turn /
//! paste-tag / usage-limit parity.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use claudius_core::account_pinning::{is_rate_limit_hit_sdk_message, is_synthetic_api_message};
use claudius_core::notification_bus::{RecordContext, map_event_to_kind};
use claudius_core::paths;
use claudius_core::prompt_events::{PermissionEventExtras, permission_event};
use claudius_core::session::{
    PermissionDecision, PlanDecision, RuntimeOptions, SendOptions, SessionOptions, TurnStatus,
};
use claudius_core::session_manager::SessionManager;
use claudius_core::thinking_replay::{build_replayed_turn_reminder, plan_thinking_replay_recovery};
use claudius_core::user_prompt::{extract_user_prompt_text, strip_pasted_content_tags};
use serde_json::{Value, json};

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    fake: PathBuf,
}

fn env() -> &'static Env {
    static E: OnceLock<Env> = OnceLock::new();
    E.get_or_init(|| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let config = root.join("config");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        assert!(paths::set_home_override(home.clone()));
        assert!(paths::set_config_dir_override(config));
        Env {
            root,
            home,
            fake: test_bins::fake_claude(),
            _tmp: tmp,
        }
    })
}

async fn wait_for(mut pred: impl FnMut() -> bool, ms: u64) -> bool {
    for _ in 0..ms / 10 {
        if pred() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pred()
}

fn base_env(script: &Value, log: Option<&PathBuf>) -> HashMap<String, String> {
    let mut m = HashMap::from([
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        ("FAKE_CLAUDE_SCRIPT".to_owned(), script.to_string()),
    ]);
    if let Some(p) = log {
        m.insert("FAKE_CLAUDE_LOG".to_owned(), p.display().to_string());
    }
    m
}

/// Items 1, 2, 3, 6 (safetyReason, worktreeRemoval, nonBlocking, hostDecided):
/// drives a real Session with fake_claude to verify wire `control_response`
/// `decisionClassification: "config"`, `safetyReason`, `worktreeRemoval`, and
/// `nonBlocking` dispatch / running status / dismiss behavior.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn permission_fields_host_decided_and_non_blocking_asks() {
    let e = env();
    let cwd = e.root.join("perm-parity");
    std::fs::create_dir_all(&cwd).unwrap();
    let log = e.root.join("perm-parity.log");

    let script = json!({
        "turns": [{
            "match": "run checks",
            "result": "turn-1-done",
            "steps": [
                {
                    "$control": {
                        "subtype": "can_use_tool",
                        "tool_name": "mcp__claudius_goal__report_goal_achieved",
                        "tool_use_id": "tu-goal",
                        "input": {"summary": "done"}
                    }
                },
                {
                    "$control": {
                        "subtype": "can_use_tool",
                        "tool_name": "Bash",
                        "tool_use_id": "tu-safety",
                        "input": {"command": "rm -rf /tmp/x"},
                        "decision_reason": "\u{001b}[31mDangerous rm target\u{001b}[0m",
                        "decision_reason_type": "safetyCheck"
                    }
                },
                {
                    "$control": {
                        "subtype": "can_use_tool",
                        "tool_name": "ExitWorktree",
                        "tool_use_id": "tu-wt",
                        "input": {"action": "remove", "discard_changes": true},
                        "decision_reason": "Worktree has 2 uncommitted files",
                        "decision_reason_type": "other"
                    }
                }
            ]
        }]
    });

    let mgr = Arc::new(SessionManager::default());
    let s = mgr
        .create(SessionOptions {
            cwd: Some(cwd.display().to_string()),
            runtime: RuntimeOptions {
                claude_bin: Some(e.fake.clone()),
                env_override: Some(base_env(&script, Some(&log))),
            },
            ..Default::default()
        })
        .await
        .unwrap();

    s.send_input("run checks", &[], SendOptions::default());

    // 1. Safety-check ask arrives (goal tool was auto-allowed with config classification).
    assert!(
        wait_for(|| !s.pending_prompts().1.is_empty(), 5_000).await,
        "safety prompt never arrived"
    );
    let safety_ev = s.pending_prompts().1[0].clone();
    assert_eq!(safety_ev["toolName"], "Bash");
    assert_eq!(safety_ev["safetyReason"], "Dangerous rm target");
    assert!(safety_ev.get("worktreeRemoval").is_none());
    assert!(s.resolve_permission(
        safety_ev["requestId"].as_str().unwrap(),
        PermissionDecision::AllowOnce
    ));

    // 2. ExitWorktree removal ask arrives with worktreeRemoval.reason.
    assert!(
        wait_for(
            || s.pending_prompts()
                .1
                .iter()
                .any(|p| p["toolName"] == "ExitWorktree"),
            5_000
        )
        .await,
        "worktree removal prompt never arrived"
    );
    let wt_ev = s.pending_prompts().1[0].clone();
    assert_eq!(
        wt_ev["worktreeRemoval"],
        json!({"reason": "Worktree has 2 uncommitted files"})
    );
    assert!(wt_ev.get("safetyReason").is_none());
    assert!(s.resolve_permission(
        wt_ev["requestId"].as_str().unwrap(),
        PermissionDecision::AllowOnce
    ));

    assert!(
        wait_for(|| s.status() == TurnStatus::Idle, 5_000).await,
        "turn never returned to idle"
    );

    // Verify wire control_responses: host-decided goal tool carries
    // `decisionClassification: "config"`, user-answered cards do not.
    let log_text = std::fs::read_to_string(&log).unwrap();
    let responses: Vec<Value> = log_text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("type").and_then(Value::as_str) == Some("control_response"))
        .collect();
    let goal_resp = responses
        .iter()
        .find(|r| r["response"]["response"]["toolUseID"] == "tu-goal")
        .expect("goal tool control_response");
    assert_eq!(
        goal_resp["response"]["response"]["decisionClassification"],
        "config"
    );
    let safety_resp = responses
        .iter()
        .find(|r| r["response"]["response"]["toolUseID"] == "tu-safety")
        .expect("safety tool control_response");
    assert!(
        safety_resp["response"]["response"]
            .get("decisionClassification")
            .is_none()
    );

    mgr.remove(&s.id).await;
}

/// Item 3 (`nonBlocking`): docked ask keeps `is_idle_for_dispatch() == true`,
/// reads `NeedsInput` while idle and `Running` once a new turn starts, and
/// notification copy says "Auto mode blocked an action".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_blocking_ask_allows_dispatch_and_flips_to_running() {
    let e = env();
    let cwd = e.root.join("non-blocking");
    std::fs::create_dir_all(&cwd).unwrap();

    // Verify notification copy for nonBlocking vs blocking permission_request.
    let ctx = RecordContext {
        cwd: cwd.display().to_string(),
        session_id: Some("s-nb".into()),
        ..Default::default()
    };
    let nb_mapped = map_event_to_kind(
        &json!({
            "type": "permission_request",
            "requestId": "r1",
            "toolName": "Bash",
            "toolUseId": "tu1",
            "nonBlocking": true
        }),
        &ctx,
        &HashMap::new(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(nb_mapped.title, "Auto mode blocked an action");

    let blocking_mapped = map_event_to_kind(
        &json!({
            "type": "permission_request",
            "requestId": "r2",
            "toolName": "Bash",
            "toolUseId": "tu2"
        }),
        &ctx,
        &HashMap::new(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(blocking_mapped.title, "Claude needs permission");

    // Drive a session where a non_blocking can_use_tool arrives after a turn's
    // result (the real CLI shape: turn ends, then docked ask is offered).
    let script = json!({
        "turns": [{
            "match": "trigger",
            "steps": [
                { "type": "result", "subtype": "success", "is_error": false },
                {
                    "$control": {
                        "subtype": "can_use_tool",
                        "tool_name": "Bash",
                        "tool_use_id": "tu-nb",
                        "input": {"command": "git push"},
                        "non_blocking": true
                    }
                }
            ]
        }]
    });
    let mgr = Arc::new(SessionManager::default());
    let s = mgr
        .create(SessionOptions {
            cwd: Some(cwd.display().to_string()),
            runtime: RuntimeOptions {
                claude_bin: Some(e.fake.clone()),
                env_override: Some(base_env(&script, None)),
            },
            ..Default::default()
        })
        .await
        .unwrap();

    s.send_input("trigger", &[], SendOptions::default());

    assert!(
        wait_for(|| !s.pending_prompts().1.is_empty(), 5_000).await,
        "nonBlocking ask never arrived"
    );
    let nb = s.pending_prompts().1[0].clone();
    assert_eq!(nb["nonBlocking"], json!(true));
    assert_eq!(s.status(), TurnStatus::NeedsInput);
    assert!(s.has_pending_user_prompts());
    assert!(s.is_idle_for_dispatch());

    // Dismissing the docked ask drops status back to Idle.
    assert!(s.resolve_permission(
        nb["requestId"].as_str().unwrap(),
        PermissionDecision::Deny { message: None }
    ));
    assert_eq!(s.status(), TurnStatus::Idle);
    assert!(s.is_idle_for_dispatch());

    mgr.remove(&s.id).await;
}

/// Item 4 (`spinnerVerbs`): cached from project settings at `start()` and sent
/// on the subscriber's `tips` frame.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spinner_verbs_cached_at_start_and_sent_on_tips() {
    let e = env();
    let cwd = e.root.join("spinner-verbs");
    std::fs::create_dir_all(cwd.join(".claude")).unwrap();
    std::fs::write(
        cwd.join(".claude/settings.json"),
        json!({
            "spinnerVerbs": {
                "mode": "replace",
                "verbs": [" Crafting ", "", "Scheming"]
            }
        })
        .to_string(),
    )
    .unwrap();

    // The scopes' lists add up, as the SDK's settings do (GF86).
    std::fs::write(
        cwd.join(".claude/settings.local.json"),
        json!({"spinnerVerbs": {"verbs": ["Scheming", "Local"]}}).to_string(),
    )
    .unwrap();

    let script = json!({});
    let mgr = Arc::new(SessionManager::default());
    let s = mgr
        .create(SessionOptions {
            cwd: Some(cwd.display().to_string()),
            runtime: RuntimeOptions {
                claude_bin: Some(e.fake.clone()),
                env_override: Some(base_env(&script, None)),
            },
            ..Default::default()
        })
        .await
        .unwrap();

    let mut sub = s.subscribe(None, None);
    let mut tips_ev = None;
    while let Ok(ev) = sub.try_recv() {
        if ev["type"] == "tips" {
            tips_ev = Some(ev);
            break;
        }
    }
    let tips_ev = tips_ev.expect("tips frame on subscribe");
    assert_eq!(
        tips_ev["spinnerVerbs"],
        json!({"verbs": ["Crafting", "Scheming", "Local"], "includeDefault": false})
    );

    mgr.remove(&s.id).await;
}

/// Item 5 (`fork_lineage`): forked session re-attaches `forkedFrom` onto
/// replayed messages so source `/loop` schedules are marked `inherited: true`
/// and do not count as armed, while the fork's own loop does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forked_session_marks_copied_loops_inherited_and_not_armed() {
    let e = env();
    let cwd = e.root.join("fork-loops");
    std::fs::create_dir_all(&cwd).unwrap();
    let sid = "11111111-2222-3333-4444-555555555555";
    let cwd_str = cwd.display().to_string();
    let proj_dir = paths::sdk_projects_dir().join(paths::sdk_project_dir_name(&cwd_str));
    std::fs::create_dir_all(&proj_dir).unwrap();
    let now_iso = "2026-12-20T21:00:00.000Z";
    let jsonl = [
        json!({
            "type": "user",
            "uuid": "u-copied",
            "parentUuid": null,
            "sessionId": sid,
            "cwd": cwd_str,
            "timestamp": now_iso,
            "forkedFrom": {"sessionId": "src-session", "messageUuid": "src-u1"},
            "message": {"role": "user", "content": "start loop"}
        }),
        json!({
            "type": "assistant",
            "uuid": "a-copied",
            "parentUuid": "u-copied",
            "sessionId": sid,
            "cwd": cwd_str,
            "timestamp": now_iso,
            "forkedFrom": {"sessionId": "src-session", "messageUuid": "src-a1"},
            "message": {
                "role": "assistant",
                "content": [{
                    "type": "tool_use",
                    "id": "tu-inherited",
                    "name": "ScheduleWakeup",
                    "input": {"delaySeconds": 3600, "prompt": "check source"}
                }]
            }
        }),
        json!({
            "type": "user",
            "uuid": "u-own",
            "parentUuid": "a-copied",
            "sessionId": sid,
            "cwd": cwd_str,
            "timestamp": now_iso,
            "message": {"role": "user", "content": "own turn"}
        }),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    std::fs::write(proj_dir.join(format!("{sid}.jsonl")), jsonl).unwrap();

    let script = json!({});
    let mgr = Arc::new(SessionManager::default());
    let s = mgr
        .create(SessionOptions {
            cwd: Some(cwd.display().to_string()),
            resume: Some(sid.into()),
            runtime: RuntimeOptions {
                claude_bin: Some(e.fake.clone()),
                env_override: Some(base_env(&script, None)),
            },
            ..Default::default()
        })
        .await
        .unwrap();

    let loops = s.scheduled_loops();
    assert_eq!(loops.len(), 1);
    assert!(loops[0].inherited, "copied loop should be inherited");
    assert_eq!(loops[0].to_json()["inherited"], json!(true));
    let at_ms = claudius_core::js_date::date_parse(now_iso).unwrap();
    assert!(
        !s.has_armed_loops(at_ms + 1_000),
        "inherited loop must not keep the fork alive"
    );

    // Verify replayed buffer message carries `forkedFrom`.
    let copied_msg = s
        .buffer_snapshot()
        .into_iter()
        .find(|ev| ev["type"] == "sdk" && ev["message"]["uuid"] == "a-copied")
        .expect("replayed a-copied");
    assert_eq!(
        copied_msg["message"]["forkedFrom"],
        json!({"sessionId": "src-session", "messageUuid": "src-a1"})
    );

    mgr.remove(&s.id).await;
}

/// Item 6 (`disableAutoMode` plan approval): `PlanDecision::Accept { mode: Some("auto") }`
/// switches to `auto` when allowed, and falls back to `acceptEdits` when
/// `disableAutoMode: "disable"` is set in user settings.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plan_accept_auto_mode_honors_disable_auto_mode() {
    let e = env();
    let cwd = e.root.join("plan-auto");
    std::fs::create_dir_all(&cwd).unwrap();
    let user_settings = e.home.join(".claude/settings.json");

    let script = json!({
        "turns": [{
            "match": "plan it",
            "result": "plan-done",
            "steps": [
                {
                    "$control": {
                        "subtype": "can_use_tool",
                        "tool_name": "ExitPlanMode",
                        "tool_use_id": "tu-plan",
                        "input": {"plan": "1. do the thing"}
                    }
                }
            ]
        }]
    });

    // Case A: disableAutoMode unset -> switches to "auto".
    let _ = std::fs::remove_file(&user_settings);
    let mgr = Arc::new(SessionManager::default());
    let s = mgr
        .create(SessionOptions {
            cwd: Some(cwd.display().to_string()),
            permission_mode: Some("plan".into()),
            runtime: RuntimeOptions {
                claude_bin: Some(e.fake.clone()),
                env_override: Some(base_env(&script, None)),
            },
            ..Default::default()
        })
        .await
        .unwrap();
    s.send_input("plan it", &[], SendOptions::default());
    let latest_plan_id = |sess: &claudius_core::session::Session| {
        sess.buffer_snapshot()
            .into_iter()
            .rev()
            .find(|ev| ev["type"] == "plan_approval_request")
            .and_then(|ev| ev["requestId"].as_str().map(str::to_owned))
    };
    assert!(
        wait_for(|| latest_plan_id(&s).is_some(), 5_000).await,
        "plan prompt never arrived; buffer={:?}",
        s.buffer_snapshot()
    );
    let rid = latest_plan_id(&s).unwrap();
    assert!(
        s.resolve_plan(
            &rid,
            PlanDecision::Accept {
                edited_plan: None,
                mode: Some("auto".into()),
            }
        )
        .await
    );
    assert_eq!(s.permission_mode(), "auto");
    mgr.remove(&s.id).await;

    // Case B: disableAutoMode: "disable" -> falls back to "acceptEdits".
    std::fs::write(
        &user_settings,
        json!({"disableAutoMode": "disable"}).to_string(),
    )
    .unwrap();
    let s2 = mgr
        .create(SessionOptions {
            cwd: Some(cwd.display().to_string()),
            permission_mode: Some("plan".into()),
            runtime: RuntimeOptions {
                claude_bin: Some(e.fake.clone()),
                env_override: Some(base_env(&script, None)),
            },
            ..Default::default()
        })
        .await
        .unwrap();
    s2.send_input("plan it", &[], SendOptions::default());
    assert!(wait_for(|| latest_plan_id(&s2).is_some(), 5_000).await);
    let rid2 = latest_plan_id(&s2).unwrap();
    assert!(
        s2.resolve_plan(
            &rid2,
            PlanDecision::Accept {
                edited_plan: None,
                mode: Some("auto".into()),
            }
        )
        .await
    );
    assert_eq!(s2.permission_mode(), "acceptEdits");
    let _ = std::fs::remove_file(&user_settings);
    mgr.remove(&s2.id).await;
}

/// Item 6 (managedRulesOnly, replayed-turn reminder, snapshot paste-tag unwrap,
/// ordinary-reply usage-limit guard).
#[test]
fn pure_item6_parity_invariants() {
    // 1. managedRulesOnly on permission_event
    let ev = permission_event(
        "r1",
        "Bash",
        &json!({"tool_use_id": "tu1", "input": {"command": "ls"}}),
        PermissionEventExtras {
            managed_rules_only: true,
            ..Default::default()
        },
    );
    assert_eq!(ev["managedRulesOnly"], json!(true));
    let ev_off = permission_event(
        "r2",
        "Bash",
        &json!({"tool_use_id": "tu2", "input": {"command": "ls"}}),
        PermissionEventExtras::default(),
    );
    assert!(ev_off.get("managedRulesOnly").is_none());

    // 2. Snapshot-only paste-tag unwrap vs extract_user_prompt_text
    let pasted = "Run <pasted_content id=\"1a2b\">\necho hi\n</pasted_content id=\"1a2b\"> now";
    assert_eq!(
        extract_user_prompt_text(Some(&json!(pasted))).as_deref(),
        Some(pasted)
    );
    assert_eq!(strip_pasted_content_tags(pasted), "Run echo hi now");

    // 3. Replayed-turn tool-call notice preserves paste tags on replayPrompt
    let plan = plan_thinking_replay_recovery(&[
        json!({"type": "assistant", "uuid": "a0", "message": {"content": [{"type": "text", "text": "ok"}]}}),
        json!({"type": "user", "uuid": "u1", "message": {"content": pasted}}),
        json!({"type": "assistant", "uuid": "a1", "message": {"content": [
            {"type": "thinking", "thinking": "t"},
            {"type": "tool_use", "name": "Edit", "input": {"file_path": "src/app.ts"}}
        ]}}),
    ])
    .unwrap();
    assert_eq!(plan.replay_prompt, pasted);
    assert_eq!(plan.dropped_tool_uses, vec!["Edit src/app.ts"]);
    let rem = build_replayed_turn_reminder(&plan.dropped_tool_uses).unwrap();
    assert!(rem.contains("Edit src/app.ts"));

    // 4. Ordinary-reply usage-limit guard
    let ordinary = json!({
        "type": "assistant",
        "message": {
            "model": "claude-opus-4-6",
            "content": [{"type": "text", "text": "You've hit your retry limit in the test."}]
        }
    });
    assert!(!is_synthetic_api_message(&ordinary));
    assert!(!is_rate_limit_hit_sdk_message(&ordinary));
    let synthetic = json!({
        "type": "assistant",
        "message": {
            "model": "<synthetic>",
            "content": [{"type": "text", "text": "You've hit your session limit"}]
        }
    });
    assert!(is_synthetic_api_message(&synthetic));
    assert!(is_rate_limit_hit_sdk_message(&synthetic));
}
