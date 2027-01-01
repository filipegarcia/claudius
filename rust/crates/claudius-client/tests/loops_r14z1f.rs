//! Main's 2026-12-20 `useSession` changes to scheduled loops (R14z1f):
//!
//! - `loop_wakeups_cancelled` calls `markWakeupsStopped(prev, ev.at)` so a
//!   user Stop ends a self-paced `/loop`'s pending wake-up (CC 2.1.346,
//!   `abe20e28`);
//! - `CronCreate` defaults `recurring` to `true` (`inp.recurring !== false`),
//!   and its `tool_result` reads `readCronRecurring` and `readCronMaxAgeMs`
//!   from `tool_use_result` and the result text, populating
//!   `ScheduledLoop.maxAgeMs` (SDK 0.3.332 / CC 2.1.330, `eeeff24b`);
//! - `CronCreate` and `ScheduleWakeup` armed by a message with `forkedFrom`
//!   (`isForkedCopy`) are marked `inherited: true`, surviving `CronCreate`
//!   promotion (CC 2.1.330, `3296c5b6`).

use claudius_client::FixedEnv;
use claudius_client::event::ServerEvent;
use claudius_client::loops::{
    LOOP_DEFAULT_MAX_AGE_MS, LOOP_RECURRING_MAX_AGE_MS, ScheduledLoop, ScheduledLoopKind,
    is_forked_copy, loop_ends_at, read_cron_max_age_ms, read_cron_recurring,
};
use claudius_client::state::ChatState;
use serde_json::{Value, json};

const NOW: f64 = 1_763_300_000_000.0;
const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

fn bound() -> (ChatState, FixedEnv) {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("sess-1".into());
    (s, FixedEnv::new(NOW))
}

fn feed(s: &mut ChatState, env: &mut FixedEnv, ev: Value) {
    s.on_message(&ev.to_string(), env);
}

fn assistant_tool_use(uuid: &str, tool_id: &str, name: &str, input: Value, at: f64) -> Value {
    json!({
        "type": "sdk",
        "at": at,
        "message": {
            "type": "assistant",
            "uuid": uuid,
            "message": {
                "id": format!("msg_{uuid}"),
                "content": [{
                    "type": "tool_use",
                    "id": tool_id,
                    "name": name,
                    "input": input,
                }],
            },
        },
    })
}

fn user_tool_result(
    uuid: &str,
    tool_id: &str,
    text: &str,
    tool_use_result: Option<Value>,
    at: f64,
) -> Value {
    let mut msg = json!({
        "type": "user",
        "uuid": uuid,
        "message": {
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": tool_id,
                "content": text,
            }],
        },
    });
    if let Some(tur) = tool_use_result {
        msg["tool_use_result"] = tur;
    }
    json!({
        "type": "sdk",
        "at": at,
        "message": msg,
    })
}

// ---- 1. loop_wakeups_cancelled (CC 2.1.346, abe20e28) ----------------------

