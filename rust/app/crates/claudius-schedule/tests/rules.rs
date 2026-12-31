//! The page's rules against the TS: the types' readers and formats, the
//! ported TS unit tests (`schedule-due.test.ts`, `schedule-form.test.ts`,
//! the 2.1.302 `activeSkip` cases, the 2.1.312 effort dirty rule), the
//! answer readers, the request shapes, and the page model's flows.

use chrono::{FixedOffset, Utc};
use claudius_schedule::data::{self, Created, NewJob, ReadOnly, request};
use claudius_schedule::page::{
    Confirm, DEFAULT_CRON, FieldId, Fields, Focus, Out, SchedulePage, is_form_dirty,
};
use claudius_schedule::types::{self, Job, LoopItem, Run, RunStatus};
use claudius_transport::Response;
use serde_json::{Value, json};

const NOW: f64 = 1_796_567_400_000.0; // 2026-12-06 14:30:00 UTC

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

fn job(v: Value) -> Job {
    Job::from_json(&v)
}

fn run(v: Value) -> Run {
    Run::from_json(&v)
}

fn lp(v: Value) -> LoopItem {
    LoopItem::from_json(&v)
}

// ---- formats -------------------------------------------------------------------

#[test]
fn fmt_rel_steps_at_a_minute_an_hour_and_a_day() {
    let tz = Utc;
    assert_eq!(types::fmt_rel(None, NOW, &tz), "—");
    assert_eq!(types::fmt_rel(Some(0.0), NOW, &tz), "—");
    assert_eq!(types::fmt_rel(Some(NOW), NOW, &tz), "0s ago");
    assert_eq!(types::fmt_rel(Some(NOW - 59_999.0), NOW, &tz), "59s ago");
    assert_eq!(types::fmt_rel(Some(NOW - 60_000.0), NOW, &tz), "1m ago");
    assert_eq!(types::fmt_rel(Some(NOW - 3_599_999.0), NOW, &tz), "59m ago");
    assert_eq!(types::fmt_rel(Some(NOW - 3_600_000.0), NOW, &tz), "1h ago");
    assert_eq!(
        types::fmt_rel(Some(NOW - 86_399_999.0), NOW, &tz),
        "23h ago"
    );
    assert_eq!(
        types::fmt_rel(Some(NOW - 86_400_000.0), NOW, &tz),
        "12/5/2026"
    );
    // A time in the future floors below zero, as Math.floor does.
    assert_eq!(types::fmt_rel(Some(NOW + 1_500.0), NOW, &tz), "-2s ago");
}

#[test]
fn locale_texts_are_en_us() {
    let tz = FixedOffset::east_opt(3600).unwrap();
    assert_eq!(types::locale_date(&tz, NOW), "12/6/2026");
    assert_eq!(types::locale_time(&tz, NOW), "3:30:00 PM");
    assert_eq!(types::locale_string(&tz, NOW), "12/6/2026, 3:30:00 PM");
    let midnight = NOW - 14.5 * 3_600_000.0 - 3_600_000.0; // 00:00 at +1
    assert_eq!(types::locale_time(&tz, midnight), "12:00:00 AM");
    assert_eq!(
        types::locale_time(&tz, midnight + 12.0 * 3_600_000.0),
        "12:00:00 PM"
    );
    assert_eq!(types::locale_string(&tz, f64::NAN), "Invalid Date");
    assert_eq!(types::locale_number(18_420.0), "18,420");
    assert_eq!(types::locale_number(1_206.0), "1,206");
}

#[test]
fn next_reads_due_once_past() {
    let tz = Utc;
    assert_eq!(types::next_short(None, NOW, &tz), "—");
    assert_eq!(types::next_short(Some(NOW), NOW, &tz), "Due");
    assert_eq!(
        types::next_short(Some(NOW + 60_000.0), NOW, &tz),
        "2:31:00 PM"
    );
    assert_eq!(types::next_long(Some(NOW - 1.0), NOW, &tz), "Due");
    assert_eq!(
        types::next_long(Some(NOW + 60_000.0), NOW, &tz),
        "12/6/2026, 2:31:00 PM"
    );
    assert_eq!(types::next_long(None, NOW, &tz), "—");
}

#[test]
fn fmt_usd_uses_four_or_three_places() {
    assert_eq!(types::fmt_usd(None), "—");
    assert_eq!(types::fmt_usd(Some(0.0)), "$0.00");
    assert_eq!(types::fmt_usd(Some(0.0042)), "$0.0042");
    assert_eq!(types::fmt_usd(Some(0.00999)), "$0.0100");
    assert_eq!(types::fmt_usd(Some(0.01)), "$0.010");
    assert_eq!(types::fmt_usd(Some(0.1834)), "$0.183");
    // An exact binary tie rounds up, as toFixed does.
    assert_eq!(types::fmt_usd(Some(0.0625)), "$0.063");
    assert_eq!(types::fmt_usd(Some(12.5)), "$12.500");
    assert_eq!(types::fmt_usd(Some(-1.0)), "$-1.0000");
}

#[test]
fn a_runs_line_has_its_duration_cost_and_note() {
    let r = run(
        json!({"id": "r", "startedAt": 1000, "endedAt": 49_250, "status": "success",
                        "costUsd": 0.1834}),
    );
    assert_eq!(r.duration_text(), "48.3s");
    assert_eq!(r.line(), "48.3s · $0.183");
    let r = run(
        json!({"id": "r", "startedAt": 1000, "endedAt": 2000, "status": "skipped",
                        "note": "workspace_folder_missing"}),
    );
    assert_eq!(r.line(), "1s · — · The job's folder no longer exists");
    let r = run(json!({"id": "r", "startedAt": 1000, "status": "running"}));
    assert_eq!(r.line(), "— · —");
    assert_eq!(r.chip(), "Live");
    let r = run(
        json!({"id": "r", "startedAt": 1000, "endedAt": 1000, "status": "error",
                        "note": "error_max_turns", "costUsd": 0}),
    );
    assert_eq!(r.line(), "— · $0.00 · error_max_turns");
    assert_eq!(r.chip(), "error");
    // Math.round(0.5) is 1: 50 ms reads 0.1s.
    let r = run(json!({"id": "r", "startedAt": 0.5, "endedAt": 50.5, "status": "success"}));
    assert_eq!(r.duration_text(), "0.1s");
    assert_eq!(r.key(), "r:success");
    // An end before the start: Math.round(-0.5) is -0, which prints "0".
    let r = run(json!({"id": "r", "startedAt": 100, "endedAt": 50, "status": "error"}));
    assert_eq!(r.duration_text(), "0s");
    // `endedAt: 0` is falsy: no duration.
    let r = run(json!({"id": "r", "startedAt": 100, "endedAt": 0, "status": "error"}));
    assert_eq!(r.duration_text(), "—");
    // An empty note is falsy: no suffix.
    let r = run(json!({"id": "r", "startedAt": 0, "status": "error", "note": ""}));
    assert_eq!(r.line(), "— · —");
}

