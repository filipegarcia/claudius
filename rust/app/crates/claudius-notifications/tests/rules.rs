//! The pure rules against the TS: the provider's version gate and its
//! selectors, the stream's envelopes, the auto-read gate, the `recent`
//! flips, `markSessionRead`'s cheap exit, `notificationPath` / `jumpTo`, the
//! drawer's rows (the peek, the expand threshold, the workspace label),
//! the clocks, and `shouldDeliverOsNotification` (its unit test, ported).

use std::collections::BTreeMap;

use claudius_notifications::center::{
    self, Body, Center, format_relative, format_waiting, row_model, title_attr,
};
use claudius_notifications::data::{self, read_counts, read_list, request};
use claudius_notifications::fixture::row;
use claudius_notifications::os::{DeliverInputs, NotifyState, should_deliver_os_notification};
use claudius_notifications::state::{
    Jump, Recent, StreamEvent, Unread, badge_label, jump_of, pick_path, same_session_visible,
    session_read_needed, stream_event, tab_badge_title,
};
use claudius_notifications::types::{NotificationRow, is_actionable_kind, kind_icon, rows_of};
use claudius_transport::Response;
use serde_json::{Value, json};

fn st(ws: &str, version: Value, total: Value, per: Value) -> Value {
    json!({"type": "state", "workspaceId": ws, "version": version, "totalUnread": total, "perSession": per})
}

#[test]
fn a_state_is_taken_only_when_newer() {
    let mut u = Unread::default();
    assert!(u.apply(&st("w1", json!(2), json!(4), json!({"s1": 3}))));
    assert_eq!(u.count("w1"), 4);
    assert!(
        !u.apply(&st("w1", json!(2), json!(9), json!({}))),
        "same version"
    );
    assert!(!u.apply(&st("w1", json!(1), json!(9), json!({}))), "older");
    assert_eq!(u.count("w1"), 4);
    assert!(u.apply(&st("w1", json!(3), json!(1), json!({}))));
    assert_eq!(u.count("w1"), 1);
    assert!(u.per_session("w1").is_empty());
    // No version: NaN, taken, and anything replaces it.
    assert!(u.apply(&st("w2", Value::Null, json!(2), json!({"a": 2}))));
    assert!(u.apply(&st("w2", json!(0), json!(5), json!({"a": 5}))));
    assert_eq!(u.count("w2"), 5);
    // No workspace id: nothing.
    assert!(!u.apply(&json!({"version": 9, "totalUnread": 1})));
    assert_eq!(u.count("nope"), 0);
}

#[test]
fn the_selectors_read_one_map() {
    let mut u = Unread::default();
    u.apply(&st("w1", json!(2), json!(3), json!({"s1": 2, "s2": 1})));
    u.apply(&st("w2", json!(5), json!(150), json!({"s9": 149})));
    u.apply(&st("w3", json!(1), json!(0), json!({})));
    assert_eq!(
        u.counts(),
        vec![("w1".into(), 3), ("w2".into(), 150), ("w3".into(), 0)]
    );
    assert_eq!(u.total_unread(), 153);
    assert_eq!(u.others_unread(Some("w1")), 150);
    assert_eq!(u.others_unread(None), 153);
    assert_eq!(u.state_version(), 8.);
    assert_eq!(u.with_unread(), vec!["w1".to_owned(), "w2".to_owned()]);
    assert_eq!(
        u.per_session("w1"),
        BTreeMap::from([("s1".into(), 2), ("s2".into(), 1)])
    );
    // Odd counts: whole parts, at least 0; non-numbers left out.
    u.apply(&st(
        "w4",
        json!(1),
        json!(2.9),
        json!({"a": "2", "b": 1.5, "c": -3}),
    ));
    assert_eq!(u.count("w4"), 2);
    assert_eq!(
        u.per_session("w4"),
        BTreeMap::from([("b".into(), 1), ("c".into(), 0)])
    );
}

