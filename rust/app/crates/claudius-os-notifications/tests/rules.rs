//! The delivery, click and badge rules over the recording platform: what
//! `useNotifications.notify` hands the bridge and the main process shows,
//! what a click jumps to, and what the dock shows.

use std::sync::Arc;

use claudius_notifications::os::{DeliverGate, OsNotifier};
use claudius_notifications::types::NotificationRow;
use claudius_os_notifications::badge::dock_label;
use claudius_os_notifications::deliver::{session_of_tag, tag};
use claudius_os_notifications::fake::{Call, RecordingDesktop};
use claudius_os_notifications::{OsDelivery, Prefs, Toast};
use serde_json::json;

fn row(
    id: &str,
    session: Option<&str>,
    kind: &str,
    title: &str,
    body: Option<&str>,
) -> NotificationRow {
    NotificationRow {
        id: id.into(),
        workspace_id: "wks_a".into(),
        session_id: session.map(str::to_owned),
        run_id: None,
        job_id: None,
        kind: kind.into(),
        title: title.into(),
        body: body.map(str::to_owned),
        payload: None,
        created_at: 1.,
        read_at: None,
    }
}

fn idle(id: &str, session: &str) -> NotificationRow {
    row(
        id,
        Some(session),
        "session_idle",
        "Claude finished a turn",
        Some("Fix the bug"),
    )
}

/// Away from the window (the usual case for a toast).
const AWAY: DeliverGate = DeliverGate {
    attending: false,
    is_same_session: false,
    is_actionable_kind: false,
};

fn delivery() -> (OsDelivery, RecordingDesktop) {
    let desk = RecordingDesktop::new();
    (OsDelivery::new(Arc::new(desk.clone()), "run1"), desk)
}

// ---- prefs ----------------------------------------------------------------

#[test]
fn prefs_read_the_workspace_defaults_as_the_hook_does() {
    let of = |v: serde_json::Value| Prefs::of_defaults(Some(&v));
    // No workspace / no defaults / no notifications: on, jump.
    assert_eq!(Prefs::of_defaults(None), Prefs::default());
    assert_eq!(
        Prefs::default(),
        Prefs {
            enabled: true,
            jump_on_click: true
        }
    );
    assert_eq!(of(json!({})), Prefs::default());
    assert_eq!(of(json!({ "notifications": {} })), Prefs::default());
    // Only an explicit false turns toasts off.
    let off = of(json!({ "notifications": { "enabled": false } }));
    assert!(!off.enabled);
    assert!(off.jump_on_click);
    for on in [json!(true), json!(null), json!(0), json!("false")] {
        assert!(
            of(json!({ "notifications": { "enabled": on } })).enabled,
            "{on}"
        );
    }
    // `onClick ?? "jump"`: null and absent jump; "dismiss" (or anything
    // else) doesn't.
    assert!(of(json!({ "notifications": { "onClick": "jump" } })).jump_on_click);
    assert!(of(json!({ "notifications": { "onClick": null } })).jump_on_click);
    for other in [json!("dismiss"), json!(""), json!(1), json!("Jump")] {
        assert!(
            !of(json!({ "notifications": { "onClick": other } })).jump_on_click,
            "{other}"
        );
    }
    // Optional chaining over non-objects: absent.
    assert_eq!(of(json!("x")), Prefs::default());
    assert_eq!(of(json!({ "notifications": 3 })), Prefs::default());
    assert_eq!(of(json!({ "notifications": null })), Prefs::default());
}

// ---- delivery ---------------------------------------------------------------

#[test]
fn a_row_becomes_a_toast_with_its_title_body_and_sound() {
    let (d, desk) = delivery();
    d.notify(&idle("n1", "s1"), AWAY);
    assert_eq!(
        desk.calls(),
        [Call::Post(Toast {
            tag: "s1/n1".into(),
            title: "Claude finished a turn".into(),
            body: "Fix the bug".into(),
            silent: false,
        })]
    );
    // `row.body ?? ""`; no session: an empty tag head.
    d.notify(
        &row("n2", None, "session_error", "Session error", None),
        AWAY,
    );
    assert_eq!(
        desk.toasts()[1],
        Toast {
            tag: "/n2".into(),
            title: "Session error".into(),
            body: String::new(),
            silent: false,
        }
    );
}

#[test]
fn the_gate_is_should_deliver_os_notification_with_the_bridge() {
    let (d, desk) = delivery();
    let gate = |attending, same, actionable| DeliverGate {
        attending,
        is_same_session: same,
        is_actionable_kind: actionable,
    };
    // Attending the very session: suppressed, unless actionable.
    d.notify(&idle("a", "s1"), gate(true, true, false));
    assert!(desk.toasts().is_empty());
    d.notify(&idle("b", "s1"), gate(true, true, true));
    // Attending another session, or away from this one: shown.
    d.notify(&idle("c", "s1"), gate(true, false, false));
    d.notify(&idle("d", "s1"), gate(false, true, false));
    let tags: Vec<String> = desk.toasts().into_iter().map(|t| t.tag).collect();
    assert_eq!(tags, ["s1/b", "s1/c", "s1/d"]);
    // A workspace that turned them off: nothing, even actionable.
    desk.clear();
    d.set_prefs(Prefs {
        enabled: false,
        jump_on_click: true,
    });
    d.notify(&idle("e", "s1"), AWAY);
    d.notify(&idle("f", "s1"), gate(false, false, true));
    assert!(desk.calls().is_empty());
    assert!(!d.prefs().enabled);
    // On again.
    d.set_prefs(Prefs::default());
    d.notify(&idle("g", "s1"), AWAY);
    assert_eq!(desk.toasts().len(), 1);
}