#[test]
fn run_status_tones_are_the_ts_ones() {
    assert_eq!(RunStatus::Running.tone(), Some("sky"));
    assert_eq!(RunStatus::Success.tone(), Some("emerald"));
    assert_eq!(RunStatus::Error.tone(), Some("red"));
    assert_eq!(RunStatus::Cancelled.tone(), Some("amber"));
    assert_eq!(RunStatus::Skipped.tone(), None);
    for s in ["running", "success", "error", "cancelled", "skipped"] {
        assert_eq!(RunStatus::parse(s).unwrap().as_str(), s);
    }
    assert_eq!(RunStatus::parse("done"), None);
}

#[test]
fn the_header_counts_jobs_and_live_loops() {
    assert_eq!(types::header_count(2, &[]), "(2)");
    let loops = vec![
        lp(json!({"kind": "cron", "id": "a", "sessionId": "s", "cancelled": false})),
        lp(json!({"kind": "cron", "id": "b", "sessionId": "s", "cancelled": true})),
    ];
    assert_eq!(types::header_count(0, &loops), "(0 · 1 live)");
}

// ---- ported TS unit tests --------------------------------------------------------

/// tests/unit/schedule-due.test.ts
#[test]
fn is_schedule_due_h11() {
    let now = 1_000_000.0;
    assert!(types::is_schedule_due(Some(now - 1.0), now));
    assert!(types::is_schedule_due(Some(now), now));
    assert!(!types::is_schedule_due(Some(now + 1.0), now));
    assert!(!types::is_schedule_due(None, now));
    assert!(!types::is_schedule_due(Some(f64::NAN), now));
    assert!(!types::is_schedule_due(Some(f64::INFINITY), now));
    assert!(!types::is_schedule_due(Some(f64::NEG_INFINITY), now));
}

/// tests/unit/schedule-form.test.ts and the 2.1.312 effort cases.
#[test]
fn is_schedule_form_dirty_h10() {
    let defaults = Fields::default();
    assert_eq!(defaults.cron, DEFAULT_CRON);
    assert!(!is_form_dirty(&defaults.clone(), &defaults));
    for (f, v) in [
        (FieldId::Name, "Nightly"),
        (FieldId::Prompt, "run tests"),
        (FieldId::Cron, "0 9 * * *"),
        (FieldId::Cwd, "/x"),
        (FieldId::Model, "opus"),
        (FieldId::Effort, "high"),
    ] {
        let mut cur = defaults.clone();
        match f {
            FieldId::Name => cur.name = v.into(),
            FieldId::Cron => cur.cron = v.into(),
            FieldId::Prompt => cur.prompt = v.into(),
            FieldId::Cwd => cur.cwd = v.into(),
            FieldId::Model => cur.model = v.into(),
            FieldId::Effort => cur.effort = v.into(),
        }
        assert!(is_form_dirty(&cur, &defaults), "{f:?}");
    }
    let initial = Fields {
        name: "Job".into(),
        cron: "0 * * * *".into(),
        prompt: "p".into(),
        cwd: "/x".into(),
        model: "opus".into(),
        effort: String::new(),
    };
    assert!(!is_form_dirty(&initial.clone(), &initial));
    let mut other = initial.clone();
    other.model = "sonnet".into();
    assert!(is_form_dirty(&other, &initial));
}

fn skip_job(reason: Option<&str>, at: Option<f64>, last: Option<f64>, status: Option<&str>) -> Job {
    let mut v = json!({"id": "j"});
    if let Some(r) = reason {
        v["lastSkipReason"] = r.into();
    }
    if let Some(a) = at {
        v["lastSkipAt"] = a.into();
    }
    if let Some(l) = last {
        v["lastRunAt"] = l.into();
    }
    if let Some(s) = status {
        v["lastStatus"] = s.into();
    }
    job(v)
}

/// cc-parity-2.1.302-schedule-runs.test.ts, "activeSkip / runNoteText".
#[test]
fn active_skip_2_1_302() {
    let prev = "previous_run_in_progress";
    let gone = "workspace_folder_missing";
    assert_eq!(
        types::active_skip(&skip_job(Some(prev), Some(10.0), Some(20.0), None)),
        None
    );
    assert_eq!(
        types::active_skip(&skip_job(
            Some(prev),
            Some(30.0),
            Some(20.0),
            Some("running")
        ))
        .map(|s| s.reason),
        Some(prev.to_owned())
    );
    assert_eq!(
        types::active_skip(&skip_job(
            Some(prev),
            Some(30.0),
            Some(20.0),
            Some("success")
        )),
        None
    );
    let s = types::active_skip(&skip_job(
        Some(gone),
        Some(30.0),
        Some(20.0),
        Some("success"),
    ))
    .unwrap();
    assert_eq!(s.reason, gone);
    assert_eq!(s.at, 30.0);
    assert_eq!(s.text, "The job's folder no longer exists");
    assert_eq!(
        types::active_skip(&skip_job(Some(prev), None, None, None)),
        None
    );
    assert_eq!(types::active_skip(&skip_job(None, None, None, None)), None);
    // A skip at the same time as the last run still shows (only a later run hides it).
    assert!(types::active_skip(&skip_job(Some(gone), Some(20.0), Some(20.0), None)).is_some());
    // An empty reason is falsy.
    assert_eq!(
        types::active_skip(&skip_job(Some(""), Some(30.0), None, None)),
        None
    );
    // No last run at all.
    assert!(types::active_skip(&skip_job(Some(gone), Some(30.0), None, None)).is_some());
}

// ---- the session loops --------------------------------------------------------------

#[test]
fn a_loops_cadence() {
    let cron = lp(json!({"kind": "cron", "id": "c", "cron": "*/10 * * * *",
                          "humanSchedule": "Every 10 minutes", "sessionId": "s"}));
    assert_eq!(cron.cadence(NOW), "Every 10 minutes");
    assert_eq!(cron.cron_under(), Some("*/10 * * * *"));
    let bare = lp(json!({"kind": "cron", "id": "c", "cron": "0 * * * *", "sessionId": "s"}));
    assert_eq!(bare.cadence(NOW), "0 * * * *");
    assert_eq!(bare.cron_under(), None);
    let none = lp(json!({"kind": "cron", "id": "c", "sessionId": "s"}));
    assert_eq!(none.cadence(NOW), "scheduled");
    let wake = |delay: Value, started: f64, cancelled: bool| {
        lp(
            json!({"kind": "wakeup", "id": "w", "delaySeconds": delay, "startedAt": started,
                  "cancelled": cancelled, "sessionId": "s"}),
        )
    };
    assert_eq!(
        wake(json!(900), NOW - 367_000.0, false).cadence(NOW),
        "fires in 8m 53s"
    );
    assert_eq!(
        wake(json!(900), NOW - 900_000.0, false).cadence(NOW),
        "due now"
    );
    assert_eq!(wake(json!(900), NOW, true).cadence(NOW), "stopped");
    assert_eq!(wake(Value::Null, NOW, false).cadence(NOW), "self-paced");
    // A start in the future counts no elapsed time.
    assert_eq!(
        wake(json!(60), NOW + 10_000.0, false).cadence(NOW),
        "fires in 1m"
    );
    assert_eq!(wake(json!(30.5), NOW, false).cadence(NOW), "fires in 30s");
}