#[test]
fn the_counts_answer_is_gated_state_by_state() {
    let mut u = Unread::default();
    u.apply(&st("w1", json!(5), json!(1), json!({})));
    assert!(u.apply_counts(&json!({"states": {
        "w1": st("w1", json!(4), json!(9), json!({})),
        "w2": st("w2", json!(1), json!(2), json!({})),
    }})));
    assert_eq!(u.count("w1"), 1);
    assert_eq!(u.count("w2"), 2);
    assert!(!u.apply_counts(&json!({"states": {"w1": st("w1", json!(5), json!(0), json!({}))}})));
    // An earlier state taken, the last one stale: still a change.
    let mut v = Unread::default();
    v.apply(&st("w1", json!(5), json!(1), json!({})));
    assert!(v.apply_counts(&json!({"states": {
        "w2": st("w2", json!(1), json!(2), json!({})),
        "w1": st("w1", json!(4), json!(0), json!({})),
    }})));
    assert!(!u.apply_counts(&json!({})));
    assert!(!u.apply_counts(&json!({"states": []})));
}

fn n(id: &str, ws: &str, sid: Option<&str>, kind: &str) -> NotificationRow {
    row(id, ws, sid, kind, "t", Some("b"), 0.)
}

#[test]
fn stream_messages_are_states_or_rows() {
    let s = stream_event(r#"{"type":"state","workspaceId":"w1","version":1}"#).unwrap();
    assert!(matches!(s, StreamEvent::State(v) if v["workspaceId"] == "w1"));
    let r = stream_event(
        r#"{"type":"notification","notification":{"id":"n1","workspaceId":"w1","sessionId":null,"runId":null,"jobId":null,"kind":"session_idle","title":"T","body":null,"payload":null,"createdAt":5,"readAt":null}}"#,
    )
    .unwrap();
    let StreamEvent::Notification(r) = r else {
        panic!("a row")
    };
    assert_eq!(r.id, "n1");
    assert!(r.unread());
    assert_eq!(r.created_at, 5.);
    assert_eq!(stream_event(r#"{"type":"count"}"#), None);
    assert_eq!(stream_event("nope"), None);
    assert_eq!(stream_event(r#"{"type":"notification"}"#), None);
}

#[test]
fn a_row_for_the_attended_session_is_read_on_arrival_unless_actionable() {
    let r = n("n1", "w1", Some("s1"), "session_idle");
    assert!(same_session_visible(&r, Some("w1"), Some("s1"), true));
    assert!(
        !same_session_visible(&r, Some("w1"), Some("s1"), false),
        "not attending"
    );
    assert!(
        !same_session_visible(&r, Some("w2"), Some("s1"), true),
        "other workspace"
    );
    assert!(
        !same_session_visible(&r, Some("w1"), Some("s2"), true),
        "other session"
    );
    assert!(!same_session_visible(&r, Some("w1"), None, true));
    for k in [
        "permission_request",
        "ask_user_question",
        "plan_approval_request",
    ] {
        assert!(!same_session_visible(
            &n("x", "w1", Some("s1"), k),
            Some("w1"),
            Some("s1"),
            true
        ));
    }
    assert!(!same_session_visible(
        &n("x", "w1", None, "session_idle"),
        Some("w1"),
        None,
        true
    ));
    let mut read = r.clone();
    read.read_at = Some(1.);
    assert!(!same_session_visible(&read, Some("w1"), Some("s1"), true));
}

#[test]
fn recent_keeps_fifty_newest_first_and_flips_reads() {
    let mut rec = Recent::default();
    for i in 0..55 {
        assert!(rec.push(n(&format!("n{i}"), "w1", Some("s1"), "session_idle"), None));
    }
    assert_eq!(rec.rows().len(), 50);
    assert_eq!(rec.rows()[0].id, "n54");
    assert!(
        !rec.push(n("n54", "w1", None, "session_idle"), None),
        "a held id"
    );
    assert!(rec.push(n("auto", "w1", Some("s1"), "session_idle"), Some(7.)));
    assert_eq!(rec.rows()[0].read_at, Some(7.));
    rec.mark_read("n54", 9.);
    rec.mark_read("auto", 10.);
    assert_eq!(rec.rows()[1].read_at, Some(9.));
    assert_eq!(rec.rows()[0].read_at, Some(7.), "readAt ?? now");

    let mut rec = Recent::default();
    rec.push(n("a", "w1", Some("s1"), "session_idle"), None);
    rec.push(n("b", "w1", Some("s1"), "permission_request"), None);
    rec.push(n("c", "w2", Some("s1"), "session_idle"), None);
    rec.push(n("d", "w1", Some("s2"), "session_idle"), None);
    assert!(rec.has_clearable("w1", "s1"));
    rec.mark_session("w1", "s1", 3.);
    fn read_of(rec: &Recent, id: &str) -> Option<f64> {
        rec.rows().iter().find(|r| r.id == id).unwrap().read_at
    }
    assert_eq!(read_of(&rec, "a"), Some(3.));
    assert_eq!(read_of(&rec, "b"), None, "actionable rows survive");
    assert_eq!(read_of(&rec, "c"), None);
    assert_eq!(read_of(&rec, "d"), None);
    assert!(!rec.has_clearable("w1", "s1"));
    rec.mark_all("w1", 4.);
    assert_eq!(read_of(&rec, "b"), Some(4.));
    assert_eq!(read_of(&rec, "d"), Some(4.));
    assert_eq!(read_of(&rec, "a"), Some(3.), "already read keeps its time");
    assert_eq!(read_of(&rec, "c"), None);
}

#[test]
fn mark_session_read_exits_when_nothing_would_clear() {
    let mut u = Unread::default();
    let mut rec = Recent::default();
    assert!(!session_read_needed(&u, &rec, "w1", "s1"));
    u.apply(&st("w1", json!(1), json!(1), json!({"s1": 1})));
    assert!(session_read_needed(&u, &rec, "w1", "s1"));
    assert!(!session_read_needed(&u, &rec, "w1", ""));
    assert!(!session_read_needed(&u, &rec, "", "s1"));
    assert!(!session_read_needed(&u, &rec, "w1", "s2"));
    rec.push(n("x", "w1", Some("s2"), "permission_request"), None);
    assert!(!session_read_needed(&u, &rec, "w1", "s2"), "actionable");
    rec.push(n("y", "w1", Some("s2"), "session_error"), None);
    assert!(session_read_needed(&u, &rec, "w1", "s2"));
}

#[test]
fn jumps_follow_pick_path_and_the_workspace() {
    let mut run = n("r", "w1", None, "scheduled_run_finished");
    run.job_id = Some("j".into());
    run.run_id = Some("r9".into());
    assert_eq!(pick_path(&run), "/schedule?job=j&run=r9");
    assert_eq!(
        jump_of(&run, Some("w1")),
        Jump::Path("/schedule?job=j&run=r9".into())
    );
    let mut half = run.clone();
    half.run_id = Some(String::new());
    assert_eq!(pick_path(&half), "/");
    assert_eq!(jump_of(&half, Some("w1")), Jump::Nothing);
    let s = n("a", "w1", Some("s1"), "session_idle");
    assert_eq!(pick_path(&s), "/?session=s1");
    assert_eq!(jump_of(&s, Some("w1")), Jump::Session("s1".into()));
    assert_eq!(
        jump_of(&s, Some("w2")),
        Jump::Workspace {
            workspace: "w1".into(),
            path: "/?session=s1".into()
        }
    );
    assert_eq!(
        jump_of(&s, None),
        Jump::Workspace {
            workspace: "w1".into(),
            path: "/?session=s1".into()
        }
    );
}

#[test]
fn badges_and_titles() {
    assert_eq!(badge_label(1), "1");
    assert_eq!(badge_label(99), "99");
    assert_eq!(badge_label(100), "99+");
    assert_eq!(tab_badge_title(1), "1 unread notification");
    assert_eq!(tab_badge_title(2), "2 unread notifications");
    assert_eq!(tab_badge_title(0), "0 unread notifications");
    assert_eq!(title_attr(0), "Notifications");
    assert_eq!(title_attr(3), "3 unread notifications");
    assert!(is_actionable_kind("ask_user_question"));
    assert!(!is_actionable_kind("session_idle"));
    assert_eq!(kind_icon("permission_request"), "KeySquare");
    assert_eq!(kind_icon("ask_user_question"), "HelpCircle");
    assert_eq!(kind_icon("plan_approval_request"), "Sparkles");
    assert_eq!(kind_icon("session_error"), "AlertCircle");
    assert_eq!(kind_icon("session_idle"), "Hourglass");
    assert_eq!(kind_icon("scheduled_run_finished"), "Calendar");
    assert_eq!(kind_icon("other"), "Bell");
}

#[test]
fn the_clocks_bucket_as_the_drawer_does() {
    let now = 1_000_000_000.;
    let m = 60_000.;
    assert_eq!(format_relative(now, now), "just now");
    assert_eq!(format_relative(now, now - 59_999.), "just now");
    assert_eq!(format_relative(now, now + 5. * m), "just now", "the future");
    assert_eq!(format_relative(now, now - m), "1m ago");
    assert_eq!(format_relative(now, now - 59.9 * m), "59m ago");
    assert_eq!(format_relative(now, now - 60. * m), "1h ago");
    assert_eq!(format_relative(now, now - 1439. * m), "23h ago");
    assert_eq!(format_relative(now, now - 1440. * m), "1d ago");
    assert_eq!(format_relative(now, f64::NAN), "NaNd ago");
    assert_eq!(format_waiting(now, now - 30_000.), "<1m");
    assert_eq!(format_waiting(now, now - 3. * m), "3m");
    assert_eq!(format_waiting(now, now - 61. * m), "1h");
    assert_eq!(format_waiting(now, now - 3000. * m), "2d");
    assert_eq!(format_waiting(now, now - 1440. * m), "1d");
    assert_eq!(format_waiting(now, now - 1439. * m), "23h");
}

#[test]
fn a_row_reads_as_the_drawer_draws_it() {
    let names = BTreeMap::from([("w2".to_owned(), "Other".to_owned())]);
    let now = 10. * 60_000.;
    let mut ask = row(
        "q",
        "w1",
        Some("s1"),
        "ask_user_question",
        "Claude has a question",
        Some("Which one?"),
        now - 3. * 60_000.,
    );
    let m = row_model(&ask, now, Some("w1"), &names, false);
    assert!(m.peek && m.unread && !m.expandable);
    assert_eq!(m.primary, "Which one?");
    assert_eq!(m.secondary.as_deref(), Some("Claude has a question"));
    assert_eq!(m.clock, "waiting 3m");
    assert_eq!(m.workspace_label, None);
    assert_eq!(m.icon, "HelpCircle");
    // 61 UTF-16 units: expandable; 60: not.
    ask.body = Some("x".repeat(60));
    assert!(!row_model(&ask, now, Some("w1"), &names, false).expandable);
    ask.body = Some(format!("{}\u{1F600}", "x".repeat(59)));
    assert!(row_model(&ask, now, Some("w1"), &names, false).expandable);
    // Read: no peek, the title first, the relative clock.
    ask.read_at = Some(1.);
    let m = row_model(&ask, now, Some("w1"), &names, true);
    assert!(!m.peek && !m.unread && !m.expandable && m.expanded);
    assert_eq!(m.primary, "Claude has a question");
    assert_eq!(m.secondary, ask.body, "the body under the title");
    assert_eq!(m.clock, "3m ago");
    // Another workspace: its name; an unknown one: none.
    let idle = row("i", "w2", None, "session_idle", "Done", Some(""), now);
    let m = row_model(&idle, now, Some("w1"), &names, false);
    assert_eq!(m.workspace_label.as_deref(), Some("Other"));
    assert_eq!(m.secondary, None, "an empty body isn't drawn");
    assert!(!m.peek);
    assert_eq!(m.clock, "just now");
    let lost = row("l", "w9", None, "session_idle", "Done", None, now);
    assert_eq!(
        row_model(&lost, now, Some("w1"), &names, false).workspace_label,
        None
    );
    // An actionable row with no body: the title.
    let p = row("p", "w1", None, "permission_request", "Allow?", None, now);
    let m = row_model(&p, now, Some("w1"), &names, false);
    assert!(!m.peek);
    assert_eq!(m.primary, "Allow?");
}

#[test]
fn the_drawer_list_states() {
    let mut c = Center::default();
    assert_eq!(c.body(), Body::Empty);
    assert!(c.toggle());
    assert!(c.loading);
    assert_eq!(c.body(), Body::Loading);
    c.listed(Ok(vec![n("a", "w1", None, "session_idle")]));
    assert!(!c.loading);
    assert_eq!(c.body(), Body::List);
    assert_eq!(c.workspace_of("a").as_deref(), Some("w1"));
    assert_eq!(c.workspace_of("z"), None);
    // A failed refetch keeps the rows and holds the error.
    c.refresh();
    assert_eq!(c.body(), Body::List, "loading over rows shows the rows");
    c.listed(Err("HTTP 500".into()));
    assert_eq!(c.error.as_deref(), Some("HTTP 500"));
    assert_eq!(c.items.len(), 1);
    c.listed(Ok(vec![]));
    assert_eq!(c.error, None);
    assert_eq!(c.body(), Body::Empty);
    c.listed(Ok(vec![n("a", "w1", None, "x"), n("b", "w1", None, "x")]));
    c.removed("a");
    assert_eq!(c.items.len(), 1);
    c.cleared();
    assert!(c.items.is_empty());
    c.toggle_expanded("b");
    assert!(c.is_expanded("b"));
    c.toggle_expanded("b");
    assert!(!c.is_expanded("b"));
    assert!(!c.toggle());
    assert!(!c.open);
    assert_eq!(
        center::LIST_URL,
        "/api/notifications?workspace=all&limit=50&unreadOnly=1"
    );
}

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

fn body(r: &claudius_transport::Request) -> String {
    String::from_utf8_lossy(r.body.as_deref().unwrap_or_default()).into_owned()
}

#[test]
fn the_requests_and_their_answers() {
    let r = request::mark_read("n1", "w1");
    assert_eq!(r.url, "/api/notifications/n1/read");
    assert_eq!(r.method, "POST");
    assert_eq!(body(&r), r#"{"workspaceId":"w1"}"#);
    let r = request::mark_session_read("w1", "s1");
    assert_eq!(r.url, "/api/notifications/read-by-session");
    assert_eq!(body(&r), r#"{"workspaceId":"w1","sessionId":"s1"}"#);
    assert_eq!(
        request::mark_all_read("w1").url,
        "/api/notifications/read-all"
    );
    assert_eq!(request::list().url, center::LIST_URL);
    assert_eq!(request::counts().url, data::COUNTS_URL);

    assert_eq!(read_list(&res(500, "{}")), Err("HTTP 500".into()));
    assert_eq!(read_list(&res(200, "{}")), Ok(vec![]));
    assert!(read_list(&res(200, "nope")).is_err());
    let rows = read_list(&res(
        200,
        r#"{"items":[{"id":"a","workspaceId":"w","kind":"session_idle","title":"T","createdAt":1}]}"#,
    ))
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows_of(&json!({"items": null})), vec![]);
    assert_eq!(read_counts(&res(404, "{}")), None);
    assert_eq!(read_counts(&res(200, "x")), None);
    assert_eq!(
        read_counts(&res(200, r#"{"states":{}}"#)),
        Some(json!({"states": {}}))
    );
}

// ---- shouldDeliverOsNotification (tests/unit/should-deliver-os-notification.test.ts)

const BASE: DeliverInputs = DeliverInputs {
    enabled: true,
    state: NotifyState::Granted,
    has_bridge: false,
    attending: false,
    is_same_session: false,
    is_actionable_kind: false,
};

#[test]
fn os_delivery_master_switch() {
    let off = DeliverInputs {
        enabled: false,
        ..BASE
    };
    assert!(!should_deliver_os_notification(off));
    assert!(!should_deliver_os_notification(DeliverInputs {
        has_bridge: true,
        ..off
    }));
}

#[test]
fn os_delivery_on_the_web_needs_granted() {
    use NotifyState::*;
    assert!(should_deliver_os_notification(DeliverInputs {
        state: Granted,
        ..BASE
    }));
    for s in [Default, Denied, Unsupported] {
        assert!(!should_deliver_os_notification(DeliverInputs {
            state: s,
            ..BASE
        }));
    }
}

#[test]
fn os_delivery_with_the_bridge_ignores_the_renderer_flag() {
    use NotifyState::*;
    for s in [Default, Granted, Denied, Unsupported] {
        assert!(should_deliver_os_notification(DeliverInputs {
            has_bridge: true,
            state: s,
            ..BASE
        }));
    }
}

#[test]
fn os_delivery_same_session_foreground_suppression() {
    let parked = DeliverInputs {
        has_bridge: true,
        attending: true,
        is_same_session: true,
        ..BASE
    };
    assert!(!should_deliver_os_notification(parked));
    assert!(should_deliver_os_notification(DeliverInputs {
        is_actionable_kind: true,
        ..parked
    }));
    assert!(should_deliver_os_notification(DeliverInputs {
        attending: false,
        ..parked
    }));
    assert!(should_deliver_os_notification(DeliverInputs {
        is_same_session: false,
        ..parked
    }));
}

/// GF355: a title cut in the middle of an emoji still arrives.
#[test]
fn half_an_emoji_in_a_notification_is_read() {
    let mut v = json!({"type": "state", "note": "@"});
    v["counts"] = json!({});
    let data = v.to_string().replace('@', "\\ud83d");
    assert!(claudius_notifications::state::stream_event(&data).is_some());
    assert!(claudius_notifications::state::stream_event("{").is_none());
}
