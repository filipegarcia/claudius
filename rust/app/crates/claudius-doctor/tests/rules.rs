//! The Doctor page's rules (app/doctor/page.tsx): how a report is read, the
//! grouping by `Check.category`, the rows' Fix and link, the runs (a Re-run
//! drops the run in flight), the fix flow and the `?section=prompt-audit`
//! scroll.

use claudius_doctor::fixture;
use claudius_doctor::page::{AUDIT_EMPTY, DoctorPage, Reply, Req, ScrollTarget};
use claudius_doctor::types::{
    ApiConnectivityReport, CONFIG_FILES, Check, CheckLink, ConnectivityState, PROMPT_AUDIT, Report,
    Status,
};
use serde_json::{Value, json};

fn report(v: Value) -> Report {
    Report::from_value(&v)
}

fn loaded(v: Value) -> DoctorPage {
    let (mut p, out) = DoctorPage::new(None);
    assert_eq!(
        out,
        [Req::Report { ticket: 1 }, Req::Connectivity { ticket: 1 },]
    );
    assert!(p.reply(Reply::Report(1, Ok(Some(report(v))))).is_empty());
    p
}

fn ids(checks: &[&Check]) -> Vec<String> {
    checks.iter().map(|c| c.id.clone()).collect()
}

#[test]
fn a_report_reads_as_the_page_reads_it() {
    let r = report(json!({
        "runtime": {"node": "22.12.0", "platform": "darwin", "arch": "arm64"},
        "sdk": {"version": "0.3.299"},
        "checks": [
            {"id": "node", "label": "Node.js", "status": "ok", "detail": "v22.12.0"},
            {"id": "projects-dir", "label": "~/.claude/projects", "status": "warn",
             "detail": "missing", "fixable": true},
            {"id": "x", "label": "L", "status": "fail", "detail": "",
             "link": {"href": "/settings", "label": "Open"}, "category": "prompt-audit"},
        ],
    }));
    assert_eq!(r.runtime.node, "22.12.0");
    assert_eq!(r.runtime.platform, "darwin");
    assert_eq!(r.runtime.arch, "arm64");
    assert_eq!(r.sdk_shown(), "0.3.299");
    assert_eq!(r.checks.len(), 3);
    assert_eq!(
        r.checks[0],
        Check {
            id: "node".into(),
            label: "Node.js".into(),
            status: Status::Ok,
            detail: Some("v22.12.0".into()),
            fixable: false,
            link: None,
            category: None,
        }
    );
    assert!(r.checks[1].fixable);
    assert_eq!(r.checks[1].status, Status::Warn);
    // `{c.detail && …}`: an empty detail draws nothing.
    assert_eq!(r.checks[2].detail, None);
    assert_eq!(r.checks[2].status, Status::Fail);
    assert_eq!(
        r.checks[2].link,
        Some(CheckLink {
            href: "/settings".into(),
            label: "Open".into()
        })
    );
    assert!(r.checks[2].is_prompt_audit());
}

#[test]
fn odd_fields_read_as_js_reads_them() {
    // `report.sdk.version ?? "—"`: null or missing.
    assert_eq!(
        report(json!({"sdk": {"version": null}})).sdk_shown(),
        "\u{2014}"
    );
    assert_eq!(report(json!({"sdk": {}})).sdk_shown(), "\u{2014}");
    assert_eq!(report(json!({})).sdk_shown(), "\u{2014}");
    // A number renders as its text; `false` renders nothing (but isn't
    // nullish).
    assert_eq!(report(json!({"sdk": {"version": 3}})).sdk_shown(), "3");
    assert_eq!(report(json!({"sdk": {"version": false}})).sdk_shown(), "");
    // An empty runtime is ""s (the Rust server's `node` without a node).
    let r = report(json!({"runtime": {"node": ""}, "checks": "nope"}));
    assert_eq!(r.runtime.node, "");
    assert!(r.checks.is_empty());
    let c = Check::from_value(&json!({
        "id": 7, "label": 8, "status": "great", "detail": 0,
        "fixable": "yes", "link": {"href": "/a"}, "category": 1,
    }));
    assert_eq!(c.id, "7");
    assert_eq!(c.label, "8");
    assert_eq!(c.status, Status::Other);
    assert!(!c.status.is_ok());
    // `0` is falsy: no detail line (React would print a bare `0` there;
    // the route only sends strings).
    assert_eq!(c.detail, None);
    assert!(c.fixable);
    assert_eq!(c.link.as_ref().map(|l| l.label.as_str()), Some(""));
    assert_eq!(c.category, None);
    assert!(!c.is_prompt_audit());
    let c = Check::from_value(&json!({"id": "a", "fixable": 0, "link": null, "detail": 12}));
    assert!(!c.fixable);
    assert_eq!(c.link, None);
    assert_eq!(c.detail.as_deref(), Some("12"));
    assert_eq!(c.status, Status::Other);
}

