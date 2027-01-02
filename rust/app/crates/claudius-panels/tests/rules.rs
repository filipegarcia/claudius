//! The rail's rules the golden doesn't pin down (U09f: each test kills a
//! mutant that survived `panels_golden` and the unit tests), named after
//! the rule and citing the TS line it mirrors.

use std::collections::HashSet;

use claudius_client::state::{ChatState, GoalState};
use claudius_client::task_status::TaskInfo;
use claudius_client::types::RateLimitInfo;
use claudius_panels::card::{self, CardInput, ContextSummary};
use claudius_panels::rail::{self, Prefs, RailView};
use claudius_panels::todos::{AddForm, FormKey, FormStep};
use claudius_panels::usage::{self, UsageTone};
use claudius_panels::{goal, rows};
use serde_json::{Value, json};

/// A task from a partial row (`taskId` `t1`, running, described `d`).
fn task(v: Value) -> TaskInfo {
    let mut o = json!({ "taskId": "t1", "description": "d", "status": "running" });
    for (k, x) in v.as_object().expect("an object") {
        o[k] = x.clone();
    }
    serde_json::from_value(o).expect("a task")
}

/// `const live = (s) => s === undefined || s * 1000 > nowMs`
/// (usage-windows.ts:93): a window whose reset is exactly now has passed,
/// from an event and from the snapshot alike.
#[test]
fn a_window_resetting_exactly_now_has_passed() {
    let now_ms = 1_795_921_200_000.0;
    let ev = RateLimitInfo {
        status: Some("allowed_warning".into()),
        rate_limit_type: Some("five_hour".into()),
        utilization: Some(0.5),
        resets_at: Some(now_ms / 1000.0),
        ..RateLimitInfo::default()
    };
    assert!(
        usage::collect_usage_windows(&json!(null), std::slice::from_ref(&ev), now_ms).is_empty()
    );
    let later = RateLimitInfo {
        resets_at: Some(now_ms / 1000.0 + 1.0),
        ..ev
    };
    assert_eq!(
        usage::collect_usage_windows(&json!(null), &[later], now_ms).len(),
        1
    );
    // 2026-11-29T03:00:00Z is `now_ms`.
    let plan = |at: &str| {
        json!({
            "rateLimitsAvailable": true,
            "rateLimits": { "sevenDay": { "utilization": 40, "resetsAt": at } },
        })
    };
    assert!(usage::collect_usage_windows(&plan("2026-11-29T03:00:00Z"), &[], now_ms).is_empty());
    assert_eq!(
        usage::collect_usage_windows(&plan("2026-11-29T03:00:01Z"), &[], now_ms).len(),
        1
    );
}

/// `resetsAtSec: resetsAtSec ?? fromEvent?.resetsAtSec`
/// (usage-windows.ts:128): a snapshot window without a reset keeps the
/// one the live event for that window carried.
#[test]
fn a_snapshot_window_without_a_reset_keeps_the_events_reset() {
    let plan = json!({
        "rateLimitsAvailable": true,
        "rateLimits": { "fiveHour": { "utilization": 30, "resetsAt": null } },
    });
    let ev = RateLimitInfo {
        status: Some("allowed".into()),
        rate_limit_type: Some("five_hour".into()),
        utilization: Some(0.2),
        resets_at: Some(2_000_000_000.0),
        ..RateLimitInfo::default()
    };
    let w = usage::collect_usage_windows(&plan, &[ev], 0.0);
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].pct, 30.0, "the snapshot's figure wins");
    assert_eq!(w[0].resets_at_sec, Some(2_000_000_000.0));
    assert_eq!(usage::usage_tone(&w[0], 50.0), UsageTone::Ok);
}

/// `clampPct(pct)` (usage-pct.ts:16): "Non-finite input reads as 0",
/// Infinity included; else 0 to 100.
#[test]
fn a_non_finite_percent_displays_as_zero() {
    assert_eq!(usage::clamp_pct(f64::NAN), 0.0);
    assert_eq!(usage::clamp_pct(f64::INFINITY), 0.0);
    assert_eq!(usage::clamp_pct(f64::NEG_INFINITY), 0.0);
    assert_eq!(usage::clamp_pct(112.4), 100.0);
    assert_eq!(usage::clamp_pct(-3.0), 0.0);
}

/// `t.spawnDepth != null && t.spawnDepth >= 2` badges a nested subagent
/// `L<depth>`, titled `depth-${t.spawnDepth - 1}`
/// (BackgroundTasksPanel.tsx:726-732): a top-level spawn (1) isn't.
#[test]
fn a_nested_subagent_is_badged_from_depth_two() {
    let nesting = |v: Value| rows::task_row(&task(v), true, 0.0).nesting;
    assert_eq!(nesting(json!({})), None);
    assert_eq!(nesting(json!({ "spawnDepth": 1 })), None);
    assert_eq!(
        nesting(json!({ "spawnDepth": 2 })),
        Some((
            "L2".to_owned(),
            "Nested subagent \u{2014} spawned from inside a depth-1 agent".to_owned()
        ))
    );
    assert_eq!(
        nesting(json!({ "spawnDepth": 3 })).map(|n| n.0),
        Some("L3".to_owned())
    );
}