#[test]
fn a_loops_texts() {
    let l = lp(
        json!({"kind": "wakeup", "id": "w", "prompt": "  first line\nsecond\n",
                      "sessionId": "a41d9c02-77e3-4b8f", "sessionTitle": null,
                      "noop": true, "noopStreak": 4}),
    );
    assert_eq!(l.first_line(), "first line");
    assert_eq!(l.session_text(), "in a41d9c02…");
    assert_eq!(l.quiet_hold().as_deref(), Some("quiet hold ×4"));
    assert_eq!(l.key(), "a41d9c02-77e3-4b8f:w");
    let l = lp(
        json!({"kind": "cron", "id": "c", "prompt": "x", "sessionId": "s",
                      "sessionTitle": "Fix it", "noop": true, "noopStreak": 1}),
    );
    assert_eq!(l.session_text(), "in Fix it");
    assert_eq!(l.quiet_hold().as_deref(), Some("quiet hold"));
    let l = lp(json!({"kind": "cron", "id": "c", "prompt": "x", "sessionId": "s"}));
    assert_eq!(l.quiet_hold(), None);
}

#[test]
fn stale_wake_ups_are_hidden_and_not_counted() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.loops_settled(Ok(vec![
        lp(json!({"kind": "wakeup", "id": "old", "delaySeconds": 60,
                  "startedAt": NOW - 60_000.0 - 60_001.0, "sessionId": "s"})),
        lp(json!({"kind": "wakeup", "id": "edge", "delaySeconds": 60,
                  "startedAt": NOW - 120_000.0, "sessionId": "s"})),
        lp(json!({"kind": "cron", "id": "c", "sessionId": "s", "cancelled": true})),
    ]));
    let ids: Vec<_> = p
        .visible_loops()
        .iter()
        .map(|l| l.inner.id.clone())
        .collect();
    assert_eq!(ids, ["edge", "c"]);
    assert_eq!(p.live_loop_count(), 1);
    // The header still counts every listed loop that isn't cancelled.
    assert_eq!(types::header_count(0, &p.loops), "(0 · 2 live)");
    p.tick_loops(NOW + 1.0);
    assert_eq!(p.live_loop_count(), 0);
}

#[test]
fn cancelling_a_loop_marks_it_until_the_poll_drops_it() {
    let (mut p, _) = SchedulePage::mount(NOW);
    let a = json!({"kind": "cron", "id": "a", "sessionId": "s1", "cancelled": false});
    let b = json!({"kind": "cron", "id": "b", "sessionId": "s1", "cancelled": false});
    p.loops_settled(Ok(vec![lp(a.clone()), lp(b.clone())]));
    assert_eq!(
        p.cancel_loop("s1:a"),
        vec![Out::CancelLoop {
            key: "s1:a".into(),
            session_id: "s1".into(),
            loop_id: "a".into()
        }]
    );
    assert_eq!(p.cancel_loop("s1:nope"), vec![]);
    assert!(p.is_muted(&p.loops[0].clone()));
    assert!(!p.is_muted(&p.loops[1].clone()));
    p.cancel_loop("s1:b");
    // A loop cancelled upstream is muted without a marker.
    let gone = lp(json!({"kind": "cron", "id": "z", "sessionId": "s1", "cancelled": true}));
    assert!(p.is_muted(&gone));
    // A failed cancel drops its marker.
    p.cancel_settled("s1:b", false);
    assert!(!p.cancelling.contains("s1:b"));
    p.cancel_settled("s1:a", true);
    assert!(p.cancelling.contains("s1:a"));
    // Still alive upstream: kept.
    p.loops_settled(Ok(vec![lp(a.clone()), lp(b.clone())]));
    assert!(p.cancelling.contains("s1:a"));
    // Flipped to cancelled upstream: dropped.
    let mut a2 = a.clone();
    a2["cancelled"] = true.into();
    p.loops_settled(Ok(vec![lp(a2), lp(b)]));
    assert!(p.cancelling.is_empty());
    // An error keeps the list and shows the message.
    p.loops_settled(Err("HTTP 500".into()));
    assert_eq!(p.loops_error.as_deref(), Some("HTTP 500"));
    assert_eq!(p.loops.len(), 2);
    p.loops_settled(Ok(vec![]));
    assert_eq!(p.loops_error, None);
    assert_eq!(p.poll_loops(), vec![Out::Loops]);
}

// ---- the jobs and the runs ----------------------------------------------------------

fn jobs() -> Vec<Job> {
    vec![
        job(
            json!({"id": "a", "name": "A", "cron": "0 9 * * *", "prompt": "p", "cwd": "/", "enabled": true}),
        ),
        job(
            json!({"id": "b", "name": "B", "cron": "0 * * * *", "prompt": "p", "cwd": "/", "enabled": false}),
        ),
    ]
}

#[test]
fn mounting_fetches_jobs_and_loops_and_selects_the_first() {
    let (mut p, outs) = SchedulePage::mount(NOW);
    assert_eq!(outs, vec![Out::Jobs { generation: 1 }, Out::Loops]);
    assert!(p.loading);
    let outs = p.jobs_settled(1, Ok(jobs()));
    assert!(!p.loading);
    assert_eq!(p.active_id.as_deref(), Some("a"));
    assert_eq!(
        outs,
        vec![Out::Runs {
            generation: 1,
            job_id: "a".into()
        }]
    );
    // A refresh keeps the selection.
    assert_eq!(p.refresh(), vec![Out::Jobs { generation: 2 }]);
    assert!(p.loading);
    // The aborted fetch's answer is dropped.
    assert_eq!(p.jobs_settled(1, Err("late".into())), vec![]);
    assert!(p.loading);
    assert_eq!(p.jobs_settled(2, Ok(jobs())), vec![]);
    assert_eq!(p.active_id.as_deref(), Some("a"));
}

#[test]
fn an_empty_list_selects_nothing_and_an_error_shows() {
    let (mut p, _) = SchedulePage::mount(NOW);
    assert_eq!(p.jobs_settled(1, Ok(vec![])), vec![]);
    assert_eq!(p.active_id, None);
    p.refresh();
    p.jobs_settled(2, Err("HTTP 500".into()));
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    assert!(!p.loading);
    p.refresh();
    p.jobs_settled(3, Ok(jobs()));
    assert_eq!(p.error, None);
}