#[test]
fn the_checks_group_by_category() {
    let p = loaded(fixture::warnings());
    // "Checks": every check but the prompt audits, in the route's order.
    assert_eq!(
        ids(&p.general()),
        [
            "node",
            "agent-sdk",
            "auth",
            "claude-dir",
            "projects-dir",
            "git",
            "claude-md-size:wks_3f2a9c81d0e4",
            "telemetry-env:wks_3f2a9c81d0e4",
        ]
    );
    assert_eq!(
        ids(&p.audit()),
        [
            "prompt-audit:wks_3f2a9c81d0e4",
            "prompt-audit:wks_8b1d55e07a29"
        ]
    );
    assert!(
        p.audit()
            .iter()
            .all(|c| c.category.as_deref() == Some(PROMPT_AUDIT))
    );
    // No prompt-audit sources: an empty section (its note).
    let p = loaded(fixture::failures());
    assert!(p.audit().is_empty());
    assert_eq!(p.general().len(), 7);
    assert_eq!(
        AUDIT_EMPTY,
        "No CLAUDE.md files, skills, agents, commands, or saved memories found to audit yet."
    );
    // Nothing before a report.
    let (p, _) = DoctorPage::new(None);
    assert!(p.general().is_empty() && p.audit().is_empty());
    // Only the exact category groups (general has category === undefined).
    let p = loaded(json!({"checks": [
        {"id": "g"},
        {"id": "a", "category": "Prompt-Audit"},
        {"id": "c", "category": "config-files"},
        {"id": "b", "category": "prompt-audit"},
    ]}));
    assert_eq!(ids(&p.general()), ["g"]);
    assert_eq!(ids(&p.config_files()), ["c"]);
    assert_eq!(ids(&p.audit()), ["b"]);
}

#[test]
fn a_row_offers_its_fix_or_link_only_while_not_ok() {
    let c = |status: &str, fixable: bool, link: bool| {
        let mut v = json!({"id": "x", "label": "~/.claude", "status": status, "fixable": fixable});
        if link {
            v["link"] = json!({"href": "/w/memory", "label": "Review in Memory"});
        }
        Check::from_value(&v)
    };
    assert!(DoctorPage::shows_fix(&c("warn", true, false)));
    assert!(DoctorPage::shows_fix(&c("fail", true, false)));
    assert!(DoctorPage::shows_fix(&c("other", true, false)));
    assert!(!DoctorPage::shows_fix(&c("ok", true, false)));
    assert!(!DoctorPage::shows_fix(&c("warn", false, false)));
    assert!(DoctorPage::shows_link(&c("warn", false, true)));
    assert!(DoctorPage::shows_link(&c("fail", false, true)));
    assert!(!DoctorPage::shows_link(&c("ok", false, true)));
    assert!(!DoctorPage::shows_link(&c("warn", false, false)));
    // Both can show.
    let both = c("warn", true, true);
    assert!(DoctorPage::shows_fix(&both) && DoctorPage::shows_link(&both));
    assert_eq!(
        DoctorPage::fix_title(&both),
        "Create the missing directory for \"~/.claude\""
    );
}

#[test]
fn a_run_loads_and_errors_as_the_effect() {
    let (mut p, out) = DoctorPage::new(None);
    assert!(p.loading);
    assert_eq!(
        out,
        [Req::Report { ticket: 1 }, Req::Connectivity { ticket: 1 },]
    );
    assert_eq!(p.report, None);
    // An error: shown, loading over, nothing drawn below.
    p.reply(Reply::Report(1, Err("HTTP 500".into())));
    assert_eq!(p.error_shown(), Some("HTTP 500"));
    assert!(!p.loading);
    assert_eq!(p.report, None);
    // Re-run: loading again, the error kept until a run works.
    assert_eq!(
        p.refresh(),
        [Req::Report { ticket: 2 }, Req::Connectivity { ticket: 2 },]
    );
    assert!(p.loading);
    assert_eq!(p.error_shown(), Some("HTTP 500"));
    p.reply(Reply::Report(2, Ok(Some(report(fixture::all_green())))));
    assert_eq!(p.error, None);
    assert!(!p.loading);
    assert_eq!(p.report.as_ref().unwrap().checks.len(), 9);
    // A failed run keeps the report under the error.
    p.refresh();
    p.reply(Reply::Report(3, Err("Failed to fetch".into())));
    assert_eq!(p.error_shown(), Some("Failed to fetch"));
    assert!(p.report.is_some());
    // An empty message draws nothing (`{error && …}`).
    p.refresh();
    p.reply(Reply::Report(4, Err(String::new())));
    assert_eq!(p.error_shown(), None);
    // A falsy body: no report (the body draws nothing), no error.
    p.refresh();
    p.reply(Reply::Report(5, Ok(None)));
    assert_eq!(p.report, None);
    assert_eq!(p.error, None);
}