/// `t.summary && t.summary !== t.description` (BackgroundTasksPanel.tsx:761):
/// the live summary shows only when it says something new.
#[test]
fn a_summary_that_repeats_the_description_is_not_shown() {
    let summary = |v: Value| rows::task_row(&task(v), true, 0.0).summary;
    assert_eq!(summary(json!({ "summary": "d" })), None);
    assert_eq!(summary(json!({ "summary": "" })), None);
    assert_eq!(
        summary(json!({ "summary": "reading files" })).as_deref(),
        Some("reading files")
    );
}

/// The stats line (BackgroundTasksPanel.tsx:779-786): the friendly model,
/// `totalTokens.toLocaleString()` tokens, the tool count, the last tool.
#[test]
fn a_task_rows_stats_read_as_the_panel_prints_them() {
    let r = rows::task_row(
        &task(json!({
            "model": "claude-opus-4-5", "totalTokens": 12345, "toolUses": 7,
            "lastToolName": "Grep", "outputFile": "/tmp/out.txt",
        })),
        true,
        0.0,
    );
    assert_eq!(r.model.as_deref(), Some("Opus 4.5"));
    assert_eq!(r.tokens.as_deref(), Some("12,345 tok"));
    assert_eq!(r.tools.as_deref(), Some("7 tools"));
    assert_eq!(r.last_tool.as_deref(), Some("\u{b7} Grep"));
    assert_eq!(r.output_file.as_deref(), Some("/tmp/out.txt"));
}

fn bash(v: Value) -> claudius_client::types::BackgroundBash {
    let mut o = json!({ "toolUseId": "tu1", "command": "npm run dev", "startedAt": 10_000 });
    for (k, x) in v.as_object().expect("an object") {
        o[k] = x.clone();
    }
    serde_json::from_value(o).expect("a shell")
}

/// BackgroundBashes.tsx:37-71: the uptime never reads negative
/// (`Math.max(0, …)`); the timed-out badge (its seconds `Math.round`ed)
/// and "ends with the agent" show only on a live shell; a killed one reads
/// `killed`.
#[test]
fn a_shells_badges_show_only_while_it_lives() {
    let live = bash(json!({ "timedOutAfterMs": 119_600, "endsWithAgentFinalResponse": true }));
    let r = rows::bash_row(&live, None, 5_000.0);
    assert_eq!(r.right, "0s", "a clock behind the start reads 0s");
    assert_eq!(
        r.timed_out.as_deref(),
        Some("Auto-backgrounded after hitting its 120s timeout")
    );
    assert!(r.ends_with_agent);
    assert_eq!(rows::bash_row(&live, None, 75_000.0).right, "1m 5s");
    let killed = bash(json!({
        "killed": true, "timedOutAfterMs": 120_000, "endsWithAgentFinalResponse": true,
    }));
    let r = rows::bash_row(&killed, Some("t9".into()), 75_000.0);
    assert_eq!(r.right, "killed");
    assert_eq!(r.timed_out, None);
    assert!(!r.ends_with_agent);
    assert_eq!(r.stop_task_id.as_deref(), Some("t9"));
}

fn tool(v: Value) -> claudius_client::idle_reconcile::ToolHistoryEntry {
    let mut o = json!({ "toolUseId": "tu1", "toolName": "Read", "startedAt": 1_000 });
    for (k, x) in v.as_object().expect("an object") {
        o[k] = x.clone();
    }
    serde_json::from_value(o).expect("a tool entry")
}

/// The Tools rows (BackgroundTasksPanel.tsx:851-923).
#[test]
fn a_tool_rows_time_state_and_lines_follow_the_panel() {
    // `e.done && e.endedAt ? (endedAt - startedAt) / 1000 : live?.elapsedSeconds`:
    // an end stamp on a call not done yet doesn't count.
    let running = tool(json!({ "endedAt": 4_000, "primaryArg": "/src/main.rs" }));
    assert_eq!(rows::tool_row(&running, None, false).elapsed, None);
    // GF103: while it runs, what the CLI says it does, then the argument.
    let call = tool(json!({ "primaryArg": "bun test" }));
    let live = serde_json::from_value(json!({
        "toolUseId": "t", "toolName": "Bash", "description": "Run tests",
    }))
    .unwrap();
    assert_eq!(
        rows::tool_row(&call, Some(&live), false).title.as_deref(),
        Some("Run tests \u{b7} bun test")
    );
    let done = tool(json!({ "endedAt": 4_000, "done": true }));
    assert_eq!(
        rows::tool_row(&done, None, false).elapsed.as_deref(),
        Some("3s")
    );
    // `notRun = e.isError && e.notRun === true`: without the error it's a
    // plain finished call.
    let odd = tool(json!({ "done": true, "notRun": true }));
    let r = rows::tool_row(&odd, None, false);
    assert!(!r.not_run && !r.dim);
    assert_eq!(r.status_icon, "Check");
    // Not run: the title names why, then the argument (`rejected`: CC 2.1.323).
    let not_run =
        tool(json!({ "done": true, "isError": true, "notRun": true, "primaryArg": "rm -rf x" }));
    let r = rows::tool_row(&not_run, None, false);
    assert!(r.not_run && r.dim);
    assert_eq!(r.status_icon, "MinusCircle");
    assert_eq!(
        r.title.as_deref(),
        Some("Not run \u{2014} auto mode's check had no usable answer \u{b7} rm -rf x")
    );
    let rejected = tool(json!({
        "done": true, "isError": true, "notRun": true, "rejected": true, "primaryArg": "rm -rf x",
    }));
    assert_eq!(
        rows::tool_row(&rejected, None, false).title.as_deref(),
        Some("Not run \u{b7} rejected \u{b7} rm -rf x")
    );
    // A running call spins, unless the stream is reconnecting (`text-sky-400/50`).
    let r = rows::tool_row(&running, None, false);
    assert!(r.spinning);
    let r2 = rows::tool_row(&running, None, true);
    assert!(!r2.spinning);
    assert_ne!(r.icon_ink, r2.icon_ink);
    // The argument is the basename for a file tool.
    assert_eq!(r.arg.as_deref(), Some("main.rs"));
    // `via subagent ${parentToolUseId.slice(0, 8)}…`.
    let child = tool(json!({ "parentToolUseId": "toolu_0123456789" }));
    assert_eq!(
        rows::tool_row(&child, None, false).via.as_deref(),
        Some("via subagent toolu_01\u{2026}")
    );
}

