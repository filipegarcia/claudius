//! The status line's U09d / U09h rules as data: the Compact button's
//! state and `startCompaction`'s latch (StatusLine.tsx:602,
//! ChatSurface.tsx:2129–2183), and "More models"' probe (its reply, when
//! it fetches, ModelPicker.tsx:329–360). The section shapes themselves are
//! replayed against the TS in `status_advisor_golden.rs`.

use claudius_client::effect::FetchOutcome;
use claudius_client::types::SystemEntry;
use claudius_status::compact::{self, Compaction, TurnFacts};
use claudius_status::more::{self, Probe, ProbeResult};
use serde_json::{Value, json};

fn entry(kind: &str) -> SystemEntry {
    serde_json::from_value(json!({
        "uuid": format!("u-{kind}"),
        "afterMessageUuid": "m1",
        "kind": kind,
        "label": kind,
    }))
    .unwrap()
}

#[test]
fn compact_is_disabled_until_ready_and_mid_turn() {
    // `disabled={!ready || pending === true}` (StatusLine.tsx:605).
    assert!(!compact::compact_disabled(true, false));
    assert!(compact::compact_disabled(false, false));
    assert!(compact::compact_disabled(true, true));
    assert!(compact::compact_disabled(false, true));
}

#[test]
fn compact_sends_the_typed_command() {
    // `handleSend("/compact")` (ChatSurface.tsx:2158).
    assert_eq!(compact::COMPACT_TEXT, "/compact");
    assert_eq!(compact::COMPACTING_TIMEOUT_MS, 120_000);
    assert_eq!(
        compact::COMPACT_TITLE,
        "Compact this session \u{2014} summarize prior turns to free up context"
    );
}

#[test]
fn compact_boundaries_count_only_compact_boundary_entries() {
    // `systemEntries.filter((e) => e.kind === "compact_boundary").length`
    // (ChatSurface.tsx:2129).
    assert_eq!(compact::compact_boundaries(&[]), 0);
    let entries = [
        entry("compact_boundary"),
        entry("status"),
        entry("compact_boundary"),
        entry("info"),
        entry("rate_limit"),
    ];
    assert_eq!(compact::compact_boundaries(&entries), 2);
}

/// The session as the completion effect reads it.
fn at(pending: bool, boundaries: usize, completed_at: Option<f64>) -> TurnFacts {
    TurnFacts {
        pending,
        boundaries,
        completed_at,
    }
}

#[test]
fn start_compaction_refuses_while_compacting_or_mid_turn() {
    // `if (compacting || session.pending) return;` (ChatSurface.tsx:2154).
    let mut c = Compaction::default();
    assert!(!c.compacting());
    assert!(!c.start(at(true, 0, None)), "mid-turn");
    assert!(!c.compacting());
    assert!(c.start(at(false, 3, None)));
    assert!(c.compacting());
    assert!(!c.start(at(false, 3, None)), "already compacting");
}

#[test]
fn a_new_boundary_finishes_the_compaction() {
    // `compactBoundaryCount > compactStartCountRef.current` (:2167).
    let mut c = Compaction::default();
    assert!(c.start(at(false, 2, None)));
    assert!(!c.observe(at(false, 2, None)), "nothing yet");
    assert!(!c.observe(at(true, 2, None)), "the turn runs");
    assert!(c.observe(at(true, 3, None)), "the boundary lands mid-turn");
    assert!(!c.compacting());
    assert!(
        !c.observe(at(false, 4, None)),
        "nothing runs: nothing finishes"
    );
}

#[test]
fn a_turn_that_ran_and_ended_finishes_it_without_a_boundary() {
    // `compactSawPendingRef.current && !session.pending` (:2168): an error
    // or a no-op compaction doesn't leave it latched.
    let mut c = Compaction::default();
    assert!(c.start(at(false, 0, Some(1.0))));
    assert!(
        !c.observe(at(false, 0, Some(1.0))),
        "the turn hasn't started"
    );
    assert!(!c.observe(at(true, 0, Some(1.0))));
    assert!(c.observe(at(false, 0, Some(1.0))), "the turn ended");
    assert!(!c.compacting());
    // A fresh start forgets the last turn.
    assert!(c.start(at(false, 0, Some(1.0))));
    assert!(
        !c.observe(at(false, 0, Some(1.0))),
        "no turn has run since this start"
    );
    assert!(c.compacting());
}