#[test]
fn a_rerun_drops_the_run_in_flight() {
    let (mut p, _) = DoctorPage::new(None);
    assert_eq!(
        p.refresh(),
        [Req::Report { ticket: 2 }, Req::Connectivity { ticket: 2 },]
    );
    // The aborted first run: its `.then` and its `finally` both skip.
    p.reply(Reply::Report(1, Ok(Some(report(fixture::failures())))));
    assert_eq!(p.report, None);
    assert!(p.loading);
    p.reply(Reply::Report(1, Err("HTTP 500".into())));
    assert_eq!(p.error, None);
    assert!(p.loading);
    p.reply(Reply::Report(2, Ok(Some(report(fixture::all_green())))));
    assert!(!p.loading);
    assert_eq!(p.report.as_ref().unwrap().sdk_shown(), "0.3.299");
}

#[test]
fn a_fix_runs_then_reruns() {
    let mut p = loaded(fixture::warnings());
    assert_eq!(
        p.fix("projects-dir"),
        [Req::Fix {
            id: "projects-dir".into()
        }]
    );
    assert_eq!(p.fixing_id.as_deref(), Some("projects-dir"));
    let row = p.general()[4].clone();
    assert_eq!(row.id, "projects-dir");
    assert!(p.fixing(&row));
    assert_eq!(p.fix_label(&row), "Fixing\u{2026}");
    let other = p.general()[3].clone();
    assert!(!p.fixing(&other));
    assert_eq!(p.fix_label(&other), "Fix");
    // Its own button is disabled meanwhile.
    assert!(p.fix("projects-dir").is_empty());
    // It worked: no longer fixing, and a Re-run.
    assert_eq!(
        p.reply(Reply::Fix(Ok(()))),
        [Req::Report { ticket: 2 }, Req::Connectivity { ticket: 2 },]
    );
    assert_eq!(p.fixing_id, None);
    assert!(p.loading);
    assert_eq!(p.fix_error, None);
}

#[test]
fn a_refused_fix_shows_its_error_until_the_next_fix() {
    let mut p = loaded(fixture::failures());
    p.fix("claude-dir");
    assert!(
        p.reply(Reply::Fix(Err(
            "EACCES: permission denied, mkdir '/x/.claude'".into()
        )))
        .is_empty()
    );
    assert_eq!(p.fixing_id, None);
    assert!(!p.loading, "no re-run");
    assert_eq!(
        p.fix_error_shown().as_deref(),
        Some("Fix failed: EACCES: permission denied, mkdir '/x/.claude'")
    );
    // A Re-run keeps it; the next fix clears it as it starts.
    p.refresh();
    p.reply(Reply::Report(2, Ok(Some(report(fixture::failures())))));
    assert!(p.fix_error_shown().is_some());
    p.fix("projects-dir");
    assert_eq!(p.fix_error, None);
    // `{fixError && …}`: an empty message draws nothing.
    p.reply(Reply::Fix(Err(String::new())));
    assert_eq!(p.fix_error_shown(), None);
}

#[test]
fn two_fixes_share_one_fixing_id() {
    let mut p = loaded(fixture::failures());
    p.fix("claude-dir");
    // Another row's button stays enabled: its fix takes `fixingId` over.
    assert_eq!(
        p.fix("projects-dir"),
        [Req::Fix {
            id: "projects-dir".into()
        }]
    );
    assert_eq!(p.fixing_id.as_deref(), Some("projects-dir"));
    // Whichever settles first clears it (`finally`), the other in flight.
    assert_eq!(
        p.reply(Reply::Fix(Ok(()))),
        [Req::Report { ticket: 2 }, Req::Connectivity { ticket: 2 },]
    );
    assert_eq!(p.fixing_id, None);
    assert_eq!(
        p.reply(Reply::Fix(Ok(()))),
        [Req::Report { ticket: 3 }, Req::Connectivity { ticket: 3 },]
    );
}