/// A thinking row (BackgroundTasksPanel.tsx:880-906): no argument and no
/// title, the brain glyph, and `~1.0k tok` from 1000 estimated tokens up.
#[test]
fn a_thinking_row_shows_its_estimate_not_an_argument() {
    let think = |n: f64| {
        tool(json!({
            "toolName": "Thinking", "kind": "thinking", "primaryArg": "x",
            "estimatedThinkingTokens": n,
        }))
    };
    let r = rows::tool_row(&think(1000.0), None, false);
    assert_eq!(r.kind_icon, "Brain");
    assert_eq!(r.arg, None);
    assert_eq!(r.title, None);
    assert_eq!(r.thinking_tokens.as_deref(), Some("~1.0k tok"));
    assert_eq!(
        rows::tool_row(&think(999.0), None, false)
            .thinking_tokens
            .as_deref(),
        Some("~999 tok")
    );
}

fn edit(v: Value) -> claudius_client::user_events::RecentEdit {
    let mut o = json!({
        "toolUseId": "tu1", "toolName": "Edit", "filePath": "/repo/src/lib.rs", "startedAt": 1,
    });
    for (k, x) in v.as_object().expect("an object") {
        o[k] = x.clone();
    }
    serde_json::from_value(o).expect("an edit")
}

/// RecentEdits.tsx:14-36: the file's last path segment, `multi` for a
/// MultiEdit (else the tool in lower case), and the not-run title only
/// for an errored call (`rejected`: CC 2.1.323).
#[test]
fn a_recent_edit_reads_as_the_widget_prints_it() {
    let r = rows::edit_row(&edit(json!({ "done": true })));
    assert_eq!(r.file_name, "lib.rs");
    assert_eq!(r.tag, "edit");
    assert_eq!(r.title, "/repo/src/lib.rs");
    assert_eq!(
        rows::edit_row(&edit(json!({ "toolName": "MultiEdit" }))).tag,
        "multi"
    );
    assert_eq!(
        rows::edit_row(&edit(json!({ "toolName": "Write" }))).tag,
        "write"
    );
    let odd = rows::edit_row(&edit(json!({ "done": true, "notRun": true })));
    assert!(!odd.dim);
    assert_eq!(odd.title, "/repo/src/lib.rs");
    let not_run = rows::edit_row(&edit(json!({ "isError": true, "notRun": true })));
    assert!(not_run.dim);
    assert_eq!(
        not_run.title,
        "/repo/src/lib.rs \u{2014} not run (auto mode's check had no usable answer)"
    );
    let rejected = rows::edit_row(&edit(
        json!({ "isError": true, "notRun": true, "rejected": true }),
    ));
    assert_eq!(
        rejected.title,
        "/repo/src/lib.rs \u{2014} not run \u{b7} rejected"
    );
}

fn sched(v: Value) -> claudius_client::loops::ScheduledLoop {
    let mut o = json!({
        "kind": "cron", "id": "l1", "toolUseId": "tu", "cron": null, "humanSchedule": null,
        "delaySeconds": null, "prompt": "p", "recurring": false, "durable": false, "startedAt": 0,
    });
    for (k, x) in v.as_object().expect("an object") {
        o[k] = x.clone();
    }
    serde_json::from_value(o).expect("a loop")
}

fn loop_row(v: Value, cancelling: &[&str], now: f64) -> rows::LoopRow {
    let set: std::collections::HashSet<String> =
        cancelling.iter().map(|s| (*s).to_owned()).collect();
    rows::loop_row(&sched(v), true, &set, now, &chrono::Utc)
}

