//! Main's 2026-12-20 `useSession` changes to system entries and task
//! notifications (R14z1e):
//!
//! 1. Auto-compact failure line (`isAutoCompactFailure`,
//!    `describeAutoCompactFailure`, `compactFailure`, CC 2.1.336, `9c2ce2ee` +
//!    recovery clearing on `compact_result: "success"` and `compact_boundary`);
//! 2. No empty `"Status:"` pill when `status` is null / empty (`67028fb6`);
//! 3. Idle background-task notice (`taskNotificationNotice`, CC 2.1.332,
//!    `3834980e`);
//! 4. Informational entries deduped by `uuid` and `withPagedResumeGap` on
//!    paged transcript loads (CC 2.1.327, `f8c3b459` / `467a6d71`);
//! 5. `task_notification` top-level `duration_ms` (SDK 0.3.334, `782c0bff`),
//!    `reason: TaskEndReason` (`worker_restart` | `unfinished_at_resume`) and
//!    `task_type` -> `taskType` (SDK 0.3.337, `6a7a8ae6`).

use claudius_client::compact::with_paged_resume_gap;
use claudius_client::effect::{Effect, FetchOutcome};
use claudius_client::event::ServerEvent;
use claudius_client::shared::{
    AUTO_COMPACT_FAILED_HINT, describe_auto_compact_failure, is_auto_compact_failure,
};
use claudius_client::state::ChatState;
use claudius_client::task_notification_notice::task_notification_notice;
use claudius_client::task_status::parse_task_end_reason;
use claudius_client::{FixedEnv, SystemEntry, SystemEntryKind};
use serde_json::{Value, json};

const NOW: f64 = 1_763_300_000_000.0;

fn bound() -> (ChatState, FixedEnv) {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("sess-1".into());
    (s, FixedEnv::new(NOW))
}

fn feed(s: &mut ChatState, env: &mut FixedEnv, ev: Value) {
    s.on_message(&ev.to_string(), env);
}

fn wrap_task_notification(inner: &str) -> String {
    format!("<task-notification>\n<task-id>b720wy810</task-id>\n{inner}\n</task-notification>")
}

// ------------------------------------------------ 1. auto-compact failure

#[test]
fn describe_and_detect_auto_compact_failure_match_ts_rules() {
    assert_eq!(AUTO_COMPACT_FAILED_HINT, "try /compact");

    // Detection rules
    assert!(is_auto_compact_failure(
        Some(&json!({"compact_result": "failed"})),
        false
    ));
    assert!(is_auto_compact_failure(
        Some(&json!({"compact_result": "failed", "compact_error": "exhausted"})),
        false
    ));
    // User-aborted compaction stays silent.
    assert!(!is_auto_compact_failure(
        Some(&json!({"compact_result": "failed", "compact_error": "aborted"})),
        false
    ));
    // Tracked manual /compact reports through its own result.
    assert!(!is_auto_compact_failure(
        Some(&json!({"compact_result": "failed", "compact_error": "exhausted"})),
        true
    ));
    assert!(!is_auto_compact_failure(
        Some(&json!({"compact_result": "success"})),
        false
    ));
    assert!(!is_auto_compact_failure(None, false));

    // Copy for empty / coded reasons / arbitrary errors
    assert_eq!(
        describe_auto_compact_failure(None),
        "Could not compact \u{b7} try /compact"
    );
    assert_eq!(
        describe_auto_compact_failure(Some(&json!("   \n\t "))),
        "Could not compact \u{b7} try /compact"
    );
    assert_eq!(
        describe_auto_compact_failure(Some(&json!("exhausted"))),
        "Could not compact \u{b7} try /compact"
    );
    assert_eq!(
        describe_auto_compact_failure(Some(&json!("too_few_groups"))),
        "Could not compact \u{b7} try /compact"
    );
    assert_eq!(
        describe_auto_compact_failure(Some(&json!("media_unstrippable"))),
        "Could not compact: attached media too large \u{b7} /clear to start fresh"
    );
    assert_eq!(
        describe_auto_compact_failure(Some(&json!("  API   503\noverloaded  "))),
        "Could not compact: API 503 overloaded"
    );

    // Long error is capped to 160 code units with a trailing ellipsis.
    let long = "a".repeat(200);
    let described = describe_auto_compact_failure(Some(&json!(long)));
    let prefix = "Could not compact: ";
    let detail = described.strip_prefix(prefix).unwrap();
    assert_eq!(detail.chars().count(), 160);
    assert!(detail.ends_with('\u{2026}'));
}

