//! The notification menu (`components/chat/SessionNotifyMenu.tsx`) and the
//! workspace switch it drives (`useNotifications().setEnabled`,
//! `NotificationsProvider`'s `toggleWorkspaceEnabled`), as data. No GPUI.
//!
//! The app is the desktop build (`useIsElectron()` is true), so the copy
//! is the desktop's and a test notification always reports "Sent".

use claudius_agent::js;
use claudius_client::effect::FetchOutcome;
use claudius_core::js_string;
use serde_json::{Map, Value, json};

/// `NotifyState` (useNotifications.ts:13).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Permission {
    Default,
    /// The desktop's renderer: Electron grants notifications.
    #[default]
    Granted,
    Denied,
    Unsupported,
}

/// `SNOOZE_PRESETS` (SessionNotifyMenu.tsx:36).
pub const SNOOZE_PRESETS: [(&str, f64); 4] = [
    ("15 min", 15.0),
    ("1 hour", 60.0),
    ("2 hours", 120.0),
    ("Until tomorrow", 720.0),
];

/// How long "Sent" shows after a test notification
/// (SessionNotifyMenu.tsx:65).
pub const TEST_FEEDBACK_MS: u64 = 3_000;
/// The open menu's clock tick (SessionNotifyMenu.tsx:87).
pub const NOW_TICK_MS: u64 = 30_000;

/// The test notification (useNotifications.ts:68).
pub const TEST_TITLE: &str = "Claudius";
pub const TEST_BODY: &str = "Test notification \u{2014} this is how Claude will ping you.";

/// `SessionNotificationPrefs`, as the menu reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prefs {
    /// `prefs?.blocked === true`.
    pub blocked: bool,
    /// `snoozeUntil`, when a number.
    pub snooze_until: Option<f64>,
    /// The reply as sent (kept for the optimistic update's base).
    pub raw: Value,
}

impl Prefs {
    pub fn from_value(v: &Value) -> Prefs {
        Prefs {
            blocked: v.get("blocked") == Some(&Value::Bool(true)),
            snooze_until: v.get("snoozeUntil").and_then(Value::as_f64),
            raw: v.clone(),
        }
    }
}

/// The prefs' request (SessionNotifyMenu.tsx:106), the id as is.
pub fn prefs_url(session_id: &str) -> String {
    format!("/api/sessions/{session_id}/notification-prefs")
}

/// A reply's prefs: a 2xx JSON body; anything else keeps what was shown
/// (`throw` into the `catch`).
pub fn prefs_from(outcome: &FetchOutcome) -> Option<Prefs> {
    let FetchOutcome::Response { body, .. } = outcome else {
        return None;
    };
    if !outcome.ok() {
        return None;
    }
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    js_string::parse(text).ok().map(|v| Prefs::from_value(&v))
}

/// A menu action's body (`patch({ blocked?, snoozeMinutes? })`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Patch {
    pub blocked: Option<bool>,
    /// `Some(None)`: `snoozeMinutes: null` (clear); `None`: not sent.
    pub snooze_minutes: Option<Option<f64>>,
}

impl Patch {
    /// "Block this session" (SessionNotifyMenu.tsx:283): blocking clears
    /// the snooze too; unblocking sends the flag alone.
    pub fn toggle_block(blocked: bool) -> Patch {
        Patch {
            blocked: Some(!blocked),
            snooze_minutes: if blocked { None } else { Some(None) },
        }
    }

    /// A snooze preset (SessionNotifyMenu.tsx:301).
    pub fn snooze(minutes: f64) -> Patch {
        Patch {
            snooze_minutes: Some(Some(minutes)),
            blocked: Some(false),
        }
    }

    /// "Clear snooze" (SessionNotifyMenu.tsx:313).
    pub fn clear_snooze() -> Patch {
        Patch {
            blocked: None,
            snooze_minutes: Some(None),
        }
    }

    /// `JSON.stringify(body)`, its keys in the literal's order.
    pub fn body(&self) -> String {
        let mut m = Map::new();
        // The literals write `blocked` first except the snooze preset's.
        let snooze_first =
            self.blocked == Some(false) && matches!(self.snooze_minutes, Some(Some(_)));
        let snooze = self
            .snooze_minutes
            .map(|s| s.map_or(Value::Null, |n| json!(n)));
        if snooze_first && let Some(s) = snooze.clone() {
            m.insert("snoozeMinutes".into(), s);
        }
        if let Some(b) = self.blocked {
            m.insert("blocked".into(), Value::Bool(b));
        }
        if !snooze_first && let Some(s) = snooze {
            m.insert("snoozeMinutes".into(), s);
        }
        js_string::stringify(&Value::Object(m))
    }

    /// The optimistic prefs (SessionNotifyMenu.tsx:150): the last ones, or
    /// `{ sessionId, blocked: false, snoozeUntil: null }`, with the patch
    /// applied at `now_ms`.
    pub fn apply(&self, prev: Option<&Prefs>, session_id: &str, now_ms: f64) -> Prefs {
        let mut base = match prev {
            Some(p) => p.raw.as_object().cloned().unwrap_or_default(),
            None => {
                let mut m = Map::new();
                m.insert("sessionId".into(), json!(session_id));
                m.insert("blocked".into(), Value::Bool(false));
                m.insert("snoozeUntil".into(), Value::Null);
                m
            }
        };
        if let Some(b) = self.blocked {
            base.insert("blocked".into(), Value::Bool(b));
        }
        if let Some(s) = self.snooze_minutes {
            base.insert(
                "snoozeUntil".into(),
                match s {
                    None => Value::Null,
                    Some(m) => json!(now_ms + m.floor() * 60_000.0),
                },
            );
        }
        Prefs::from_value(&Value::Object(base))
    }
}