/// ScheduledLoops.tsx:50-189.
#[test]
fn a_scheduled_loops_row_follows_the_widget() {
    // A wake-up due exactly now: `remaining <= 0` reads "due now".
    let w = json!({ "kind": "wakeup", "delaySeconds": 60 });
    assert_eq!(loop_row(w.clone(), &[], 60_000.0).cadence, "due now");
    assert_eq!(loop_row(w.clone(), &[], 59_000.0).cadence, "fires in 1s");
    // `humanSchedule ?? cron ?? "scheduled"`.
    assert_eq!(
        loop_row(json!({ "cron": "*/5 * * * *" }), &[], 0.0).cadence,
        "*/5 * * * *"
    );
    // The raw cron shows beside a human schedule only (:186).
    let both = json!({ "cron": "*/5 * * * *", "humanSchedule": "Every 5 minutes" });
    assert_eq!(
        loop_row(both.clone(), &[], 0.0).cron.as_deref(),
        Some("*/5 * * * *")
    );
    assert_eq!(
        loop_row(json!({ "cron": "*/5 * * * *" }), &[], 0.0).cron,
        None
    );
    // `recurring` is a cron's badge (:85).
    assert!(loop_row(json!({ "recurring": true }), &[], 0.0).recurring);
    assert!(!loop_row(json!({ "kind": "wakeup", "recurring": true }), &[], 0.0).recurring);
    // The next fire (:93-102): a cron's, ahead of now, not muted.
    let next = json!({ "nextFireAt": 1_795_921_200_000_i64 });
    let r = loop_row(next.clone(), &[], 1_795_921_080_000.0);
    assert_eq!(
        r.next_fire,
        Some((
            "next in 2m".to_owned(),
            "Next run 11/29/2026, 3:00:00 AM".to_owned()
        ))
    );
    assert_eq!(loop_row(next, &["l1"], 1_795_921_080_000.0).next_fire, None);
    // `toLocaleString()` in en-US doesn't pad the month and the day.
    let r = loop_row(
        json!({ "nextFireAt": 1_799_118_000_000_i64 }),
        &[],
        1_799_117_880_000.0,
    );
    assert_eq!(
        r.next_fire.map(|(_, title)| title).as_deref(),
        Some("Next run 1/5/2027, 3:00:00 AM")
    );
    // A quiet hold, `×N` only for a streak past one (:121).
    assert_eq!(
        loop_row(json!({ "noop": true, "noopStreak": 1 }), &[], 0.0)
            .noop
            .as_deref(),
        Some("quiet hold")
    );
    assert_eq!(
        loop_row(json!({ "noop": true, "noopStreak": 3 }), &[], 0.0)
            .noop
            .as_deref(),
        Some("quiet hold \u{d7}3")
    );
    // Cancelling: no X, "cancelling…", muted; cancelled wins the label (:127, :175).
    let r = loop_row(json!({}), &["l1"], 0.0);
    assert_eq!(r.cancel, None);
    assert_eq!(r.state, Some("cancelling\u{2026}"));
    assert_eq!(
        r.look,
        loop_row(json!({ "cancelled": true }), &[], 0.0).look
    );
    assert_ne!(r.look, loop_row(json!({}), &[], 0.0).look);
    assert_eq!(
        loop_row(json!({ "cancelled": true }), &["l1"], 0.0).state,
        Some("cancelled")
    );
    assert!(loop_row(json!({}), &[], 0.0).cancel.is_some());
    // The prompt's first line, trimmed first (:74).
    assert_eq!(
        loop_row(
            json!({ "prompt": "\n  check the build\nthen report" }),
            &[],
            0.0
        )
        .prompt_preview
        .as_deref(),
        Some("check the build")
    );
}

/// An earlier subagent's Open button needs its transcript's tool-use id.
#[test]
fn an_earlier_subagent_opens_only_with_a_tool_use_id() {
    let done = |v: Value| {
        let mut t = task(v);
        t.status = "completed".into();
        rows::earlier_row(&t)
    };
    assert_eq!(done(json!({ "toolUseId": "" })).open, None);
    assert_eq!(
        done(json!({ "toolUseId": "tu7" })).open.as_deref(),
        Some("tu7")
    );
}

fn plan(five: f64, week: f64, opus: f64) -> Value {
    json!({
        "rateLimitsAvailable": true,
        "subscriptionType": "max",
        "rateLimits": {
            "fiveHour": { "utilization": five, "resetsAt": null },
            "sevenDay": { "utilization": week, "resetsAt": null },
            "sevenDayOpus": { "utilization": opus, "resetsAt": null },
        },
    })
}

fn card(plan: &Value, model: &str, effort: &str, collapsed: bool) -> usage::PlanCard {
    usage::plan_card(
        &usage::PlanInput {
            plan_usage: plan,
            events: &[],
            model: Some(model),
            effort,
            threshold_pct: 50.0,
            collapsed,
            filter_now_ms: 0.0,
            now_ms: 0.0,
        },
        &chrono::Utc,
    )
    .expect("a card")
}

/// The minimized row lists the first two windows (`windows.slice(0, 2)`,
/// PlanUsageCard.tsx:202); its tone is still the worst of all of them.
#[test]
fn the_minimized_usage_row_lists_two_windows() {
    let usage::PlanCard::Collapsed { shown, worst, .. } =
        card(&plan(10.0, 20.0, 70.0), "opus", "high", true)
    else {
        panic!("collapsed");
    };
    assert_eq!(
        shown.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(),
        ["5-hour", "Weekly"]
    );
    assert_eq!(worst, UsageTone::Warning);
}