#[test]
fn selecting_a_job_fetches_its_runs_and_resets_the_run() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.jobs_settled(1, Ok(jobs()));
    p.runs_settled(
        1,
        Some(vec![run(
            json!({"id": "r1", "startedAt": 1, "status": "success"}),
        )]),
    );
    p.select_run("r1");
    assert_eq!(p.active_run().map(|r| r.id.as_str()), Some("r1"));
    assert_eq!(p.select("a"), vec![]);
    let outs = p.select("b");
    assert_eq!(
        outs,
        vec![Out::Runs {
            generation: 2,
            job_id: "b".into()
        }]
    );
    assert_eq!(p.active_run_id, None);
    // The old runs stay until the new ones land.
    assert_eq!(p.runs.len(), 1);
    // An older runs answer is dropped; `None` changes nothing.
    p.runs_settled(1, Some(vec![]));
    assert_eq!(p.runs.len(), 1);
    p.runs_settled(2, None);
    assert_eq!(p.runs.len(), 1);
    p.runs_settled(2, Some(vec![]));
    assert!(p.runs.is_empty());
    assert_eq!(
        p.refresh_runs(),
        vec![Out::Runs {
            generation: 3,
            job_id: "b".into()
        }]
    );
}

#[test]
fn has_live_follows_a_running_run() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.jobs_settled(1, Ok(jobs()));
    assert!(!p.has_live());
    p.runs_settled(
        1,
        Some(vec![run(
            json!({"id": "r", "startedAt": 1, "status": "running"}),
        )]),
    );
    assert!(p.has_live());
}

// ---- the run a notification names (U15a4) --------------------------------------

fn focus(job: &str, run: Option<&str>) -> Option<Focus> {
    Focus::read(Some(job), run)
}

/// `readScheduleFocus` (schedule-focus.test.ts): no job, no focus; an
/// empty value is none.
#[test]
fn the_focus_is_the_urls_job_and_run() {
    assert_eq!(
        Focus::read(Some("j"), Some("r")),
        Some(Focus {
            job: "j".into(),
            run: Some("r".into())
        })
    );
    assert_eq!(
        Focus::read(Some("j"), Some("")),
        Some(Focus {
            job: "j".into(),
            run: None
        })
    );
    assert_eq!(Focus::read(None, Some("r")), None);
    assert_eq!(Focus::read(Some(""), Some("r")), None);
    assert_eq!(Focus::read(None, None), None);
}

#[test]
fn a_focused_mount_opens_the_job_on_its_run_and_scrolls_to_it_once() {
    let (mut p, outs) = SchedulePage::mount_focused(NOW, focus("b", Some("r2")));
    assert_eq!(outs, vec![Out::Jobs { generation: 1 }, Out::Loops]);
    let outs = p.jobs_settled(1, Ok(jobs()));
    assert_eq!(p.active_id.as_deref(), Some("b"), "not the first job");
    assert_eq!(p.active_run_id.as_deref(), Some("r2"));
    assert_eq!(
        outs,
        vec![Out::Runs {
            generation: 1,
            job_id: "b".into()
        }]
    );
    // No row to scroll to until the runs land.
    assert_eq!(p.scroll_to_run(), Some("r2"));
    assert_eq!(p.take_scroll_to_run(), None);
    let outs = p.runs_settled(
        1,
        Some(vec![
            run(json!({"id": "r1", "startedAt": 2, "status": "success"})),
            run(json!({"id": "r2", "startedAt": 1, "status": "running"})),
        ]),
    );
    assert_eq!(p.active_run().map(|r| r.id.as_str()), Some("r2"));
    // A live run's stream opens, as for a clicked one.
    assert_eq!(
        outs,
        vec![Out::OpenStream {
            generation: 1,
            job_id: "b".into(),
            run_id: "r2".into()
        }]
    );
    assert_eq!(p.take_scroll_to_run(), Some(1));
    assert_eq!(p.take_scroll_to_run(), None, "once, as the row's ref");
    // The first reply consumed the focus: a refresh keeps the selection,
    // and back on the job no run is picked.
    p.refresh();
    p.jobs_settled(2, Ok(jobs()));
    assert_eq!(p.active_id.as_deref(), Some("b"));
    p.select("a");
    p.select("b");
    assert_eq!(p.active_run_id, None);
    assert_eq!(p.scroll_to_run(), None);
}

#[test]
fn an_unknown_job_or_a_job_alone_just_shows_the_page() {
    // An id the jobs don't hold: the first job, no run.
    let (mut p, _) = SchedulePage::mount_focused(NOW, focus("gone", Some("r1")));
    p.jobs_settled(1, Ok(jobs()));
    assert_eq!(p.active_id.as_deref(), Some("a"));
    assert_eq!(p.active_run_id, None);
    assert_eq!(p.scroll_to_run(), None);
    // A job with no run: that job, "Pick a run.".
    let (mut p, _) = SchedulePage::mount_focused(NOW, focus("b", None));
    p.jobs_settled(1, Ok(jobs()));
    assert_eq!(p.active_id.as_deref(), Some("b"));
    assert_eq!(p.active_run_id, None);
    // A run the job's history doesn't hold: no run shows, nothing scrolls.
    let (mut p, _) = SchedulePage::mount_focused(NOW, focus("b", Some("r9")));
    p.jobs_settled(1, Ok(jobs()));
    p.runs_settled(
        1,
        Some(vec![run(
            json!({"id": "r1", "startedAt": 1, "status": "success"}),
        )]),
    );
    assert!(p.active_run().is_none());
    assert_eq!(p.take_scroll_to_run(), None);
    // Another job picked before the runs land drops the scroll.
    let (mut p, _) = SchedulePage::mount_focused(NOW, focus("b", Some("r1")));
    p.jobs_settled(1, Ok(jobs()));
    p.select("a");
    p.runs_settled(
        2,
        Some(vec![run(
            json!({"id": "r1", "startedAt": 1, "status": "success"}),
        )]),
    );
    assert_eq!(p.active_run_id, None);
    assert_eq!(p.take_scroll_to_run(), None);
}

// ---- the form -------------------------------------------------------------------

