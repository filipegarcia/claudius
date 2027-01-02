//! The Cost page's rules ([`CostPage`]) without GPUI: what each hook and
//! button asks for, how the answers land, what mounts with each toggle,
//! the sessions table's sort and pages, the limits panel's hydration and
//! save, and the price refresh.

use claudius_cost::data::Saved;
use claudius_cost::page::{CostPage, PAGE_SIZE, Reply, Req, Scope, SessionTable, SortKey, View};
use claudius_cost::types::{
    AuditEvent, ByDay, BySession, CostReport, Limits, LimitsInput, LimitsState, LoopRow,
};
use serde_json::json;

const CWD: &str = "/Users/demo/src/claudius";

fn report(today: f64) -> CostReport {
    CostReport {
        total_usd: 10.0,
        today_usd: today,
        by_day: vec![ByDay {
            date: "2026-12-06".into(),
            usd: today,
            input_tokens: 1.0,
            output_tokens: 1.0,
        }],
        ..CostReport::default()
    }
}

fn mounted() -> (CostPage, Vec<Req>) {
    CostPage::new(Some(CWD.into()))
}

fn cost_ticket(out: &[Req]) -> u64 {
    out.iter()
        .find_map(|r| match r {
            Req::Cost { ticket, .. } => Some(*ticket),
            _ => None,
        })
        .expect("a cost request")
}

#[test]
fn mounting_asks_for_the_report_the_prices_and_the_loops() {
    let (p, out) = mounted();
    assert_eq!(
        out,
        vec![
            Req::Cost {
                ticket: 1,
                cwd: CWD.into()
            },
            Req::PriceStatus,
            Req::Loops {
                ticket: 1,
                cwd: CWD.into()
            },
        ]
    );
    assert!(p.loading);
    assert_eq!(p.view, View::Spend);
    assert_eq!(p.scope, Scope::Workspace);
    assert!(p.data.is_none() && p.error.is_none());
    assert!(p.spend.as_ref().is_some_and(|b| b.loops.rows.is_none()));
    assert!(p.limits.is_none());
}

#[test]
fn without_a_cwd_nothing_is_asked_until_one_comes() {
    let (mut p, out) = CostPage::new(None);
    assert_eq!(out, vec![Req::PriceStatus]);
    assert!(p.loading);
    // The poll's refresh asks nothing either.
    assert_eq!(p.refresh(), Vec::new());
    let out = p.set_cwd(Some(CWD.into()));
    assert!(matches!(&out[..], [Req::Cost { cwd, .. }, Req::Loops { .. }] if cwd == CWD));
    assert_eq!(p.set_cwd(Some(CWD.into())), Vec::new());
}

#[test]
fn the_report_lands_and_an_error_keeps_the_last_one() {
    let (mut p, out) = mounted();
    let t = cost_ticket(&out);
    p.reply(Reply::Cost(t, Ok(report(2.0))));
    assert!(!p.loading);
    assert_eq!(p.today_usd(), 2.0);
    let out = p.refresh();
    assert!(p.loading);
    let t2 = cost_ticket(&out);
    assert_ne!(t, t2);
    p.reply(Reply::Cost(t2, Err("HTTP 500".into())));
    assert!(!p.loading);
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    assert_eq!(p.today_usd(), 2.0, "the data stays");
    // A later success clears the error.
    let t3 = cost_ticket(&p.refresh());
    p.reply(Reply::Cost(t3, Ok(report(3.0))));
    assert_eq!(p.error, None);
    assert_eq!(p.today_usd(), 3.0);
}

#[test]
fn a_superseded_request_is_dropped() {
    let (mut p, out) = mounted();
    let old = cost_ticket(&out);
    let new = cost_ticket(&p.refresh());
    p.reply(Reply::Cost(old, Ok(report(9.0))));
    assert!(p.data.is_none());
    assert!(p.loading, "the aborted fetch doesn't end the loading");
    p.reply(Reply::Cost(new, Ok(report(1.0))));
    assert_eq!(p.today_usd(), 1.0);
    assert!(!p.loading);
}

#[test]
fn a_new_cwd_refetches_without_the_loading_flag() {
    let (mut p, out) = mounted();
    p.reply(Reply::Cost(cost_ticket(&out), Ok(report(1.0))));
    let out = p.set_cwd(Some("/other".into()));
    assert!(
        !p.loading,
        "the effect re-runs; only refresh() sets loading"
    );
    assert!(
        matches!(&out[..], [Req::Cost { cwd, .. }, Req::Loops { cwd: l, .. }] if cwd == "/other" && l == "/other")
    );
}