/// "Slow your burn" (PlanUsageCard.tsx:254-257): the Sonnet and effort
/// levers only on a hot card (`worst !== "ok"`), Sonnet for an Opus model,
/// effort for high / xhigh / max (`HIGH_EFFORT_LEVELS`, :37); the
/// threshold link on a warning only.
#[test]
fn the_burn_levers_show_on_a_hot_card() {
    let levers = |p: &Value, model: &str, effort: &str| match card(p, model, effort, false) {
        usage::PlanCard::Open {
            sonnet,
            effort,
            threshold,
            ..
        } => (sonnet, effort, threshold),
        usage::PlanCard::Collapsed { .. } => panic!("open"),
    };
    let calm = plan(10.0, 20.0, 30.0);
    assert_eq!(
        levers(&calm, "claude-opus-4-5", "max"),
        (false, false, false)
    );
    let warm = plan(10.0, 60.0, 30.0);
    assert_eq!(
        levers(&warm, "claude-opus-4-5", "xhigh"),
        (true, true, true)
    );
    assert_eq!(
        levers(&warm, "claude-sonnet-4-5", "max"),
        (false, true, true)
    );
    assert_eq!(levers(&warm, "Claude-OPUS", "medium"), (true, false, true));
    let hit = plan(10.0, 100.0, 30.0);
    assert_eq!(levers(&hit, "claude-opus-4-5", "high"), (true, true, false));
}

fn card_input() -> CardInput {
    CardInput {
        effort: "auto".into(),
        permission_mode: "default".into(),
        ..CardInput::default()
    }
}

/// The advisor pill's title is `Advisor: ${raw ?? label}`
/// (SessionCard.tsx:444): the raw model id, its label on the pill.
#[test]
fn the_advisor_pill_is_titled_with_the_raw_model() {
    let mut i = card_input();
    i.advisor_model = Some("claude-opus-4-8".into());
    assert_eq!(
        card::card(&i, None, 0.0).advisor,
        Some(("opus 4.8".to_owned(), "Advisor: claude-opus-4-8".to_owned()))
    );
}

/// ContextBar.tsx:22-56: red past 95 %, amber past 80, the accent past
/// 50, else muted (each bound exclusive); the fill 2 to 100 % wide; the
/// label `toFixed(0)`, the title `toFixed(1)` with grouped token counts.
#[test]
fn the_context_bar_follows_its_thresholds() {
    let bar = |pct: f64| {
        card::context_bar(Some(&ContextSummary {
            percentage: pct,
            total_tokens: Some(1234.0),
            max_tokens: Some(200_000.0),
        }))
    };
    let fill = |pct: f64| bar(pct).fill;
    assert_eq!(fill(95.0), fill(81.0));
    assert_ne!(fill(95.5), fill(95.0));
    assert_eq!(fill(80.0), fill(51.0));
    assert_ne!(fill(80.5), fill(80.0));
    assert_eq!(fill(50.0), fill(10.0));
    assert_ne!(fill(50.5), fill(50.0));
    assert_eq!(bar(0.5).width_pct, 2.0);
    assert_eq!(bar(140.0).width_pct, 100.0);
    let b = bar(62.64);
    assert_eq!(b.label, "63%");
    assert_eq!(b.title, "1,234 / 200,000 tokens (62.6%)");
    let none = card::context_bar(None);
    assert_eq!(none.label, "\u{2014}");
    assert_eq!(none.title, "Context usage \u{2014} measuring\u{2026}");
}

/// TokenMeter.tsx:9-16: in, out, cache (`cacheReadInputTokens`), cost.
#[test]
fn the_token_tiles_read_the_usage() {
    let tiles = card::token_tiles(&json!({
        "inputTokens": 1200, "outputTokens": 5, "cacheReadInputTokens": 34567,
        "cacheCreationInputTokens": 9, "totalCostUsd": 0.5,
    }));
    assert_eq!(
        tiles.map(|(_, v)| v),
        ["1.2k", "5", "35k", "$0.500"].map(str::to_owned)
    );
}

/// The bar's fill is `Math.min(100, Math.max(2, w.pct))` wide
/// (PlanUsageCard.tsx:146), off the raw figure.
#[test]
fn a_usage_bar_is_at_least_two_percent_wide() {
    let usage::PlanCard::Open { rows, .. } = card(&plan(0.0, 140.0, 30.0), "opus", "auto", false)
    else {
        panic!("open");
    };
    assert_eq!(
        rows.iter().map(|r| r.bar_pct).collect::<Vec<_>>(),
        [2.0, 100.0, 30.0]
    );
}

/// A stale snapshot (PlanUsageCard.tsx:197): the minimized row's title adds
/// "(last known values)" (:224) and the open card says `as of <time>`
/// from `fetchedAt` (:280-289); a fresh one says neither.
#[test]
fn a_stale_snapshot_says_its_values_are_the_last_known() {
    let mut p = plan(10.0, 60.0, 30.0);
    let usage::PlanCard::Collapsed { title, stale, .. } = card(&p, "opus", "auto", true) else {
        panic!("collapsed");
    };
    assert!(!stale);
    assert!(!title.contains("last known"), "{title}");
    let usage::PlanCard::Open {
        as_of,
        subscription,
        ..
    } = card(&p, "opus", "auto", false)
    else {
        panic!("open");
    };
    assert_eq!(as_of, None);
    assert_eq!(subscription.as_deref(), Some("Max"));
    p["stale"] = json!(true);
    p["fetchedAt"] = json!("2026-11-29T15:04:00Z");
    let usage::PlanCard::Collapsed { title, stale, .. } = card(&p, "opus", "auto", true) else {
        panic!("collapsed");
    };
    assert!(stale);
    assert_eq!(
        title,
        "5-hour limit: 10% used\nWeekly limit: 60% used\nWeekly Opus limit: 30% used\n(last known values)\n\nClick to expand"
    );
    let usage::PlanCard::Open { as_of, .. } = card(&p, "opus", "auto", false) else {
        panic!("open");
    };
    assert_eq!(as_of.as_deref(), Some("as of 3:04 PM"));
}