#[test]
fn the_new_job_form_submits_trimmed_and_drops_empty_options() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.jobs_settled(1, Ok(vec![]));
    p.toggle_new();
    assert!(p.creating);
    let f = p.form.clone().unwrap();
    assert_eq!(f.fields.cron, "*/5 * * * *");
    assert!(!f.can_submit());
    assert_eq!(p.submit(), vec![]);
    p.set_field(FieldId::Name, "  Nightly  ");
    p.set_field(FieldId::Prompt, "   ");
    assert_eq!(p.submit(), vec![], "a blank prompt can't submit");
    p.set_field(FieldId::Prompt, " run tests ");
    p.set_field(FieldId::Cron, " 0 9 * * * ");
    let outs = p.submit();
    assert_eq!(
        outs,
        vec![Out::Create(NewJob {
            name: "Nightly".into(),
            cron: "0 9 * * *".into(),
            prompt: " run tests ".into(),
            cwd: String::new(),
            model: None,
            effort: None,
        })]
    );
    assert!(p.form.as_ref().unwrap().submitting);
    assert_eq!(p.submit(), vec![], "not twice while saving");
    // A failure shows in the header and keeps the form.
    p.create_settled(Created::Failed("invalid cron".into()));
    assert_eq!(p.error.as_deref(), Some("invalid cron"));
    assert!(p.creating);
    assert!(!p.form.as_ref().unwrap().submitting);
    p.set_field(FieldId::Model, "claude-opus-4-6");
    p.set_field(FieldId::Effort, "max");
    p.set_field(FieldId::Cwd, "/w");
    let Out::Create(sent) = p.submit().remove(0) else {
        panic!()
    };
    assert_eq!(sent.model.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(sent.effort.as_deref(), Some("max"));
    assert_eq!(sent.cwd, "/w");
    // Saved: refresh, select it, close the form.
    let outs = p.create_settled(Created::Ok(Box::new(job(
        json!({"id": "new", "name": "Nightly"}),
    ))));
    assert_eq!(
        outs,
        vec![
            Out::Jobs { generation: 2 },
            Out::Runs {
                generation: 1,
                job_id: "new".into()
            }
        ]
    );
    assert!(!p.creating);
    assert!(p.form.is_none());
    assert_eq!(p.active_id.as_deref(), Some("new"));
}

#[test]
fn a_rejected_create_only_stops_saving() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.open_form();
    p.set_field(FieldId::Name, "n");
    p.set_field(FieldId::Prompt, "p");
    p.submit();
    assert_eq!(
        p.create_settled(Created::Rejected("Failed to fetch".into())),
        vec![]
    );
    assert_eq!(p.error, None);
    assert!(p.creating);
    assert!(!p.form.as_ref().unwrap().submitting);
}

#[test]
fn discarding_a_dirty_form_asks_first() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.toggle_new();
    // Clean: closes at once.
    p.toggle_new();
    assert!(!p.creating);
    assert_eq!(p.confirm, None);
    p.toggle_new();
    let first = p.form.as_ref().unwrap().generation;
    p.set_field(FieldId::Name, "x");
    p.toggle_new();
    assert_eq!(p.confirm, Some(Confirm::Discard));
    assert_eq!(Confirm::Discard.message(), "Discard unsaved changes?");
    assert!(p.creating);
    p.answer(false);
    assert!(p.creating);
    assert_eq!(p.confirm, None);
    p.discard();
    assert_eq!(p.confirm, Some(Confirm::Discard));
    p.answer(true);
    assert!(!p.creating);
    assert!(p.form.is_none());
    // A new form starts fresh.
    p.open_form();
    let f = p.form.as_ref().unwrap();
    assert!(f.generation > first);
    assert!(!f.dirty());
    // Typing back to the initial value isn't dirty.
    p.set_field(FieldId::Cron, "0 * * * *");
    p.set_field(FieldId::Cron, DEFAULT_CRON);
    p.discard();
    assert!(!p.creating);
    // "Create your first job" while the form shows keeps what was typed.
    p.open_form();
    p.set_field(FieldId::Name, "kept");
    let g = p.form.as_ref().unwrap().generation;
    p.open_form();
    assert_eq!(p.form.as_ref().unwrap().fields.name, "kept");
    assert_eq!(p.form.as_ref().unwrap().generation, g);
    p.discard();
    p.answer(true);
    // No form: set_field and submit do nothing.
    p.set_field(FieldId::Name, "y");
    assert_eq!(p.submit(), vec![]);
}

// ---- the job's actions ----------------------------------------------------------------

#[test]
fn enable_disable_patches_and_refreshes() {
    let (mut p, _) = SchedulePage::mount(NOW);
    assert_eq!(p.toggle_enabled(), vec![]);
    p.jobs_settled(1, Ok(jobs()));
    assert_eq!(
        p.toggle_enabled(),
        vec![Out::Patch {
            id: "a".into(),
            patch: json!({"enabled": false})
        }]
    );
    p.select("b");
    assert_eq!(
        p.toggle_enabled(),
        vec![Out::Patch {
            id: "b".into(),
            patch: json!({"enabled": true})
        }]
    );
    assert_eq!(p.patch_settled(false), vec![]);
    assert_eq!(p.patch_settled(true), vec![Out::Jobs { generation: 2 }]);
}

#[test]
fn delete_asks_then_clears_the_selection() {
    let (mut p, _) = SchedulePage::mount(NOW);
    assert_eq!(p.ask_delete(), vec![]);
    assert_eq!(p.confirm, None);
    p.jobs_settled(1, Ok(jobs()));
    p.ask_delete();
    assert_eq!(p.confirm, Some(Confirm::Delete("a".into())));
    assert_eq!(
        Confirm::Delete("a".into()).message(),
        "Delete this job and its run history?"
    );
    assert_eq!(p.answer(false), vec![]);
    p.ask_delete();
    assert_eq!(p.answer(true), vec![Out::Delete { id: "a".into() }]);
    assert_eq!(p.answer(true), vec![], "answered once");
    assert_eq!(p.delete_settled("a", false), vec![]);
    assert_eq!(p.active_id.as_deref(), Some("a"));
    p.runs_settled(
        1,
        Some(vec![run(
            json!({"id": "r", "startedAt": 1, "status": "success"}),
        )]),
    );
    let outs = p.delete_settled("a", true);
    assert_eq!(outs, vec![Out::Jobs { generation: 2 }]);
    assert_eq!(p.active_id, None);
    assert!(p.runs.is_empty());
    // The refresh then selects the first job again.
    p.jobs_settled(2, Ok(jobs()[1..].to_vec()));
    assert_eq!(p.active_id.as_deref(), Some("b"));
    // Deleting a job that isn't the selected one keeps the selection.
    assert_eq!(
        p.delete_settled("zzz", true),
        vec![Out::Jobs { generation: 3 }]
    );
    assert_eq!(p.active_id.as_deref(), Some("b"));
}

#[test]
fn run_now_refreshes_both_after_a_second_and_a_half() {
    let (mut p, _) = SchedulePage::mount(NOW);
    assert_eq!(p.run_now(), vec![]);
    p.jobs_settled(1, Ok(jobs()));
    assert_eq!(p.run_now(), vec![Out::RunNow { id: "a".into() }]);
    assert_eq!(p.run_now_settled(false), vec![]);
    assert_eq!(
        p.run_now_settled(true),
        vec![Out::RefreshAfter { ms: 1500 }]
    );
    assert_eq!(
        p.refresh_both(),
        vec![
            Out::Jobs { generation: 2 },
            Out::Runs {
                generation: 2,
                job_id: "a".into()
            }
        ]
    );
    assert_eq!(p.chat_link(), vec![Out::Navigate("/".into())]);
}