#[test]
fn auto_compact_failure_pill_coalesces_and_clears_on_recovery() {
    let (mut s, mut env) = bound();

    // Two identical auto-compact failures coalesce into one ×2 warning pill.
    for uuid in ["st-f1", "st-f2"] {
        feed(
            &mut s,
            &mut env,
            json!({
                "type": "sdk",
                "message": {
                    "type": "system",
                    "subtype": "status",
                    "uuid": uuid,
                    "status": null,
                    "compact_result": "failed",
                    "compact_error": "exhausted",
                },
            }),
        );
    }
    assert_eq!(s.system_entries.len(), 1);
    let e = &s.system_entries[0];
    assert_eq!(e.kind, SystemEntryKind::Info);
    assert_eq!(e.info_level.as_deref(), Some("warning"));
    assert_eq!(e.compact_failure, Some(true));
    assert_eq!(e.label, "Could not compact \u{b7} try /compact");
    assert_eq!(e.count, Some(2.0));

    // A later `status` with `compact_result: "success"` clears the failure line
    // (and emits no empty Status pill when `status` is null).
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "status",
                "uuid": "st-ok",
                "status": null,
                "compact_result": "success",
            },
        }),
    );
    assert!(s.system_entries.is_empty());

    // Another failure is also cleared when a `compact_boundary` lands.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "status",
                "uuid": "st-f3",
                "status": null,
                "compact_result": "failed",
                "compact_error": "media_unstrippable",
            },
        }),
    );
    assert_eq!(s.system_entries.len(), 1);
    assert_eq!(s.system_entries[0].compact_failure, Some(true));

    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "compact_boundary",
                "uuid": "cb-1",
                "compact_metadata": { "trigger": "auto", "pre_tokens": 1000, "post_tokens": 200 },
            },
        }),
    );
    assert_eq!(s.system_entries.len(), 1);
    assert_eq!(s.system_entries[0].kind, SystemEntryKind::CompactBoundary);
}

#[test]
fn manual_compact_pending_suppresses_auto_compact_failure_pill() {
    let (mut s, mut env) = bound();
    // `/compact` when idle marks `pending_compact = true`.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "slash_invoked",
                "uuid": "sl-1",
                "command": "/compact",
            },
        }),
    );
    assert!(s.pending_compact);

    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "status",
                "uuid": "st-manual-fail",
                "status": null,
                "compact_result": "failed",
                "compact_error": "exhausted",
            },
        }),
    );
    assert!(
        !s.system_entries
            .iter()
            .any(|e| e.compact_failure == Some(true))
    );
}

// ---------------------------------------------- 2. no empty "Status:" pill

#[test]
fn empty_or_null_status_drops_pill_while_truthy_status_renders() {
    let (mut s, mut env) = bound();

    for (uuid, status) in [
        ("st-null", Value::Null),
        ("st-empty", json!("")),
        ("st-ok", json!("compacting")),
    ] {
        feed(
            &mut s,
            &mut env,
            json!({
                "type": "sdk",
                "message": {
                    "type": "system",
                    "subtype": "status",
                    "uuid": uuid,
                    "status": status,
                },
            }),
        );
    }
    // Missing `status` key also emits nothing.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "status",
                "uuid": "st-missing",
            },
        }),
    );

    assert_eq!(s.system_entries.len(), 1);
    assert_eq!(s.system_entries[0].kind, SystemEntryKind::Status);
    assert_eq!(s.system_entries[0].label, "Status: compacting");
}