/// `isoToSec(iso)` (usage-windows.ts:72-76): whole seconds,
/// `Math.floor(ms / 1000)`; none for a falsy or unparsable string.
#[test]
fn a_snapshot_reset_reads_as_whole_seconds() {
    assert_eq!(
        usage::iso_to_sec(Some(&json!("2026-11-29T03:00:00.900Z"))),
        Some(1_795_921_200.0)
    );
    assert_eq!(usage::iso_to_sec(Some(&json!(""))), None);
    assert_eq!(usage::iso_to_sec(Some(&json!("soon"))), None);
    assert_eq!(usage::iso_to_sec(None), None);
}

/// The goal row draws when there's a goal or its prompt isn't hidden
/// (`goalRowBelow={Boolean(session.goal) || !goalBannerHidden}`,
/// ChatSurface.tsx:2534); the editor draws whatever the setting.
#[test]
fn the_goal_row_shows_unless_only_a_hidden_prompt_is_left() {
    let g = GoalState {
        text: json!("Ship"),
        achieved: false,
        summary: Value::Null,
        set_at: Value::Null,
        achieved_at: Value::Null,
        ended_by: None,
    };
    assert!(!goal::row_shows(None, false, true));
    assert!(goal::row_shows(None, false, false));
    assert!(goal::row_shows(Some(&g), false, true));
    assert!(goal::row_shows(None, true, true));
}

/// The rail of `s` at `NOW` (no prefs, no form, unbound card).
fn rail_of(s: &ChatState) -> rail::RailModel {
    const NOW: f64 = 1_795_683_600_000.0;
    let (prefs, cancelling) = (Prefs::new(), HashSet::new());
    let v = RailView {
        prefs: &prefs,
        now: NOW,
        usage_now: NOW,
        add_open: false,
        cancelling: &cancelling,
        bound_at: None,
        context: None,
    };
    rail::rail(s, v, &chrono::Utc)
}

fn header(s: &ChatState) -> rail::Header {
    rail_of(s).header
}

/// The Activity header (BackgroundTasksPanel.tsx:524-545): "Reconnecting…"
/// only while busy (`busy && disconnected`), else "Starting…" before the
/// session is ready and "Working…" after (`!ready ? "Starting…" :
/// "Working…"`); Stop all only on a bound session (`sessionId &&
/// stoppableTaskIds.size > 0`, :559).
#[test]
fn the_activity_header_follows_the_turn_the_stream_and_the_session() {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.ready = true;
    s.stream_status = "reconnecting";
    let h = header(&s);
    assert!(!h.busy && !h.disconnected && h.working.is_none());

    s.pending = true;
    let h = header(&s);
    assert!(h.busy && h.disconnected && h.working.is_none());

    s.stream_status = "live";
    assert_eq!(header(&s).working, Some("Working\u{2026}"));
    s.ready = false;
    assert_eq!(header(&s).working, Some("Starting\u{2026}"));

    s.ready = true;
    s.pending = false;
    s.tasks.insert(
        "a1".into(),
        task(json!({ "taskId": "a1", "taskType": "local_agent", "startedAt": 1.0 })),
    );
    assert_eq!(header(&s).stop_all, Some(1));
    s.session_id = None;
    assert_eq!(header(&s).stop_all, None);
}

/// Backspace on an empty row removes it only while another is left
/// (`rows[idx] === "" && rows.length > 1`, AddTodosForm.tsx:90): on the
/// only row it does nothing.
#[test]
fn backspace_on_the_only_empty_row_does_nothing() {
    let mut f = AddForm::default();
    assert_eq!(f.key(0, FormKey::Backspace), FormStep::Nothing);
    assert_eq!(f.rows, vec![String::new()]);
    f.add_row();
    assert_eq!(f.key(1, FormKey::Backspace), FormStep::Focus(0));
    assert_eq!(f.rows.len(), 1);
}

/// A shell is stopped through its task only when that task has an id
/// (`const id = taskByToolUseId.get(b.toolUseId)?.taskId; if (id)
/// ids.add(id);`, task-status.ts:297-298).
#[test]
fn a_shell_whose_task_has_no_id_is_not_stopped() {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.ready = true;
    s.background_bashes
        .insert("tb1".into(), bash(json!({ "toolUseId": "tb1" })));
    s.tasks.insert(
        "x".into(),
        task(json!({ "taskId": "", "taskType": "local_bash", "toolUseId": "tb1" })),
    );
    let m = rail_of(&s);
    assert!(m.stoppable.is_empty());
    assert_eq!(m.header.stop_all, None);
    s.tasks.get_mut("x").unwrap().task_id = "b1".into();
    assert_eq!(rail_of(&s).stoppable, vec!["b1".to_owned()]);
}