#[test]
fn loop_wakeups_cancelled_ends_wakeups_up_to_at_and_leaves_crons_alone() {
    let (mut s, mut env) = bound();
    // Arm a cron and a wake-up at t=1000.
    feed(
        &mut s,
        &mut env,
        assistant_tool_use(
            "a1",
            "toolu_c1",
            "CronCreate",
            json!({ "cron": "*/5 * * * *", "prompt": "check" }),
            1000.0,
        ),
    );
    feed(
        &mut s,
        &mut env,
        assistant_tool_use(
            "a2",
            "toolu_w1",
            "ScheduleWakeup",
            json!({ "delaySeconds": 60, "prompt": "tick 1", "reason": "poll" }),
            1000.0,
        ),
    );
    assert_eq!(s.scheduled_loops["toolu_w1"].cancelled, None);
    assert_eq!(s.scheduled_loops["toolu_c1"].cancelled, None);

    // A cancellation timestamped before the wake-up does NOT cancel it.
    feed(
        &mut s,
        &mut env,
        json!({ "type": "loop_wakeups_cancelled", "at": 999.0, "count": 1 }),
    );
    assert_eq!(s.scheduled_loops["toolu_w1"].cancelled, None);
    assert_eq!(s.scheduled_loops["toolu_c1"].cancelled, None);

    // A cancellation at the exact arming timestamp cancels the wake-up, not the cron.
    feed(
        &mut s,
        &mut env,
        json!({ "type": "loop_wakeups_cancelled", "at": 1000.0, "count": 1 }),
    );
    assert_eq!(s.scheduled_loops["toolu_w1"].cancelled, Some(true));
    assert_eq!(s.scheduled_loops["toolu_c1"].cancelled, None);

    // Arm a newer wake-up at t=2000; replaying the old t=1000 stop must not cancel it.
    feed(
        &mut s,
        &mut env,
        assistant_tool_use(
            "a3",
            "toolu_w2",
            "ScheduleWakeup",
            json!({ "delaySeconds": 30, "prompt": "tick 2" }),
            2000.0,
        ),
    );
    feed(
        &mut s,
        &mut env,
        json!({ "type": "loop_wakeups_cancelled", "at": 1000.0, "count": 1 }),
    );
    assert_eq!(s.scheduled_loops["toolu_w2"].cancelled, None);

    // A cancellation with `type` not first (fallback parser path) or missing `at` cancels all live wake-ups.
    s.on_message(
        r#"{"count":1,"at":null,"type":"loop_wakeups_cancelled"}"#,
        &mut env,
    );
    assert_eq!(s.scheduled_loops["toolu_w2"].cancelled, Some(true));
    assert_eq!(s.scheduled_loops["toolu_c1"].cancelled, None);

    // Value-path `ServerEvent::from_value` also dispatches `loop_wakeups_cancelled`.
    feed(
        &mut s,
        &mut env,
        assistant_tool_use(
            "a4",
            "toolu_w3",
            "ScheduleWakeup",
            json!({ "delaySeconds": 10, "prompt": "tick 3" }),
            3000.0,
        ),
    );
    s.apply(
        ServerEvent::from_value(json!({
            "type": "loop_wakeups_cancelled",
            "at": 3000.0,
            "count": 1,
        })),
        &mut env,
    );
    assert_eq!(s.scheduled_loops["toolu_w3"].cancelled, Some(true));
}

// ---- 2. CronCreate recurring default + readCronRecurring + readCronMaxAgeMs

#[test]
fn read_cron_max_age_ms_and_recurring_match_ts_rules() {
    assert_eq!(LOOP_DEFAULT_MAX_AGE_MS, 7.0 * DAY_MS);
    assert_eq!(LOOP_RECURRING_MAX_AGE_MS, 30.0 * DAY_MS);

    // Structured maxAgeMs wins over text; 0 resolves to the 30-day ceiling.
    assert_eq!(
        read_cron_max_age_ms(
            Some(&json!({ "maxAgeMs": 0 })),
            "Auto-expires after 7 days."
        ),
        Some(LOOP_RECURRING_MAX_AGE_MS)
    );
    assert_eq!(
        read_cron_max_age_ms(
            Some(&json!({ "maxAgeMs": 14.0 * DAY_MS })),
            "Auto-expires after 7 days."
        ),
        Some(14.0 * DAY_MS)
    );
    // Negative or non-numeric maxAgeMs falls back to the text.
    assert_eq!(
        read_cron_max_age_ms(
            Some(&json!({ "maxAgeMs": -5 })),
            "Auto-expires after 30 days."
        ),
        Some(30.0 * DAY_MS)
    );
    assert_eq!(
        read_cron_max_age_ms(
            Some(&json!({ "maxAgeMs": "30" })),
            "auto-expires after 1 day."
        ),
        Some(DAY_MS)
    );
    // 0 days or missing text returns None.
    assert_eq!(
        read_cron_max_age_ms(None, "Auto-expires after 0 days."),
        None
    );
    assert_eq!(read_cron_max_age_ms(None, "Scheduled recurring job"), None);

    // Structured recurring wins over text.
    assert_eq!(
        read_cron_recurring(
            Some(&json!({ "recurring": false })),
            "Scheduled recurring job abc (Every minute)"
        ),
        Some(false)
    );
    assert_eq!(
        read_cron_recurring(
            Some(&json!({ "recurring": true })),
            "Scheduled one-shot task abc (in 5m)"
        ),
        Some(true)
    );
    // Non-boolean structured recurring falls back to text.
    assert_eq!(
        read_cron_recurring(
            Some(&json!({ "recurring": "yes" })),
            "Scheduled recurring job abc (Every minute)"
        ),
        Some(true)
    );
    assert_eq!(
        read_cron_recurring(None, "Scheduled ONE-SHOT TASK abc (in 5m)"),
        Some(false)
    );
    assert_eq!(read_cron_recurring(None, "Created job abc"), None);
}