#[test]
fn the_deep_link_scrolls_each_time_a_report_lands() {
    let (mut p, _) = DoctorPage::new(Some(PROMPT_AUDIT.into()));
    assert_eq!(p.audit_scrolls, 0);
    p.reply(Reply::Report(1, Ok(Some(report(fixture::warnings())))));
    assert_eq!(p.audit_scrolls, 1);
    // A Re-run lands a new report: again.
    p.refresh();
    p.reply(Reply::Report(2, Ok(Some(report(fixture::warnings())))));
    assert_eq!(p.audit_scrolls, 2);
    // Not for an error, a dropped run or a falsy body.
    p.refresh();
    p.reply(Reply::Report(3, Err("HTTP 500".into())));
    p.refresh();
    p.reply(Reply::Report(3, Ok(Some(report(fixture::warnings())))));
    p.reply(Reply::Report(4, Ok(None)));
    assert_eq!(p.audit_scrolls, 2);
    // The section is read when the report lands.
    p.set_section(None);
    p.refresh();
    p.reply(Reply::Report(5, Ok(Some(report(fixture::warnings())))));
    assert_eq!(p.audit_scrolls, 2);
    p.set_section(Some(PROMPT_AUDIT.into()));
    assert_eq!(p.audit_scrolls, 2, "a section change alone scrolls nothing");
    p.refresh();
    p.reply(Reply::Report(6, Ok(Some(report(fixture::warnings())))));
    assert_eq!(p.audit_scrolls, 3);
    // Only that section.
    let (mut p, _) = DoctorPage::new(Some("checks".into()));
    p.reply(Reply::Report(1, Ok(Some(report(fixture::warnings())))));
    assert_eq!(p.audit_scrolls, 0);
    let (mut p, _) = DoctorPage::new(Some("Prompt-Audit".into()));
    p.reply(Reply::Report(1, Ok(Some(report(fixture::warnings())))));
    assert_eq!(p.audit_scrolls, 0);
    // `?section=config-files` deep link (CC 2.1.327).
    let (mut p, _) = DoctorPage::new(Some(CONFIG_FILES.into()));
    assert_eq!(p.config_files_scrolls, 0);
    p.reply(Reply::Report(1, Ok(Some(report(fixture::warnings())))));
    assert_eq!(p.config_files_scrolls, 1);
    assert_eq!(p.scroll_target, Some(ScrollTarget::ConfigFiles));
}

#[test]
fn api_connectivity_states_and_superseded_tickets() {
    let (mut p, _) = DoctorPage::new(None);
    assert_eq!(p.connectivity_state(), ConnectivityState::Testing);
    assert_eq!(p.connectivity_report(), None);

    // Ok report.
    let ok = ApiConnectivityReport::from_value(&fixture::api_connectivity_ok());
    p.reply(Reply::Connectivity(1, Ok(Some(ok.clone()))));
    assert_eq!(p.connectivity_state(), ConnectivityState::Ok);
    assert_eq!(p.connectivity_report(), Some(&ok));
    assert_eq!(p.connectivity_error(), None);

    // Re-run resets connectivity back to Testing until ticket 2 lands.
    p.refresh();
    assert_eq!(p.connectivity_state(), ConnectivityState::Testing);
    // Stale reply for ticket 1 is ignored.
    p.reply(Reply::Connectivity(1, Err("late".into())));
    assert_eq!(p.connectivity_state(), ConnectivityState::Testing);

    // Failed report with hint.
    let fail = ApiConnectivityReport::from_value(&fixture::api_connectivity_failed());
    p.reply(Reply::Connectivity(2, Ok(Some(fail.clone()))));
    assert_eq!(p.connectivity_state(), ConnectivityState::Fail);
    assert!(fail.hint.is_some());

    // Skipped report.
    p.refresh();
    let skipped = ApiConnectivityReport::from_value(&fixture::api_connectivity_skipped());
    p.reply(Reply::Connectivity(3, Ok(Some(skipped))));
    assert_eq!(p.connectivity_state(), ConnectivityState::Skipped);

    // Transport / HTTP error.
    p.refresh();
    p.reply(Reply::Connectivity(4, Err("HTTP 502".into())));
    assert_eq!(p.connectivity_state(), ConnectivityState::Error);
    assert_eq!(
        p.connectivity_error().as_deref(),
        Some("The test couldn't run: HTTP 502")
    );
}