/// The running cue's label counts the work (`${runningBg} background
/// ${runningBg === 1 ? "task" : "tasks"} running \u{2014} show them`,
/// BackgroundTasksPanel.tsx:552).
#[test]
fn the_running_cue_says_task_for_one_and_tasks_for_more() {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.ready = true;
    for (i, id) in ["a1", "a2"].iter().enumerate() {
        s.tasks.insert(
            (*id).into(),
            task(json!({ "taskId": id, "taskType": "local_agent", "startedAt": 1.0 + i as f64 })),
        );
        let cue = header(&s).running.expect("the cue");
        let want = if i == 0 { "task" } else { "tasks" };
        assert_eq!(
            cue.aria,
            format!("{} background {want} running \u{2014} show them", i + 1)
        );
    }
}

/// The Tools list shows the 30 latest calls (`toolHistory.slice(0, 30)`,
/// BackgroundTasksPanel.tsx:328) and Recent edits the 5 latest
/// (`items.slice(0, max)`, `max = 5`, RecentEdits.tsx:6-7).
#[test]
fn the_tools_list_keeps_thirty_rows_and_the_edits_five() {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.ready = true;
    for i in 0..31 {
        s.tool_history.push(tool(
            json!({ "toolUseId": format!("tu{i}"), "endedAt": 2_000, "done": true }),
        ));
    }
    for i in 0..6 {
        s.recent_edits
            .push(edit(json!({ "toolUseId": format!("e{i}"), "done": true })));
    }
    let m = rail_of(&s);
    assert_eq!(m.tools.body.len(), 30);
    assert_eq!(m.edits.expect("the edits").body.len(), 5);
}

/// `if (t.toolUseId) taskByToolUseId.set(t.toolUseId, t)`
/// (BackgroundTasksPanel.tsx:335-337): the latest task with a shell's
/// tool-use id is the one that stops it, and a task without one matches
/// no shell (an ended one doesn't hide a shell with an empty id).
#[test]
fn a_shell_maps_to_the_latest_task_with_its_tool_use_id() {
    use claudius_panels::tasks::Lists;
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.ready = true;
    for id in ["b-old", "b-new"] {
        s.tasks.insert(
            id.into(),
            task(json!({ "taskId": id, "taskType": "local_bash", "toolUseId": "tb1" })),
        );
    }
    assert_eq!(
        Lists::stop_task_for_bash(&s.tasks, "tb1").as_deref(),
        Some("b-new")
    );

    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.ready = true;
    s.background_bashes
        .insert(String::new(), bash(json!({ "toolUseId": "" })));
    s.tasks.insert(
        "x".into(),
        task(json!({ "taskId": "x", "taskType": "local_bash", "toolUseId": "", "status": "completed" })),
    );
    let running = rail_of(&s).running.expect("the shell runs");
    assert_eq!(running.body.bashes.len(), 1);
}

/// The history group's divider draws when any of its sections has rows
/// (`recentEdits.length > 0 || recent.length > 0 ||
/// earlierSubagents.length > 0`, BackgroundTasksPanel.tsx:1007): an ended
/// process alone is enough.
#[test]
fn an_ended_process_alone_opens_the_history_group() {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.ready = true;
    assert!(!rail_of(&s).history);
    s.tasks.insert(
        "b1".into(),
        task(json!({ "taskId": "b1", "taskType": "local_bash", "status": "completed" })),
    );
    let m = rail_of(&s);
    assert!(m.recent.is_some() && m.earlier.is_none() && m.edits.is_none());
    assert!(m.history);
    // An earlier subagent alone, too.
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.tasks.insert(
        "a1".into(),
        task(json!({ "taskId": "a1", "taskType": "local_agent", "status": "completed" })),
    );
    let m = rail_of(&s);
    assert!(m.earlier.is_some() && m.recent.is_none() && m.edits.is_none());
    assert!(m.history);
}

/// The Tools badge counts the calls still running
/// (`toolHistory.filter((e) => !e.done).length`, BackgroundTasksPanel.tsx:327,
/// shown as `(${runningCount} running · ${toolHistory.length})`, :834).
#[test]
fn the_tools_badge_counts_the_calls_not_done() {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.tool_history = vec![
        tool(json!({ "toolUseId": "tu1" })),
        tool(json!({ "toolUseId": "tu2", "endedAt": 2_000, "done": true })),
    ];
    assert_eq!(
        rail_of(&s).tools.badge.as_deref(),
        Some("(1 running \u{b7} 2)")
    );
}