#[test]
fn cron_create_defaults_recurring_to_true_and_reads_result_max_age_ms() {
    let (mut s, mut env) = bound();

    // Omitted `recurring` defaults to true.
    feed(
        &mut s,
        &mut env,
        assistant_tool_use(
            "a1",
            "toolu_c1",
            "CronCreate",
            json!({ "cron": "*/5 * * * *", "prompt": "poll" }),
            1000.0,
        ),
    );
    assert!(s.scheduled_loops["toolu_c1"].recurring);
    assert_eq!(s.scheduled_loops["toolu_c1"].max_age_ms, None);

    // Result with structured maxAgeMs: 0 -> 30 days.
    feed(
        &mut s,
        &mut env,
        user_tool_result(
            "u1",
            "toolu_c1",
            "Scheduled recurring job job111 (Every 5 minutes). Session-only. Auto-expires after 7 days.",
            Some(json!({ "maxAgeMs": 0, "recurring": true })),
            1005.0,
        ),
    );
    let l1 = &s.scheduled_loops["job111"];
    assert!(l1.recurring);
    assert_eq!(l1.max_age_ms, Some(LOOP_RECURRING_MAX_AGE_MS));
    assert_eq!(loop_ends_at(l1), Some(1000.0 + LOOP_RECURRING_MAX_AGE_MS));

    // Result without structured payload falls back to result text ("Auto-expires after 30 days").
    feed(
        &mut s,
        &mut env,
        assistant_tool_use(
            "a2",
            "toolu_c2",
            "CronCreate",
            json!({ "cron": "0 * * * *", "prompt": "hourly" }),
            2000.0,
        ),
    );
    feed(
        &mut s,
        &mut env,
        user_tool_result(
            "u2",
            "toolu_c2",
            "Scheduled recurring job job222 (Every hour). Auto-expires after 30 days.",
            None,
            2005.0,
        ),
    );
    let l2 = &s.scheduled_loops["job222"];
    assert!(l2.recurring);
    assert_eq!(l2.max_age_ms, Some(30.0 * DAY_MS));

    // One-shot task (via result text overriding omitted recurring): recurring becomes false,
    // maxAgeMs stays None even if tool_use_result had maxAgeMs. It is listed under its own id,
    // where the TS keeps the `tool_use_id` (GF795).
    feed(
        &mut s,
        &mut env,
        assistant_tool_use(
            "a3",
            "toolu_c3",
            "CronCreate",
            json!({ "cron": "0 9 * * *", "prompt": "once" }),
            3000.0,
        ),
    );
    feed(
        &mut s,
        &mut env,
        user_tool_result(
            "u3",
            "toolu_c3",
            "Scheduled one-shot task job333 (At 9:00 AM). Auto-expires after 30 days.",
            Some(json!({ "maxAgeMs": 30.0 * DAY_MS })),
            3005.0,
        ),
    );
    assert!(!s.scheduled_loops.contains_key("toolu_c3"));
    let l3 = &s.scheduled_loops["job333"];
    assert_eq!(l3.human_schedule.as_deref(), Some("At 9:00 AM"));
    assert!(!l3.recurring);
    assert_eq!(l3.max_age_ms, None);
    assert_eq!(loop_ends_at(l3), None);

    // Explicit `recurring: false` on input stays false when result doesn't say otherwise.
    feed(
        &mut s,
        &mut env,
        assistant_tool_use(
            "a4",
            "toolu_c4",
            "CronCreate",
            json!({ "cron": "0 10 * * *", "prompt": "once2", "recurring": false }),
            4000.0,
        ),
    );
    assert!(!s.scheduled_loops["toolu_c4"].recurring);
    feed(
        &mut s,
        &mut env,
        user_tool_result(
            "u4",
            "toolu_c4",
            "Created job job444 (At 10:00 AM).",
            None,
            4005.0,
        ),
    );
    assert!(!s.scheduled_loops["job444"].recurring);
    assert_eq!(s.scheduled_loops["job444"].max_age_ms, None);

    // Recurring cron with no maxAgeMs uses the 7-day default in `loop_ends_at`.
    let old_recurring = ScheduledLoop {
        kind: ScheduledLoopKind::Cron,
        id: "old".into(),
        tool_use_id: "t_old".into(),
        cron: Some("* * * * *".into()),
        human_schedule: None,
        delay_seconds: None,
        prompt: "p".into(),
        reason: None,
        recurring: true,
        durable: false,
        started_at: 5000.0,
        noop: None,
        noop_streak: None,
        next_fire_at: None,
        max_age_ms: None,
        inherited: None,
        cancelled: None,
    };
    assert_eq!(
        loop_ends_at(&old_recurring),
        Some(5000.0 + LOOP_DEFAULT_MAX_AGE_MS)
    );
}