/// `Date.prototype.toLocaleTimeString()` in en-US: `9:05:07 PM`.
pub fn locale_time<Tz: chrono::TimeZone>(at_ms: f64, tz: &Tz) -> String {
    use chrono::Timelike as _;
    match tz.timestamp_millis_opt(at_ms as i64).single() {
        Some(t) => {
            let h = match t.hour() % 12 {
                0 => 12,
                h => h,
            };
            let ap = if t.hour() < 12 { "AM" } else { "PM" };
            format!("{h}:{:02}:{:02} {ap}", t.minute(), t.second())
        }
        None => "Invalid Date".into(),
    }
}

/// What the menu and its trigger show.
#[derive(Clone, Debug, PartialEq)]
pub struct NotifyModel {
    pub blocked: bool,
    /// `snoozeUntil` while it's ahead of the menu's clock.
    pub snoozed_until: Option<f64>,
    /// The bell is on (emerald): the workspace's on, permission granted,
    /// and the session neither blocked nor snoozed.
    pub bell_on: bool,
    pub trigger_title: String,
    /// The test row is enabled (`permissionState !== "unsupported"`).
    pub supported: bool,
    /// The denied notice.
    pub denied: bool,
    /// The snooze rows: label, minutes, checked.
    pub snoozes: Vec<(&'static str, f64, bool)>,
    /// The snooze rows are disabled (`blocked || loading`).
    pub snooze_disabled: bool,
    /// "Clear snooze (resumes at …)" while snoozed.
    pub clear_label: Option<String>,
}

/// The menu at `now_ms` (0 before the menu opened: no snooze counts).
pub fn notify_model<Tz: chrono::TimeZone>(
    prefs: Option<&Prefs>,
    permission: Permission,
    workspace_enabled: bool,
    loading: bool,
    now_ms: f64,
    tz: &Tz,
) -> NotifyModel {
    let blocked = prefs.is_some_and(|p| p.blocked);
    let snoozed_until = prefs
        .and_then(|p| p.snooze_until)
        .filter(|u| *u != 0.0 && now_ms > 0.0 && *u > now_ms);
    let muted = blocked || snoozed_until.is_some();
    let supported = permission != Permission::Unsupported;
    let trigger_title = if !supported {
        "Notifications not supported on this device".to_owned()
    } else if permission == Permission::Denied {
        "Notifications denied \u{2014} enable Claudius in macOS System Settings \u{2192} Notifications"
            .to_owned()
    } else if muted {
        if blocked {
            "Notifications blocked for this session".to_owned()
        } else {
            format!(
                "Snoozed until {}",
                locale_time(snoozed_until.expect("muted"), tz)
            )
        }
    } else if workspace_enabled && permission == Permission::Granted {
        "Notifications on".to_owned()
    } else {
        "Notifications off \u{2014} click to configure".to_owned()
    };
    let snoozes = SNOOZE_PRESETS
        .iter()
        .map(|(label, minutes)| {
            let checked = snoozed_until.is_some_and(|u| {
                now_ms > 0.0 && (u - (now_ms + minutes * 60_000.0)).abs() < 120_000.0
            });
            (*label, *minutes, checked)
        })
        .collect();
    NotifyModel {
        blocked,
        snoozed_until,
        bell_on: workspace_enabled && permission == Permission::Granted && !muted,
        trigger_title,
        supported,
        denied: permission == Permission::Denied,
        snoozes,
        snooze_disabled: blocked || loading,
        clear_label: snoozed_until
            .map(|u| format!("Clear snooze (resumes at {})", locale_time(u, tz))),
    }
}

/// The denied notice (SessionNotifyMenu.tsx:268).
pub const DENIED_NOTICE: &str =
    "Denied \u{2014} enable Claudius in macOS System Settings \u{2192} Notifications.";
/// The menu without a session (SessionNotifyMenu.tsx:325).
pub const NO_SESSION_NOTE: &str = "Per-session controls appear once a session is bound.";

// -------------------------------------------- the workspace's notifications

/// `enabled` (useNotifications.ts:226): on unless the workspace's
/// `defaults.notifications.enabled` is exactly `false`.
pub fn workspace_enabled(defaults: &Value) -> bool {
    js::prop(js::prop(Some(defaults), "notifications"), "enabled") != Some(&Value::Bool(false))
}

/// `setEnabled(next)`'s request (useNotifications.ts:245): `PATCH
/// /api/workspaces/<id>` with the workspace's defaults, their
/// `notifications.enabled` set.
pub fn set_enabled_request(workspace_id: &str, defaults: &Value, next: bool) -> (String, String) {
    let mut prefs = Map::new();
    js_string::spread_into(
        &mut prefs,
        js::prop(Some(defaults), "notifications").unwrap_or(&Value::Null),
    );
    prefs.insert("enabled".into(), Value::Bool(next));
    let mut d = Map::new();
    js_string::spread_into(&mut d, defaults);
    d.insert("notifications".into(), Value::Object(prefs));
    let body = json!({ "defaults": Value::Object(d) });
    (
        format!("/api/workspaces/{workspace_id}"),
        js_string::stringify(&body),
    )
}