/// What the session card reads off the chat: the effort the hook seeds
/// until a level is known (`useState<..>("auto")`, use-session.ts:1613),
/// the turns from the assistant messages
/// (`session.messages.filter((m) => m.role === "assistant").length`,
/// ChatSurface.tsx:2957) and the first waiting permission
/// (`pendingPermissions[0] ?? null`, use-session.ts:1104).
#[test]
fn the_card_reads_the_seeded_effort_the_assistant_turns_and_the_first_permission() {
    use claudius_client::state::Prompt;
    use claudius_client::types::{DisplayMessage, Role};
    use std::sync::Arc;
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("s1".into());
    s.effort = Value::Null;
    assert_eq!(rail::card_input(&s).effort, "auto");

    for (i, role) in [Role::User, Role::Assistant, Role::User, Role::Assistant]
        .into_iter()
        .enumerate()
    {
        s.messages
            .push(Arc::new(DisplayMessage::new(format!("m{i}"), role, vec![])));
    }
    assert_eq!(rail::card_input(&s).historical_turn_count, 2);

    s.pending_permissions = vec![
        Prompt(json!({ "requestId": "r1", "toolName": "Bash" })),
        Prompt(json!({ "requestId": "r2", "toolName": "Write" })),
    ];
    assert_eq!(rail_of(&s).permission.map(|p| p.tool), Some("Bash".into()));

    // An action auto mode blocked isn't waited on (CC 2.1.347); a prompt
    // that is comes first.
    s.pending_permissions = vec![Prompt(
        json!({ "requestId": "r1", "toolName": "Bash", "nonBlocking": true }),
    )];
    let p = rail_of(&s).permission.expect("the blocked action");
    assert_eq!(p.label(), "Auto mode blocked an action \u{2014} review");
    s.pending_permissions
        .push(Prompt(json!({ "requestId": "r2", "toolName": "Write" })));
    let p = rail_of(&s).permission.expect("the prompt");
    assert_eq!(p.tool, "Write");
    assert_eq!(p.label(), "Waiting on your approval \u{2014} open prompt");
}

/// CC 2.1.345 / CC 2.1.34x: running subagent Message action + honest foreground tooltip.
#[test]
fn message_task_mode_and_titles_distinguish_background_foreground_and_finished() {
    use claudius_panels::tasks::{MessageTaskMode, message_task_mode, message_task_title};

    let bg = task(json!({
        "taskId": "a1",
        "taskType": "local_agent",
        "status": "running",
        "isBackgrounded": true
    }));
    assert_eq!(message_task_mode(&bg), Some(MessageTaskMode::Running));
    assert_eq!(
        rows::task_row(&bg, true, 0.0).message,
        Some(MessageTaskMode::Running)
    );
    assert!(message_task_title(MessageTaskMode::Running).contains("background subagent"));

    let fg = task(json!({
        "taskId": "a2",
        "taskType": "local_agent",
        "status": "running",
        "isBackgrounded": false
    }));
    assert_eq!(message_task_mode(&fg), Some(MessageTaskMode::Foreground));
    assert_eq!(
        rows::task_row(&fg, true, 0.0).message,
        Some(MessageTaskMode::Foreground)
    );
    assert!(message_task_title(MessageTaskMode::Foreground).contains("Send now (Ctrl+Enter)"));

    let done = task(json!({
        "taskId": "a3",
        "taskType": "local_agent",
        "status": "completed"
    }));
    assert_eq!(message_task_mode(&done), Some(MessageTaskMode::Finished));
    assert!(
        message_task_title(MessageTaskMode::Finished).contains("continues from where it stopped")
    );

    // Non-local_agent, housekeeping (skipTranscript), and paused tasks are not messageable.
    assert_eq!(
        message_task_mode(&task(
            json!({ "taskType": "local_bash", "status": "running" })
        )),
        None
    );
    assert_eq!(
        message_task_mode(&task(
            json!({ "taskType": "local_agent", "status": "running", "skipTranscript": true })
        )),
        None
    );
    assert_eq!(
        message_task_mode(&task(
            json!({ "taskType": "local_agent", "status": "paused" })
        )),
        None
    );
}

/// CC 2.1.330 / SDK 0.3.332: recurring loops show 30-day end time, and
/// inherited loops from a forked session show "original session" muted with no X.
#[test]
fn recurring_loop_ends_and_inherited_fork_loop_rows() {
    // 2026-11-26T00:00:00Z = 1_795_651_200_000 ms; + 30 days = 2026-12-26T00:00:00Z
    let start = 1_795_651_200_000.0;
    let thirty_days = 30.0 * 24.0 * 60.0 * 60.0 * 1000.0;
    let r = loop_row(
        json!({
            "kind": "cron",
            "recurring": true,
            "startedAt": start,
            "maxAgeMs": thirty_days,
        }),
        &[],
        start + 60_000.0,
    );
    assert_eq!(
        r.ends.as_ref().map(|(t, _)| t.as_str()),
        Some("ends Dec 26")
    );
    assert!(r.cancel.is_some());
    assert!(!r.inherited);

    // Once past endsAt: muted, no X, "ended Dec 26".
    let ended = loop_row(
        json!({
            "kind": "cron",
            "recurring": true,
            "startedAt": start,
            "maxAgeMs": thirty_days,
        }),
        &[],
        start + thirty_days + 1000.0,
    );
    assert_eq!(
        ended.ends.as_ref().map(|(t, _)| t.as_str()),
        Some("ended Dec 26")
    );
    assert!(ended.cancel.is_none());

    // Inherited from a fork: muted, no X, no ends chip, wakeup cadence is "scheduled".
    let inh = loop_row(
        json!({
            "kind": "wakeup",
            "delaySeconds": 60,
            "startedAt": start,
            "inherited": true,
        }),
        &[],
        start + 10_000.0,
    );
    assert!(inh.inherited);
    assert_eq!(inh.cadence, "scheduled");
    assert!(inh.cancel.is_none());
    assert!(inh.ends.is_none());
}