#[test]
fn the_loops_land_on_their_mount_only() {
    let (mut p, out) = mounted();
    let rows = vec![LoopRow {
        session_id: "11111111-aaaa".into(),
        run_count: 3.0,
        ..LoopRow::default()
    }];
    let Req::Loops { ticket, .. } = out[2].clone() else {
        panic!("loops")
    };
    p.reply(Reply::Loops(ticket, Ok(Some(rows.clone()))));
    assert_eq!(p.spend.as_ref().unwrap().loops.rows, Some(rows.clone()));
    p.reply(Reply::Loops(ticket, Err("HTTP 400".into())));
    let b = p.spend.as_ref().unwrap();
    assert_eq!(b.loops.error.as_deref(), Some("HTTP 400"));
    assert_eq!(b.loops.rows, Some(rows.clone()), "the rows stay");
    // A later answer clears the error.
    p.reply(Reply::Loops(ticket, Ok(Some(rows.clone()))));
    assert_eq!(p.spend.as_ref().unwrap().loops.error, None);
    // Switching away and back mounts a new breakdown: the old answer is
    // dropped, the new one asks again.
    p.set_scope(Scope::Account);
    assert!(p.spend.is_none());
    let out = p.set_scope(Scope::Workspace);
    let Some(Req::Loops { ticket: t2, .. }) = out.first().cloned() else {
        panic!("loops again: {out:?}")
    };
    assert_ne!(t2, ticket);
    p.reply(Reply::Loops(ticket, Ok(Some(Vec::new()))));
    assert_eq!(p.spend.as_ref().unwrap().loops.rows, None);
    p.reply(Reply::Loops(t2, Ok(Some(Vec::new()))));
    assert_eq!(p.spend.as_ref().unwrap().loops.rows, Some(Vec::new()));
    assert_eq!(p.spend.as_ref().unwrap().loops.error, None);
}

#[test]
fn the_toggles_mount_and_unmount() {
    let (mut p, _) = mounted();
    assert_eq!(p.set_view(View::Spend), Vec::new());
    assert_eq!(p.set_scope(Scope::Workspace), Vec::new());
    let out = p.set_view(View::Limits);
    assert!(matches!(&out[..], [Req::Limits { cwd, .. }] if cwd == CWD));
    assert!(p.spend.is_none());
    assert!(p.limits.as_ref().is_some_and(|l| l.loading));
    // The scope is kept (the toggle hides on Limits); back on Spend the
    // body mounts again.
    let out = p.set_view(View::Spend);
    assert!(matches!(&out[..], [Req::Loops { .. }]));
    assert!(p.limits.is_none());
    p.set_scope(Scope::Account);
    assert!(p.spend.is_none());
    // Limits from the account scope, then back: still the account card.
    p.set_view(View::Limits);
    assert_eq!(p.set_view(View::Spend), Vec::new());
    assert!(p.spend.is_none());
}

fn session(id: &str, last: f64, first: f64, turns: f64, usd: f64) -> BySession {
    BySession {
        session_id: id.into(),
        last_seen_ms: last,
        first_seen_ms: first,
        num_turns: turns,
        total_usd: usd,
        ..BySession::default()
    }
}

fn ids(v: Vec<&BySession>) -> Vec<String> {
    v.into_iter().map(|s| s.session_id.clone()).collect()
}

#[test]
fn the_sessions_table_sorts_as_the_ts() {
    let rows = vec![
        session("a", 3.0, 1.0, 5.0, 0.5),
        session("b", 1.0, 3.0, 9.0, 2.0),
        session("c", 2.0, 2.0, 5.0, 2.0),
    ];
    let mut t = SessionTable::default();
    assert_eq!((t.sort_key, t.dir, t.page), (SortKey::TotalUsd, -1, 0));
    // Cost descending, ties in their order (a stable sort).
    assert_eq!(ids(t.sorted(&rows)), ["b", "c", "a"]);
    t.toggle(SortKey::TotalUsd);
    assert_eq!(t.dir, 1);
    assert_eq!(ids(t.sorted(&rows)), ["a", "b", "c"]);
    t.toggle(SortKey::TotalUsd);
    assert_eq!(t.dir, -1);
    t.toggle(SortKey::NumTurns);
    assert_eq!((t.sort_key, t.dir), (SortKey::NumTurns, -1));
    assert_eq!(ids(t.sorted(&rows)), ["b", "a", "c"]);
    t.toggle(SortKey::LastSeenMs);
    assert_eq!(ids(t.sorted(&rows)), ["a", "c", "b"]);
    t.toggle(SortKey::FirstSeenMs);
    assert_eq!(ids(t.sorted(&rows)), ["b", "c", "a"]);
    t.toggle(SortKey::FirstSeenMs);
    assert_eq!(ids(t.sorted(&rows)), ["a", "c", "b"]);
    assert_eq!(
        SortKey::COLUMNS.map(|c| c.1),
        ["Last activity", "First seen", "Turns", "Cost"]
    );
}