// ---- 3. Forked session inherited loops (CC 2.1.330, 3296c5b6) --------------

#[test]
fn is_forked_copy_checks_object_forked_from() {
    assert!(is_forked_copy(
        &json!({ "forkedFrom": { "sessionId": "src", "messageUuid": "m1" } })
    ));
    assert!(!is_forked_copy(&json!({})));
    assert!(!is_forked_copy(&json!({ "forkedFrom": null })));
    assert!(!is_forked_copy(&json!({ "forkedFrom": "src" })));
    assert!(!is_forked_copy(&json!({ "forkedFrom": true })));
}

#[test]
fn forked_assistant_messages_mark_cron_and_wakeup_inherited_on_fast_and_slow_paths() {
    let (mut s, mut env) = bound();

    // Fast path (`type` first) with `forkedFrom` object -> CronCreate is inherited,
    // and stays inherited after promotion.
    let forked_cron = r#"{"type":"sdk","at":1000,"message":{"type":"assistant","uuid":"a1","forkedFrom":{"sessionId":"orig","messageUuid":"m1"},"message":{"id":"msg_a1","content":[{"type":"tool_use","id":"toolu_fc1","name":"CronCreate","input":{"cron":"*/5 * * * *","prompt":"src cron"}}]}}}"#;
    s.on_message(forked_cron, &mut env);
    assert_eq!(s.scheduled_loops["toolu_fc1"].inherited, Some(true));

    feed(
        &mut s,
        &mut env,
        user_tool_result(
            "u1",
            "toolu_fc1",
            "Scheduled recurring job srcjob1 (Every 5 minutes). Auto-expires after 30 days.",
            None,
            1005.0,
        ),
    );
    assert_eq!(s.scheduled_loops["srcjob1"].inherited, Some(true));
    assert_eq!(s.scheduled_loops["srcjob1"].max_age_ms, Some(30.0 * DAY_MS));

    // Fast path with `forkedFrom` object -> ScheduleWakeup is inherited.
    let forked_wakeup = r#"{"type":"sdk","at":1100,"message":{"type":"assistant","uuid":"a2","forkedFrom":{"sessionId":"orig","messageUuid":"m2"},"message":{"id":"msg_a2","content":[{"type":"tool_use","id":"toolu_fw1","name":"ScheduleWakeup","input":{"delaySeconds":60,"prompt":"src wakeup"}}]}}}"#;
    s.on_message(forked_wakeup, &mut env);
    assert_eq!(s.scheduled_loops["toolu_fw1"].inherited, Some(true));

    // Slow path (`forkedFrom` before `type` so fast_parse bails) -> CronCreate is inherited.
    let slow_forked_cron = r#"{"type":"sdk","at":1200,"message":{"forkedFrom":{"sessionId":"orig","messageUuid":"m3"},"type":"assistant","uuid":"a3","message":{"id":"msg_a3","content":[{"type":"tool_use","id":"toolu_fc2","name":"CronCreate","input":{"cron":"0 * * * *","prompt":"slow src cron"}}]}}}"#;
    s.on_message(slow_forked_cron, &mut env);
    assert_eq!(s.scheduled_loops["toolu_fc2"].inherited, Some(true));

    // The fork's own loops (no `forkedFrom`, or `forkedFrom: null`) are NOT inherited
    // and omit `inherited` from the serialized snapshot.
    let own_cron = r#"{"type":"sdk","at":2000,"message":{"type":"assistant","uuid":"a4","forkedFrom":null,"message":{"id":"msg_a4","content":[{"type":"tool_use","id":"toolu_own1","name":"CronCreate","input":{"cron":"*/10 * * * *","prompt":"own cron"}}]}}}"#;
    s.on_message(own_cron, &mut env);
    assert_eq!(s.scheduled_loops["toolu_own1"].inherited, None);

    let snap = s.snapshot();
    let loops = snap["scheduledLoops"].as_array().unwrap();
    let own_entry = loops.iter().find(|pair| pair[0] == "toolu_own1").unwrap()[1]
        .as_object()
        .unwrap();
    assert!(!own_entry.contains_key("inherited"));
    let src_entry = loops.iter().find(|pair| pair[0] == "srcjob1").unwrap()[1]
        .as_object()
        .unwrap();
    assert_eq!(src_entry.get("inherited"), Some(&json!(true)));
}