// ---- the live stream -----------------------------------------------------------------

#[test]
fn a_running_run_streams_until_done() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.jobs_settled(1, Ok(jobs()));
    let live = run(json!({"id": "r1", "startedAt": 1, "status": "running",
                          "transcript": [{"type": "stored"}]}));
    let done = run(
        json!({"id": "r1", "startedAt": 1, "endedAt": 2, "status": "success",
                          "transcript": [{"type": "stored", "n": 1}]}),
    );
    assert_eq!(p.runs_settled(1, Some(vec![live.clone()])), vec![]);
    let outs = p.select_run("r1");
    assert_eq!(
        outs,
        vec![Out::OpenStream {
            generation: 1,
            job_id: "a".into(),
            run_id: "r1".into()
        }]
    );
    assert_eq!(p.stream_generation(), Some(1));
    // While running the pane shows the live events, not the stored ones.
    assert!(p.transcript().is_empty());
    assert_eq!(p.stream_message(1, "not json"), vec![]);
    assert_eq!(p.stream_message(9, r#"{"type":"old"}"#), vec![]);
    assert_eq!(
        p.stream_message(1, r#"{"type":"text","b":1,"a":2}"#),
        vec![]
    );
    assert_eq!(p.transcript_text(), r#"{"type":"text","b":1,"a":2}"#);
    // A poll with the same run changes nothing.
    assert_eq!(p.runs_settled(1, Some(vec![live.clone()])), vec![]);
    assert_eq!(p.live_events.len(), 1);
    // Another run's done id isn't this one's.
    assert_eq!(
        p.stream_message(1, r#"{"type":"ready","sessionId":"r2:done"}"#),
        vec![]
    );
    let outs = p.stream_message(1, r#"{"type":"ready","sessionId":"r1:done"}"#);
    assert_eq!(
        outs,
        vec![
            Out::CloseStream,
            Out::Runs {
                generation: 2,
                job_id: "a".into()
            }
        ]
    );
    assert_eq!(p.stream_generation(), None);
    // Still `running` in the list: not reopened.
    assert_eq!(p.runs_settled(2, Some(vec![live.clone()])), vec![]);
    // Finished: the live buffer resets and the stored transcript shows.
    assert_eq!(p.refresh_runs().len(), 1);
    assert_eq!(p.runs_settled(3, Some(vec![done])), vec![]);
    assert!(p.live_events.is_empty());
    assert_eq!(p.transcript_text(), r#"{"type":"stored","n":1}"#);
}

#[test]
fn not_live_closes_and_switching_closes() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.jobs_settled(1, Ok(jobs()));
    let runs = vec![
        run(json!({"id": "r1", "startedAt": 1, "status": "running"})),
        run(json!({"id": "r2", "startedAt": 1, "status": "running"})),
        run(json!({"id": "r3", "startedAt": 1, "endedAt": 2, "status": "error"})),
    ];
    p.runs_settled(1, Some(runs.clone()));
    p.select_run("r1");
    let outs = p.stream_message(1, r#"{"type":"error","message":"run_not_live"}"#);
    assert_eq!(outs[0], Out::CloseStream);
    // Another running run: a new stream (the old one already closed).
    assert_eq!(
        p.select_run("r2"),
        vec![Out::OpenStream {
            generation: 2,
            job_id: "a".into(),
            run_id: "r2".into()
        }]
    );
    // Back to r1: closes r2's, opens r1's.
    assert_eq!(
        p.select_run("r1"),
        vec![
            Out::CloseStream,
            Out::OpenStream {
                generation: 3,
                job_id: "a".into(),
                run_id: "r1".into()
            }
        ]
    );
    // A finished run: closed, nothing opened.
    assert_eq!(p.select_run("r3"), vec![Out::CloseStream]);
    assert_eq!(p.transcript_text(), "");
    p.select_run("r2");
    // Another job: the detail remounts, its stream closes.
    let outs = p.select("b");
    assert!(outs.contains(&Out::CloseStream), "{outs:?}");
    assert_eq!(p.active_run_id, None);
    // An error that isn't run_not_live is an event.
    p.select("a");
    let g = p_gen(&mut p);
    p.runs_settled(g, Some(runs));
    p.select_run("r1");
    let g = p.stream_generation().unwrap();
    assert_eq!(
        p.stream_message(g, r#"{"type":"error","message":"boom"}"#),
        vec![]
    );
    assert_eq!(p.live_events.len(), 1);
}

/// The generation the next `refresh_runs` answer must carry.
fn p_gen(p: &mut SchedulePage) -> u64 {
    match p.refresh_runs().remove(0) {
        Out::Runs { generation, .. } => generation,
        o => panic!("{o:?}"),
    }
}

// ---- the answer readers and the requests --------------------------------------------

/// U14c1: the read-only schedule's mark, and what the page does with it.
#[test]
fn a_read_only_answer_turns_the_changes_off() {
    let marked = |v: &str| {
        let mut r = res(200, r#"{"jobs":[]}"#);
        r.headers.insert(
            claudius_core::scheduler::READ_ONLY_HEADER,
            http::HeaderValue::from_str(v).unwrap(),
        );
        r
    };
    assert_eq!(ReadOnly::from_response(&res(200, "{}")), None);
    assert_eq!(
        ReadOnly::from_response(&marked("elsewhere")),
        Some(ReadOnly::Elsewhere)
    );
    assert_eq!(ReadOnly::from_response(&marked("off")), Some(ReadOnly::Off));
    assert_eq!(ReadOnly::from_response(&marked("on")), None);

    let (mut p, _) = SchedulePage::mount(0.0);
    p.jobs_settled(
        1,
        Ok(vec![job(json!({"id": "a", "name": "A", "enabled": true}))]),
    );
    p.open_form();
    p.set_field(FieldId::Name, "x");
    p.set_read_only(Some(ReadOnly::Elsewhere));
    assert!(!p.creating && p.form.is_none(), "the form stays open");
    p.open_form();
    assert!(!p.creating);
    assert_eq!(p.toggle_new(), vec![]);
    assert!(!p.creating);
    assert_eq!(p.submit(), vec![]);
    assert_eq!(p.toggle_enabled(), vec![]);
    assert_eq!(p.run_now(), vec![]);
    assert_eq!(p.ask_delete(), vec![]);
    assert_eq!(p.confirm, None);
    // Not read-only any more: each works again.
    p.set_read_only(None);
    assert_eq!(p.run_now(), vec![Out::RunNow { id: "a".into() }]);
    assert_eq!(p.toggle_enabled().len(), 1);
    p.ask_delete();
    assert_eq!(p.confirm, Some(Confirm::Delete("a".into())));
}

#[test]
fn the_jobs_answer() {
    assert_eq!(data::read_jobs(&res(500, "")), Err("HTTP 500".into()));
    let why = "/h/.claude/claudius/jobs.json: unexpected end of input";
    let body = serde_json::json!({ "error": why }).to_string();
    assert_eq!(data::read_jobs(&res(500, &body)), Err(why.into()));
    let ok = data::read_jobs(&res(200, r#"{"jobs":[{"id":"a","name":"A","enabled":1}]}"#)).unwrap();
    assert_eq!(ok[0].id, "a");
    assert!(ok[0].enabled);
    assert_eq!(
        data::read_jobs(&res(200, "{}")),
        Err("Cannot read properties of undefined (reading '0')".into())
    );
    assert_eq!(
        data::read_jobs(&res(200, "null")),
        Err("Cannot read properties of null (reading 'jobs')".into())
    );
    assert!(
        data::read_jobs(&res(200, "nope"))
            .unwrap_err()
            .contains("JSON")
    );
}

#[test]
fn the_runs_and_loops_answers() {
    assert_eq!(data::read_runs(&res(404, "{}")), None);
    assert_eq!(data::read_runs(&res(200, "nope")), None);
    let runs = data::read_runs(&res(
        200,
        r#"{"runs":[{"id":"r","jobId":"a","startedAt":5,"status":"running","attached":true}]}"#,
    ))
    .unwrap();
    assert!(runs[0].attached);
    assert_eq!(runs[0].status, RunStatus::Running);
    assert_eq!(data::read_loops(&res(502, "")), Err("HTTP 502".into()));
    let loops = data::read_loops(&res(
        200,
        r#"{"loops":[{"kind":"wakeup","id":"w","sessionId":"s","sessionTitle":"T","delaySeconds":5},
                  {"kind":"cron","id":"c","sessionId":"fork","inherited":true}]}"#,
    ))
    .unwrap();
    assert!(loops[0].is_wakeup());
    assert!(!loops[0].inner.inherited);
    assert!(loops[1].inner.inherited);
    assert_eq!(loops[0].session_title.as_deref(), Some("T"));
}

#[test]
fn the_create_answer() {
    assert_eq!(
        data::read_created(&res(400, r#"{"error":"name required"}"#)),
        Created::Failed("name required".into())
    );
    assert_eq!(
        data::read_created(&res(500, "")),
        Created::Failed("HTTP 500".into())
    );
    assert_eq!(
        data::read_created(&res(400, r#"{"error":null}"#)),
        Created::Failed("HTTP 400".into())
    );
    match data::read_created(&res(201, r#"{"id":"j1","name":"N","cron":"0 * * * *"}"#)) {
        Created::Ok(j) => assert_eq!((j.id.as_str(), j.name.as_str()), ("j1", "N")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_requests() {
    let r = request::create(&NewJob {
        name: "N".into(),
        cron: "0 * * * *".into(),
        prompt: "p".into(),
        cwd: "".into(),
        model: None,
        effort: Some("low".into()),
    });
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "/api/schedule");
    assert_eq!(
        std::str::from_utf8(r.body.as_deref().unwrap()).unwrap(),
        r#"{"name":"N","cron":"0 * * * *","prompt":"p","cwd":"","effort":"low"}"#
    );
    let r = request::patch("a", &json!({"enabled": false}));
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("PATCH", "/api/schedule/a")
    );
    assert_eq!(
        std::str::from_utf8(r.body.as_deref().unwrap()).unwrap(),
        r#"{"enabled":false}"#
    );
    let r = request::cancel_loop("s", "l");
    assert_eq!(
        std::str::from_utf8(r.body.as_deref().unwrap()).unwrap(),
        r#"{"sessionId":"s","loopId":"l"}"#
    );
    assert_eq!(request::runs("a").url, "/api/schedule/a/runs?limit=50");
    assert_eq!(request::delete("a").method, "DELETE");
    assert_eq!(request::run_now("a").url, "/api/schedule/a/run-now");
    assert_eq!(request::jobs().url, "/api/schedule");
    assert_eq!(request::loops().url, "/api/schedule/session-loops");
    assert_eq!(
        request::stream_url("a", "r"),
        "/api/schedule/a/runs/r/stream"
    );
}

/// `cc-parity-2.1.221-schedule-run-attached` :107-117: an in-flight run's
/// chip reads "attached" or "unattended" (page.tsx:693-704, with its
/// `title`); a finished run has none, whatever `attached` says.
#[test]
fn a_live_runs_kind_chip_reads_attached_or_unattended() {
    let attached = run(json!({"id": "a", "startedAt": 1, "status": "running", "attached": true}));
    let kind = attached.live_kind().expect("a running run has a chip");
    assert_eq!(kind.label, "attached");
    assert_eq!(
        kind.tooltip,
        "Attached \u{2014} a tab has this run's live stream open"
    );
    assert_eq!(kind.icon, "Eye");
    let unattended =
        run(json!({"id": "u", "startedAt": 1, "status": "running", "attached": false}));
    let kind = unattended.live_kind().expect("a running run has a chip");
    assert_eq!(kind.label, "unattended");
    assert_eq!(
        kind.tooltip,
        "Unattended \u{2014} running with no live viewer"
    );
    assert_eq!(kind.icon, "EyeOff");
    // No `attached` key at all is unattended.
    let bare = run(json!({"id": "b", "startedAt": 1, "status": "running"}));
    assert_eq!(bare.live_kind().map(|k| k.label), Some("unattended"));
    for status in ["success", "error", "cancelled", "skipped"] {
        let done = run(
            json!({"id": "d", "startedAt": 1, "endedAt": 2, "status": status, "attached": true}),
        );
        assert_eq!(done.live_kind(), None, "{status}");
    }
}

/// `cc-parity-2.1.221-schedule-run-attached` :128-130: the run pane has
/// "Started" and the status, and no stat repeats the chip
/// (page.tsx:801-821).
#[test]
fn a_runs_stats_are_the_ts_ones_and_none_is_its_kind() {
    let tz = FixedOffset::east_opt(0).unwrap();
    let texts = |r: &Run| -> Vec<(&'static str, &'static str, String)> {
        r.stats(&tz)
            .into_iter()
            .map(|s| (s.key, s.label, s.value))
            .collect()
    };
    // The spec's unattended run: Started and Status only.
    let live = run(
        json!({"id": "u", "startedAt": 1_796_567_400_000.0, "status": "running", "attached": false}),
    );
    assert_eq!(
        texts(&live),
        [
            ("started", "Started", "12/6/2026, 2:30:00 PM".to_owned()),
            ("status", "Status", "Live".to_owned()),
        ]
    );
    // Attached changes nothing in the pane.
    let mut seen = live.clone();
    seen.attached = true;
    assert_eq!(texts(&seen), texts(&live));
    for s in live.stats(&tz) {
        let text = format!("{} {} {}", s.key, s.label, s.value).to_lowercase();
        for word in ["background", "attached", "unattended", "kind"] {
            assert!(!text.contains(word), "{text}");
        }
    }
    // The spec's finished run: every stat, in the TS's order.
    let done = run(json!({
        "id": "d", "startedAt": 1_796_567_400_000.0, "endedAt": 1_796_567_410_000.0,
        "status": "success", "costUsd": 0.0123, "inputTokens": 4200, "outputTokens": 900
    }));
    assert_eq!(
        texts(&done),
        [
            ("started", "Started", "12/6/2026, 2:30:00 PM".to_owned()),
            ("ended", "Ended", "12/6/2026, 2:30:10 PM".to_owned()),
            ("status", "Status", "success".to_owned()),
            // `fmtUsd`: three places from a cent up.
            ("cost", "Cost", "$0.012".to_owned()),
            ("in", "In tok", "4,200".to_owned()),
            ("out", "Out tok", "900".to_owned()),
        ]
    );
    // `run.endedAt &&`: 0 is falsy. `costUsd != null`: 0 still shows.
    let zero =
        run(json!({"id": "z", "startedAt": 1, "endedAt": 0, "status": "error", "costUsd": 0}));
    let keys: Vec<_> = zero.stats(&tz).into_iter().map(|s| s.key).collect();
    assert_eq!(keys, ["started", "status", "cost"]);
}

/// `cc-parity-2.1.312-schedule-effort` :88 and :100: the job page's Effort
/// stat is the level as saved; a job left on Default has none
/// (page.tsx:625-627, `job.effort &&`).
#[test]
fn the_effort_stat_is_the_saved_level_and_absent_on_default() {
    let base = json!({"id": "j", "name": "n", "cron": "* * * * *", "prompt": "p", "cwd": "/"});
    assert_eq!(job(base.clone()).effort_stat(), None);
    for level in ["low", "medium", "high", "xhigh", "max"] {
        let mut v = base.clone();
        v["effort"] = level.into();
        assert_eq!(job(v).effort_stat(), Some(level));
    }
    let mut v = base.clone();
    v["effort"] = "".into();
    assert_eq!(job(v).effort_stat(), None);
}

#[test]
fn needs_input_and_is_error_runs_format_their_status_and_notes() {
    assert_eq!(RunStatus::parse("needs_input"), Some(RunStatus::NeedsInput));
    assert_eq!(RunStatus::NeedsInput.as_str(), "needs_input");
    assert_eq!(RunStatus::NeedsInput.tone(), Some("blue"));

    let q_run = run(json!({
        "id": "r-q",
        "startedAt": 1_796_567_400_000.0,
        "endedAt": 1_796_567_405_000.0,
        "status": "needs_input",
        "note": types::RUN_ENDED_WITH_QUESTION,
    }));
    assert_eq!(q_run.chip(), "Needs input");
    assert!(
        q_run
            .line()
            .contains("Claude stopped on a question nobody was there to answer"),
        "{}",
        q_run.line()
    );
    let tz = FixedOffset::east_opt(0).unwrap();
    let status_stat = q_run
        .stats(&tz)
        .into_iter()
        .find(|s| s.key == "status")
        .unwrap();
    assert_eq!(status_stat.value, "Needs input");

    let custom_q = run(json!({
        "id": "r-q2",
        "startedAt": 1000,
        "endedAt": 2000,
        "status": "needs_input",
        "note": "Claude asked: Which branch?",
    }));
    assert!(custom_q.line().contains("Claude asked: Which branch?"));

    let auto_err = run(json!({
        "id": "r-e1",
        "startedAt": 1000,
        "endedAt": 2000,
        "status": "error",
        "note": types::RUN_AUTO_MODE_UNCHECKED,
    }));
    assert!(
        auto_err
            .line()
            .contains("Auto mode couldn't check an action, so it was refused")
    );

    let generic_err = run(json!({
        "id": "r-e2",
        "startedAt": 1000,
        "endedAt": 2000,
        "status": "error",
        "note": types::RUN_ENDED_ON_ERROR,
    }));
    assert!(generic_err.line().contains("The run ended on an error"));
}

#[test]
fn request_back_guards_dirty_form_and_open_loop_session_navigates() {
    let (mut p, _) = SchedulePage::mount(1_000.0);
    // Clean page: Back is not intercepted.
    assert!(!p.request_back());
    // Clean form: Back is not intercepted.
    p.open_form();
    assert!(!p.request_back());
    // Dirty form: Back asks "Discard unsaved changes?".
    p.set_field(FieldId::Name, "Nightly audit");
    assert!(p.request_back());
    assert_eq!(p.confirm, Some(Confirm::DiscardAndBack));
    assert_eq!(
        p.confirm.as_ref().unwrap().message(),
        "Discard unsaved changes?"
    );
    // Dismissing stays on the dirty form.
    assert_eq!(p.answer(false), Vec::new());
    assert!(p.creating);
    assert_eq!(p.confirm, None);
    // Confirming closes the form and emits Out::GoBack.
    assert!(p.request_back());
    assert_eq!(p.answer(true), vec![Out::GoBack]);
    assert!(!p.creating);

    // Opening a session loop navigates to /?session=<encoded>.
    assert_eq!(
        p.open_loop_session("sess/123?a=b"),
        vec![Out::Navigate("/?session=sess%2F123%3Fa%3Db".into())]
    );
}

#[test]
fn loop_max_age_preserves_zero_and_distinguishes_older_entries() {
    assert_eq!(lp(json!({})).inner.max_age_ms, None);
    // `loopEndsAt`'s `maxAgeMs ?? 7 days`: a `null` is a missing one.
    assert_eq!(lp(json!({"maxAgeMs": null})).inner.max_age_ms, None);
    assert_eq!(lp(json!({"maxAgeMs": 0})).inner.max_age_ms, Some(0.0));
    assert_eq!(
        lp(json!({"maxAgeMs": 86400000})).inner.max_age_ms,
        Some(86_400_000.0)
    );
}

/// GF352: the run stream's deep message is shown with the others.
#[test]
fn a_deep_message_on_the_run_stream_is_kept() {
    let (mut p, _) = SchedulePage::mount(NOW);
    p.jobs_settled(1, Ok(jobs()));
    let live = run(json!({"id": "r1", "startedAt": 1, "status": "running", "transcript": []}));
    p.runs_settled(1, Some(vec![live]));
    p.select_run("r1");
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    for data in [
        r#"{"type":"text","n":1}"#.to_owned(),
        format!(r#"{{"type":"assistant","input":{deep}}}"#),
        r#"{"type":"text","n":2}"#.to_owned(),
    ] {
        assert_eq!(p.stream_message(1, &data), vec![]);
    }
    assert_eq!(p.transcript().len(), 3);
}