// ----------------------------------------- 3. idle background-task notice

#[test]
fn task_notification_notice_matches_ts_unit_cases() {
    let cmd = wrap_task_notification(
        &[
            "<tool-use-id>toolu_013kXcVgJDarZ1Rz2ZMJcu1G</tool-use-id>",
            "<output-file>/private/tmp/claude-501/x/tasks/b720wy810.output</output-file>",
            "<status>completed</status>",
            r#"<summary>Background command "bun run test:e2e &gt; /tmp/e2e.log 2&gt;&amp;1" completed (exit code 0)</summary>"#,
        ]
        .join("\n"),
    );
    assert_eq!(
        task_notification_notice(Some(&json!(cmd))).as_deref(),
        Some(
            r#"Background command "bun run test:e2e > /tmp/e2e.log 2>&1" completed (exit code 0)"#
        )
    );

    assert_eq!(
        task_notification_notice(Some(&json!(wrap_task_notification(
            r#"<status>completed</status>\n<summary>Agent &quot;Audit&quot; &lt;ok&gt; &apos;1&#39;</summary>"#
        ))))
        .as_deref(),
        Some(r#"Agent "Audit" <ok> '1'"#)
    );

    // Monitor per-event wrapper (no <status>) stays silent.
    assert_eq!(
        task_notification_notice(Some(&json!(wrap_task_notification(
            r#"<summary>Monitor event: "23:21 updater firing"</summary>"#
        )))),
        None
    );

    // Array content, finish without summary.
    let arr =
        json!([{ "type": "text", "text": wrap_task_notification("<status>stopped</status>") }]);
    assert_eq!(
        task_notification_notice(Some(&arr)).as_deref(),
        Some("Background task stopped")
    );

    // Non-wrappers.
    assert_eq!(
        task_notification_notice(Some(&json!("Please check <status>completed</status>"))),
        None
    );
    assert_eq!(task_notification_notice(None), None);
    assert_eq!(
        task_notification_notice(Some(&json!([{ "type": "tool_result", "content": "x" }]))),
        None
    );
}

#[test]
fn finished_task_notification_user_wrapper_becomes_deduped_info_pill_on_fast_and_slow_paths() {
    let (mut s, mut env) = bound();

    // Seed an assistant message so we can verify anchor placement.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "assistant",
                "uuid": "asst-1",
                "message": {
                    "id": "msg_asst_1",
                    "content": [{ "type": "text", "text": "Waiting on build." }],
                },
            },
        }),
    );

    let finished = wrap_task_notification(
        "<status>completed</status>\n<summary>Background command &quot;cargo test&quot; completed (exit code 0)</summary>",
    );
    let ev = json!({
        "type": "sdk",
        "message": {
            "type": "user",
            "uuid": "tn-user-1",
            "message": { "role": "user", "content": finished },
        },
    });
    // Fast path (`on_message` -> `on_user_fast`)
    feed(&mut s, &mut env, ev.clone());
    // Duplicate uuid on slow path (`apply` -> `on_user`) is deduped.
    let parsed = ServerEvent::from_value(ev);
    s.apply(parsed, &mut env);

    // Monitor per-event wrapper (no <status>) produces no pill and no bubble.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "user",
                "uuid": "tn-monitor-1",
                "message": {
                    "role": "user",
                    "content": wrap_task_notification("<summary>Monitor event: tick</summary>"),
                },
            },
        }),
    );

    // Slow path with distinct uuid also produces a pill.
    let slow_ev = ServerEvent::from_value(json!({
        "type": "sdk",
        "message": {
            "type": "user",
            "uuid": "tn-user-2",
            "message": {
                "role": "user",
                "content": [{ "type": "text", "text": wrap_task_notification("<status>failed</status>") }],
            },
        },
    }));
    s.apply(slow_ev, &mut env);

    // User bubbles stayed dropped; only the assistant message is in `messages`.
    assert_eq!(s.messages.len(), 1);
    assert_eq!(s.messages[0].uuid, "msg_asst_1");

    assert_eq!(s.system_entries.len(), 2);
    assert_eq!(s.system_entries[0].uuid, "tn-user-1");
    assert_eq!(s.system_entries[0].after_message_uuid, "msg_asst_1");
    assert_eq!(s.system_entries[0].kind, SystemEntryKind::Info);
    assert_eq!(
        s.system_entries[0].label,
        r#"Background command "cargo test" completed (exit code 0)"#
    );
    assert_eq!(s.system_entries[1].uuid, "tn-user-2");
    assert_eq!(s.system_entries[1].label, "Background task failed");
}