#[test]
fn a_turn_that_ran_between_two_reads_still_finishes_it() {
    // The edge React would render: `pending` went true and back before the
    // line read it again, but `lastTurnCompletedAt` moved (use-session's
    // `setPendingTracked` stamps it on the true→false edge).
    let mut c = Compaction::default();
    assert!(c.start(at(false, 0, None)));
    assert!(c.observe(at(false, 0, Some(5.0))));
    assert!(c.start(at(false, 0, Some(5.0))));
    assert!(!c.observe(at(false, 0, Some(5.0))));
    assert!(c.observe(at(false, 0, Some(9.0))));
    // Moved, but the next turn already runs: not until it ends.
    assert!(c.start(at(false, 0, Some(9.0))));
    assert!(!c.observe(at(true, 0, Some(12.0))));
    assert!(c.observe(at(false, 0, Some(12.0))));
}

#[test]
fn the_safety_net_lets_go() {
    // `setTimeout(() => setCompacting(false), 120_000)` (:2181).
    let mut c = Compaction::default();
    assert!(c.start(at(false, 0, None)));
    c.time_out();
    assert!(!c.compacting());
    assert!(c.start(at(false, 0, None)), "a new compaction can start");
}

fn reply(status: u16, body: Value) -> FetchOutcome {
    FetchOutcome::Response {
        status,
        body: body.to_string(),
    }
}

#[test]
fn the_probe_reply_lists_results_or_names_its_error() {
    // ModelPicker.tsx:343–358.
    let ok = more::probe_from(&reply(
        200,
        json!({ "results": [
            { "value": "claude-opus-4-8", "displayName": "Opus 4.8", "description": "d", "ok": true },
            { "value": "claude-haiku-4-5", "displayName": "Haiku 4.5", "ok": false, "error": "not on your plan" },
            { "displayName": "no value" },
        ] }),
    ))
    .unwrap();
    assert_eq!(
        ok,
        vec![
            ProbeResult {
                value: "claude-opus-4-8".into(),
                display_name: "Opus 4.8".into(),
                description: "d".into(),
                ok: true,
                error: None,
            },
            ProbeResult {
                value: "claude-haiku-4-5".into(),
                display_name: "Haiku 4.5".into(),
                description: String::new(),
                ok: false,
                error: Some("not on your plan".into()),
            },
        ]
    );
    // `Array.isArray(data.results) ? data.results : []`.
    assert_eq!(more::probe_from(&reply(200, json!({}))), Ok(vec![]));
    assert_eq!(
        more::probe_from(&reply(200, json!({ "results": "x" }))),
        Ok(vec![])
    );
    // `!r.ok`: the body's `error`, else `HTTP <status>`.
    assert_eq!(
        more::probe_from(&reply(500, json!({ "error": "probe failed" }))),
        Err("probe failed".into())
    );
    assert_eq!(
        more::probe_from(&reply(502, json!({ "error": null }))),
        Err("HTTP 502".into())
    );
    assert_eq!(
        more::probe_from(&FetchOutcome::Response {
            status: 503,
            body: "<html>".into()
        }),
        Err("HTTP 503".into())
    );
    assert_eq!(
        more::probe_from(&reply(500, Value::Null)),
        Err("Cannot read properties of null (reading 'error')".into())
    );
    // `.catch`: the error's message.
    assert_eq!(
        more::probe_from(&FetchOutcome::Failed("Failed to fetch".into())),
        Err("Failed to fetch".into())
    );
    assert_eq!(
        more::probe_from(&reply(200, Value::Null)),
        Err("Cannot read properties of null (reading 'results')".into())
    );
    assert!(
        more::probe_from(&FetchOutcome::Response {
            status: 200,
            body: "not json".into()
        })
        .is_err(),
        "`r.json()` rejects"
    );
}

#[test]
fn the_probe_runs_once_per_expanded_picker() {
    // `probing = moreExpanded && probeResults === null && probeError ===
    // null` and the effect's guard (ModelPicker.tsx:335, :338).
    let mut p = Probe::default();
    assert!(!p.probing() && !p.wants_fetch(), "collapsed");
    p.expanded = true;
    assert!(p.probing() && p.wants_fetch());
    p.results = Some(vec![]);
    assert!(!p.probing() && !p.wants_fetch(), "answered");
    p.results = None;
    p.error = Some(String::new());
    assert!(
        !p.probing() && !p.wants_fetch(),
        "an empty error is still one"
    );
}