#[test]
fn the_test_notification_ignores_the_prefs_and_carries_no_session() {
    let (d, desk) = delivery();
    d.set_prefs(Prefs {
        enabled: false,
        jump_on_click: true,
    });
    assert!(d.test("Claudius", "Test notification"));
    assert!(d.test("Claudius", "Again"));
    let toasts = desk.toasts();
    assert_eq!(
        toasts[0],
        Toast {
            tag: "/test-run1-1".into(),
            title: "Claudius".into(),
            body: "Test notification".into(),
            silent: false,
        }
    );
    // Each one its own (the same tag would replace the first).
    assert_eq!(toasts[1].tag, "/test-run1-2");
    assert_eq!(session_of_tag(&toasts[1].tag), None);
    // Its click only raises the window.
    let c = d.clicked(&toasts[0].tag);
    assert!(c.raise);
    assert_eq!(c.jump, None);
}

// ---- tags -------------------------------------------------------------------

#[test]
fn a_tag_carries_its_session_back() {
    assert_eq!(tag(Some("s1"), "n1"), "s1/n1");
    assert_eq!(tag(None, "n1"), "/n1");
    assert_eq!(session_of_tag("s1/n1"), Some("s1"));
    // A key holding the separator: the first one splits.
    assert_eq!(session_of_tag("s1/a/b"), Some("s1"));
    assert_eq!(session_of_tag("/n1"), None);
    // Not one of ours (another app's identifier, an older format).
    assert_eq!(session_of_tag("plain"), None);
    assert_eq!(session_of_tag(""), None);
}

// ---- clicks -----------------------------------------------------------------

#[test]
fn a_click_jumps_to_the_sessions_latest_row() {
    let (d, desk) = delivery();
    let first = idle("n1", "s1");
    let second = row(
        "n2",
        Some("s1"),
        "permission_request",
        "Permission needed: Bash",
        Some("ls"),
    );
    let other = idle("n3", "s2");
    d.notify(&first, AWAY);
    d.notify(&second, AWAY);
    d.notify(&other, AWAY);
    let tags: Vec<String> = desk.toasts().into_iter().map(|t| t.tag).collect();
    // The older toast of s1 jumps with s1's most recent row
    // (`lastNotifiedRef.current.get(sessionId)`).
    let c = d.clicked(&tags[0]);
    assert!(c.raise);
    assert_eq!(c.jump, Some(second.clone()));
    assert_eq!(d.clicked(&tags[1]).jump, Some(second));
    assert_eq!(d.clicked(&tags[2]).jump, Some(other));
    // An unknown session (a toast of an earlier run): only the raise.
    let c = d.clicked("s9/n9");
    assert!(c.raise);
    assert_eq!(c.jump, None);
}

#[test]
fn a_click_with_dismiss_only_raises_the_window() {
    let (d, desk) = delivery();
    d.notify(&idle("n1", "s1"), AWAY);
    let t = desk.toasts()[0].tag.clone();
    // The pref is read at click time.
    d.set_prefs(Prefs {
        enabled: true,
        jump_on_click: false,
    });
    let c = d.clicked(&t);
    assert!(c.raise);
    assert_eq!(c.jump, None);
    d.set_prefs(Prefs::default());
    assert_eq!(d.clicked(&t).jump, Some(idle("n1", "s1")));
}

#[test]
fn rows_without_a_session_or_not_shown_are_not_stashed() {
    let (d, desk) = delivery();
    // Suppressed (attending the session): not stashed.
    d.notify(
        &idle("n1", "s1"),
        DeliverGate {
            attending: true,
            is_same_session: true,
            is_actionable_kind: false,
        },
    );
    assert_eq!(d.clicked("s1/x").jump, None);
    // An empty session id is none (`if (row.sessionId)`).
    d.notify(&row("n2", Some(""), "session_idle", "t", None), AWAY);
    assert_eq!(desk.toasts()[0].tag, "/n2");
    assert_eq!(d.clicked("/n2").jump, None);
}

// ---- the dock badge ---------------------------------------------------------

#[test]
fn the_dock_label_is_electrons_set_badge_count() {
    assert_eq!(dock_label(0), "");
    assert_eq!(dock_label(1), "1");
    assert_eq!(dock_label(42), "42");
    assert_eq!(dock_label(99), "99");
    assert_eq!(dock_label(100), "99+");
    assert_eq!(dock_label(u32::MAX), "99+");
}

#[test]
fn the_badge_is_set_on_mount_and_on_each_change() {
    let (d, desk) = delivery();
    assert_eq!(d.badge_count(), None);
    // Mount: 0 clears whatever the dock held.
    d.set_badge_count(0);
    // The same count again: no call (`useEffect(…, [totalUnread])`).
    d.set_badge_count(0);
    d.set_badge_count(3);
    d.set_badge_count(3);
    d.set_badge_count(120);
    d.set_badge_count(101);
    d.set_badge_count(0);
    assert_eq!(desk.badges(), ["", "3", "99+", "99+", ""]);
    assert_eq!(d.badge_count(), Some(0));
    // Toasts and the badge go to the same platform, in order.
    d.notify(&idle("n1", "s1"), AWAY);
    d.set_badge_count(1);
    let tail: Vec<Call> = desk.calls().into_iter().skip(5).collect();
    assert!(matches!(&tail[..], [Call::Post(_), Call::Badge(l)] if l == "1"));
}