// ------------------------- 4. informational dedupe + withPagedResumeGap

#[test]
fn informational_entries_are_deduped_by_uuid() {
    let (mut s, mut env) = bound();

    let ev = json!({
        "type": "sdk",
        "message": {
            "type": "system",
            "subtype": "informational",
            "uuid": "gap-1",
            "level": "warning",
            "content": "Earlier messages in this session couldn't be loaded.",
        },
    });
    feed(&mut s, &mut env, ev.clone());
    feed(&mut s, &mut env, ev);

    assert_eq!(s.system_entries.len(), 1);
    assert_eq!(s.system_entries[0].uuid, "gap-1");
    assert_eq!(s.system_entries[0].info_level.as_deref(), Some("warning"));

    // Distinct uuid still appends.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "informational",
                "uuid": "gap-2",
                "level": "notice",
                "content": "Another note",
            },
        }),
    );
    assert_eq!(s.system_entries.len(), 2);
}

#[test]
fn with_paged_resume_gap_unit_and_load_older_integration() {
    // Unit behavior of `with_paged_resume_gap`.
    let mut entries: Vec<SystemEntry> = Vec::new();
    assert!(!with_paged_resume_gap(&mut entries, None));
    assert!(!with_paged_resume_gap(
        &mut entries,
        Some(&json!({"uuid": "", "content": "x"}))
    ));
    assert!(!with_paged_resume_gap(
        &mut entries,
        Some(&json!({"uuid": "g1", "content": "   "}))
    ));
    assert!(with_paged_resume_gap(
        &mut entries,
        Some(&json!({"uuid": "g1", "content": "  Earlier messages couldn't be loaded.  "}))
    ));
    // Re-applying same uuid is a no-op.
    assert!(!with_paged_resume_gap(
        &mut entries,
        Some(&json!({"uuid": "g1", "content": "Different text"}))
    ));
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].uuid, "g1");
    assert_eq!(entries[0].after_message_uuid, "");
    assert_eq!(entries[0].kind, SystemEntryKind::Info);
    assert_eq!(entries[0].info_level.as_deref(), Some("warning"));
    assert_eq!(entries[0].label, "Earlier messages couldn't be loaded.");

    // End-to-end `loadOlder` carries `resumeGap` onto `system_entries`.
    let (mut s, mut env) = bound();
    // Seed an existing message so `load_older` has a `before` cursor.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "user",
                "uuid": "u-2",
                "message": { "role": "user", "content": "second" },
            },
        }),
    );
    s.has_more_above = Some(Value::Bool(true));

    let effects = s.load_older(&mut env);
    let fetch_id = effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Fetch(f) => Some(f.id),
            _ => None,
        })
        .expect("load_older should issue a fetch");

    let body = json!({
        "messages": [{
            "type": "user",
            "uuid": "u-1",
            "message": { "role": "user", "content": "first" },
        }],
        "hasMore": false,
        "resumeGap": {
            "uuid": "resume-gap-1",
            "content": "Earlier messages in this session couldn't be loaded.",
        },
    })
    .to_string();
    s.fetch_settled(
        fetch_id,
        FetchOutcome::Response { status: 200, body },
        &mut env,
    );

    assert_eq!(s.messages.len(), 2);
    assert_eq!(s.messages[0].uuid, "u-1");
    assert_eq!(s.system_entries.len(), 1);
    assert_eq!(s.system_entries[0].uuid, "resume-gap-1");
    assert_eq!(s.system_entries[0].after_message_uuid, "");
    assert_eq!(s.system_entries[0].kind, SystemEntryKind::Info);
    assert_eq!(s.system_entries[0].info_level.as_deref(), Some("warning"));
}