#[test]
fn the_sessions_table_pages() {
    let rows: Vec<BySession> = (0..61)
        .map(|i| session(&format!("s{i:02}"), 0.0, 0.0, 0.0, f64::from(100 - i)))
        .collect();
    assert_eq!(SessionTable::total_pages(0), 1);
    assert_eq!(SessionTable::total_pages(25), 1);
    assert_eq!(SessionTable::total_pages(26), 2);
    assert_eq!(SessionTable::total_pages(61), 3);
    let mut t = SessionTable::default();
    assert_eq!(t.slice(&rows).len(), PAGE_SIZE);
    t.prev();
    assert_eq!(t.page, 0);
    t.next(rows.len());
    t.next(rows.len());
    assert_eq!(t.page, 2);
    t.next(rows.len());
    assert_eq!(t.page, 2, "Next is off on the last page");
    assert_eq!(
        ids(t.slice(&rows)),
        [
            "s50", "s51", "s52", "s53", "s54", "s55", "s56", "s57", "s58", "s59", "s60"
        ]
    );
    // Sorting keeps the page.
    t.toggle(SortKey::TotalUsd);
    assert_eq!(t.page, 2);
    t.prev();
    assert_eq!(t.page, 1);
    // A page past the rows shows none (the table's "No sessions.").
    t.page = 5;
    assert!(t.slice(&rows).is_empty());
}

#[test]
fn the_table_actions_reach_the_mounted_table() {
    let (mut p, out) = mounted();
    let mut r = report(1.0);
    r.by_session = (0..30)
        .map(|i| session(&format!("s{i}"), 0.0, 0.0, 0.0, 1.0))
        .collect();
    p.reply(Reply::Cost(cost_ticket(&out), Ok(r)));
    p.table(|t, n| t.next(n));
    assert_eq!(p.spend.as_ref().unwrap().table.page, 1);
    p.table(|t, n| t.next(n));
    assert_eq!(p.spend.as_ref().unwrap().table.page, 1);
    // The table's state goes with its mount.
    p.set_view(View::Limits);
    p.set_view(View::Spend);
    assert_eq!(p.spend.as_ref().unwrap().table, SessionTable::default());
}

fn limits_state(daily: f64) -> LimitsState {
    LimitsState {
        limits: Limits {
            project_daily_usd: Some(daily),
            session_usd: Some(5.0),
            max_web_searches: Some(0.0),
            max_subagents: None,
        },
        overrides: serde_json::Map::new(),
        audit: (0..30)
            .map(|i| AuditEvent {
                ts: format!("t{i}"),
                kind: "breach".into(),
                scope: "project".into(),
                ..AuditEvent::default()
            })
            .collect(),
    }
}

fn limits_ticket(out: &[Req]) -> u64 {
    match out {
        [Req::Limits { ticket, .. }] => *ticket,
        _ => panic!("a limits request: {out:?}"),
    }
}

#[test]
fn the_limits_panel_fills_its_inputs_and_saves() {
    let (mut p, out) = mounted();
    p.reply(Reply::Cost(cost_ticket(&out), Ok(report(26.0))));
    let t = limits_ticket(&p.set_view(View::Limits));
    // Save is off while loading.
    assert_eq!(p.save_limits(), Vec::new());
    p.reply(Reply::Limits(t, Ok(Some(limits_state(25.0)))));
    let l = p.limits.as_ref().unwrap();
    assert!(!l.loading);
    assert_eq!(l.inputs, ["25", "5", "", ""].map(String::from));
    assert_eq!(l.hydrated, 1);
    assert!(l.project_breached(p.today_usd()));
    assert!(!l.project_breached(24.99));
    // The newest 25, newest first.
    let audit = l.audit_rows();
    assert_eq!(audit.len(), 25);
    assert_eq!(audit[0].ts, "t29");
    assert_eq!(audit[24].ts, "t5");
    p.set_input(2, " 50 ");
    p.set_input(3, "10");
    p.set_input(9, "ignored");
    let out = p.save_limits();
    assert_eq!(
        out,
        vec![Req::SaveLimits {
            ticket: t,
            cwd: CWD.into(),
            limits: LimitsInput {
                project_daily_usd: 25.0,
                session_usd: 5.0,
                max_web_searches: 50.0,
                max_subagents: 10.0,
                base: Some([25.0, 5.0, 0.0, 0.0]),
            },
        }]
    );
    assert!(p.limits.as_ref().unwrap().saving);
    assert_eq!(p.save_limits(), Vec::new(), "Save is off while saving");
    let mut saved = limits_state(25.0);
    saved.limits.max_web_searches = Some(50.0);
    saved.limits.max_subagents = Some(10.0);
    p.reply(Reply::SaveLimits(t, Ok(Saved::Ok(Some(saved)))));
    let l = p.limits.as_ref().unwrap();
    assert!(!l.saving);
    assert_eq!(l.saved_tick, 1);
    assert_eq!(l.hydrated, 2);
    assert_eq!(l.inputs, ["25", "5", "50", "10"].map(String::from));
}