// ------------ 5. task_notification duration_ms, reason, task_type -> taskType

#[test]
fn task_notification_handles_duration_ms_reason_and_task_type() {
    assert_eq!(
        parse_task_end_reason(Some(&json!("worker_restart"))),
        Some("worker_restart")
    );
    assert_eq!(
        parse_task_end_reason(Some(&json!("unfinished_at_resume"))),
        Some("unfinished_at_resume")
    );
    assert_eq!(parse_task_end_reason(Some(&json!("other"))), None);
    assert_eq!(parse_task_end_reason(None), None);

    let (mut s, mut env) = bound();

    // 1) Shell task with top-level `duration_ms` and no `usage`.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "task_notification",
                "uuid": "tn-shell",
                "task_id": "bash-1",
                "status": "completed",
                "summary": "Shell command finished",
                "duration_ms": 4321,
            },
        }),
    );
    let shell = s.tasks.get("bash-1").expect("shell task");
    assert_eq!(shell.duration_ms, Some(4321.0));
    assert_eq!(shell.status, "completed");

    // 2) `usage.duration_ms` takes precedence over top-level `duration_ms`.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "task_notification",
                "uuid": "tn-agent",
                "task_id": "agent-1",
                "status": "completed",
                "summary": "Agent finished",
                "duration_ms": 9999,
                "usage": { "total_tokens": 500, "tool_uses": 2, "duration_ms": 1234 },
            },
        }),
    );
    let agent = s.tasks.get("agent-1").expect("agent task");
    assert_eq!(agent.duration_ms, Some(1234.0));

    // 3) `unfinished_at_resume` without a prior `task_started` seeds `taskType`
    //    and `reason`.
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "task_notification",
                "uuid": "tn-resume",
                "task_id": "wf-1",
                "tool_use_id": "toolu_wf_1",
                "status": "stopped",
                "summary": "Workflow did not finish before resume",
                "reason": "unfinished_at_resume",
                "task_type": "local_workflow",
            },
        }),
    );
    let wf = s.tasks.get("wf-1").expect("resumed workflow task");
    assert_eq!(wf.status, "stopped");
    assert_eq!(wf.reason.as_deref(), Some("unfinished_at_resume"));
    assert_eq!(wf.task_type.as_deref(), Some("local_workflow"));

    // 4) If the task already existed from `task_started`, `task_notification`
    //    preserves its existing `task_type` (matches TS `existing ?? { ..., taskType }`).
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "task_started",
                "uuid": "ts-2",
                "task_id": "agent-2",
                "description": "Audit",
                "task_type": "local_agent",
            },
        }),
    );
    feed(
        &mut s,
        &mut env,
        json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "task_notification",
                "uuid": "tn-2",
                "task_id": "agent-2",
                "status": "stopped",
                "reason": "unfinished_at_resume",
                "task_type": "local_workflow",
            },
        }),
    );
    let a2 = s.tasks.get("agent-2").expect("existing agent task");
    assert_eq!(a2.task_type.as_deref(), Some("local_agent"));
    assert_eq!(a2.reason.as_deref(), Some("unfinished_at_resume"));
}