#[test]
fn an_input_that_isnt_an_amount_is_said_and_nothing_is_saved() {
    for (i, text) in [
        (0, "0,50"),
        (0, "$5"),
        (1, "1,000"),
        (1, "-5"),
        (1, "1e400"),
        (2, "0.5"),
        (3, "ten"),
    ] {
        let (mut p, _) = mounted();
        let ticket = limits_ticket(&p.set_view(View::Limits));
        p.reply(Reply::Limits(ticket, Ok(Some(limits_state(25.0)))));
        p.set_input(i, text);
        assert_eq!(p.save_limits(), Vec::new(), "{text}");
        let l = p.limits.as_ref().unwrap();
        assert!(l.error.as_deref().unwrap().contains("must be"), "{text}");
        assert!(!l.saving);
        assert_eq!(l.inputs[i], text);
        p.set_input(i, "20");
        assert_eq!(p.save_limits().len(), 1);
    }
}

#[test]
fn a_failed_save_keeps_the_inputs_surfaces_error_and_hides_saved() {
    let (mut p, _) = mounted();
    let t = limits_ticket(&p.set_view(View::Limits));
    p.reply(Reply::Limits(t, Ok(Some(limits_state(0.0)))));
    // First save succeeds -> "Saved." shows (`saved_tick == 1`).
    p.set_input(0, "7");
    p.save_limits();
    p.reply(Reply::SaveLimits(t, Ok(Saved::Ok(None))));
    let l = p.limits.as_ref().unwrap();
    assert_eq!(l.saved_tick, 1);
    assert_eq!(l.error, None);
    assert!(l.state.is_none());
    assert_eq!(l.inputs[0], "7");
    assert_eq!(l.project_cap(), 0.0);
    // Refused save hides the earlier "Saved.", surfaces the server's error,
    // and keeps the user's edited inputs.
    p.set_input(0, "12");
    p.save_limits();
    p.reply(Reply::SaveLimits(
        t,
        Err("Couldn't save limits: read-only fs".into()),
    ));
    let l = p.limits.as_ref().unwrap();
    assert_eq!((l.saving, l.saved_tick), (false, 0));
    assert_eq!(
        l.error.as_deref(),
        Some("Couldn't save limits: read-only fs")
    );
    assert_eq!(l.inputs[0], "12");
    // A subsequent successful save clears the error and shows "Saved." again.
    p.save_limits();
    p.reply(Reply::SaveLimits(
        t,
        Ok(Saved::Ok(Some(limits_state(12.0)))),
    ));
    let l = p.limits.as_ref().unwrap();
    assert_eq!((l.saving, l.saved_tick), (false, 1));
    assert_eq!(l.error, None);
    // Legacy Saved::NotOk also clears saved_tick.
    p.save_limits();
    p.reply(Reply::SaveLimits(t, Ok(Saved::NotOk)));
    let l = p.limits.as_ref().unwrap();
    assert_eq!((l.saving, l.saved_tick), (false, 0));
}

#[test]
fn the_limits_errors_and_stale_answers() {
    let (mut p, _) = mounted();
    let t = limits_ticket(&p.set_view(View::Limits));
    p.reply(Reply::Limits(t, Err("HTTP 400".into())));
    let l = p.limits.as_ref().unwrap();
    assert_eq!(l.error.as_deref(), Some("HTTP 400"));
    assert!(!l.loading);
    assert_eq!(l.hydrated, 0);
    // Nothing is saved over caps that weren't read.
    p.set_input(0, "1");
    assert_eq!(p.save_limits(), Vec::new());
    let l = p.limits.as_ref().unwrap();
    assert!(l.error.as_deref().unwrap().contains("nothing was saved"));
    // A `null` state: no hydration, the error cleared.
    p.reply(Reply::Limits(t, Ok(None)));
    assert_eq!(p.limits.as_ref().unwrap().error, None);
    assert_eq!(p.limits.as_ref().unwrap().hydrated, 0);
    // A remount drops the old panel's answers.
    p.set_view(View::Spend);
    let t2 = limits_ticket(&p.set_view(View::Limits));
    p.reply(Reply::Limits(t, Ok(Some(limits_state(3.0)))));
    assert!(p.limits.as_ref().unwrap().state.is_none());
    assert!(p.limits.as_ref().unwrap().loading);
    p.reply(Reply::SaveLimits(t, Ok(Saved::Ok(Some(limits_state(3.0))))));
    assert_eq!(p.limits.as_ref().unwrap().saved_tick, 0);
    p.reply(Reply::Limits(t2, Ok(Some(limits_state(3.0)))));
    assert_eq!(p.limits.as_ref().unwrap().project_cap(), 3.0);
    // Inputs elsewhere go nowhere.
    p.set_view(View::Spend);
    p.set_input(0, "1");
    assert_eq!(p.save_limits(), Vec::new());
}

#[test]
fn refreshing_prices() {
    let (mut p, _) = mounted();
    p.price_msg = Some("old".into());
    assert_eq!(p.refresh_prices(), vec![Req::RefreshPrices]);
    assert!(p.price_busy);
    assert_eq!(p.price_msg, None);
    assert_eq!(p.refresh_prices(), Vec::new(), "disabled while busy");
    // It worked: the message, the status again, and the report repriced.
    let out = p.reply(Reply::RefreshPrices(Ok(json!({"ok": true, "models": 87}))));
    assert_eq!(out.len(), 2);
    assert_eq!(out[0], Req::PriceStatus);
    assert!(matches!(out[1], Req::Cost { .. }));
    assert!(p.loading);
    assert!(!p.price_busy);
    assert_eq!(p.price_msg.as_deref(), Some("Updated 87 prices"));
    // It didn't: the reason, or "Refresh failed".
    p.refresh_prices();
    let out = p.reply(Reply::RefreshPrices(Ok(
        json!({"ok": false, "models": 84, "reason": "offline"}),
    )));
    assert_eq!(out, Vec::new());
    assert_eq!(p.price_msg.as_deref(), Some("offline"));
    p.refresh_prices();
    p.reply(Reply::RefreshPrices(Ok(json!({"ok": false}))));
    assert_eq!(p.price_msg.as_deref(), Some("Refresh failed"));
    p.refresh_prices();
    p.reply(Reply::RefreshPrices(Err("Failed to fetch".into())));
    assert_eq!(p.price_msg.as_deref(), Some("Failed to fetch"));
    assert!(!p.price_busy);
}

#[test]
fn the_price_status_keeps_the_last_good_one() {
    let (mut p, _) = mounted();
    let s = claudius_cost::types::PricingStatus {
        source: "cache".into(),
        models: json!(87),
        fetched_at: None,
    };
    p.reply(Reply::PriceStatus(Some(s.clone())));
    p.reply(Reply::PriceStatus(None));
    assert_eq!(p.price_status, Some(s));
}

/// GF205: another folder's limits are its own: until they are read there is
/// nothing to save, and the last folder's late answers change nothing.
#[test]
fn another_folder_starts_its_limits_over() {
    let (mut p, _) = mounted();
    let old = limits_ticket(&p.set_view(View::Limits));
    p.reply(Reply::Limits(old, Ok(Some(limits_state(25.0)))));
    p.set_input(0, "99");
    let out = p.set_cwd(Some("/other".into()));
    let new = out
        .iter()
        .find_map(|r| match r {
            Req::Limits { ticket, cwd } => Some((*ticket, cwd.clone())),
            _ => None,
        })
        .expect("the new folder's limits");
    assert_eq!(new.1, "/other");
    assert_ne!(new.0, old);
    assert!(p.limits.as_ref().unwrap().loading);
    assert_eq!(p.save_limits(), Vec::new(), "not the old folder's 99");
    p.reply(Reply::Limits(old, Ok(Some(limits_state(25.0)))));
    assert!(p.limits.as_ref().unwrap().loading, "a late answer");
    assert_eq!(p.save_limits(), Vec::new());
    p.reply(Reply::Limits(new.0, Ok(Some(limits_state(7.0)))));
    assert_eq!(p.limits.as_ref().unwrap().inputs[0], "7");
}
