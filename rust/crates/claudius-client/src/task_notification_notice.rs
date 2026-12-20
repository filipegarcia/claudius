//! `lib/client/task-notification-notice.ts` (CC 2.1.332): when a background
//! command, agent, workflow or monitor finishes while idle, the engine wakes
//! the session with a top-level `<task-notification>` user message. The user
//! bubble stays dropped, and a finished task's wrapper (one carrying a
//! `<status>`) becomes an info pill with its XML-decoded `<summary>` text.

use std::sync::LazyLock;

use claudius_agent::js;
use regex::{Captures, Regex};
use serde_json::Value;

use crate::text::{as_str, js_pattern, prop, push_js};

static WRAPPER_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&js_pattern(r"^<task-notification[{WS}>]")).unwrap());
static STATUS_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<status>([^<]*)</status>").unwrap());
static SUMMARY_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<summary>((?s:.)*?)</summary>").unwrap());
static XML_ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(lt|gt|quot|apos|#39|amp);").unwrap());

/// `taskNotificationNotice(content)`: reads the notice a finished task's
/// `<task-notification>` wrapper carries, or `None` for non-wrappers or
/// wrappers without a non-empty `<status>` (such as monitor per-event
/// notifications).
pub fn task_notification_notice(content: Option<&Value>) -> Option<String> {
    let raw = wrapper_text(content);
    let text = js::trim(&raw);
    if !WRAPPER_HEAD.is_match(text) {
        return None;
    }
    let status = STATUS_TAG
        .captures(text)
        .and_then(|c| c.get(1))
        .map(|m| js::trim(m.as_str()))
        .filter(|s| !s.is_empty())?;
    let summary = SUMMARY_TAG
        .captures(text)
        .and_then(|c| c.get(1))
        .map(|m| decode_xml_entities(m.as_str()))
        .unwrap_or_default();
    let summary = js::trim(&summary);
    if summary.is_empty() {
        Some(format!("Background task {status}"))
    } else {
        Some(summary.to_owned())
    }
}

fn wrapper_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => {
            let mut out = String::new();
            for b in items {
                let b = Some(b);
                if as_str(prop(b, "type")) == Some("text")
                    && let Some(t) = as_str(prop(b, "text"))
                {
                    push_js(&mut out, t);
                }
            }
            out
        }
        _ => String::new(),
    }
}

fn decode_xml_entities(s: &str) -> String {
    XML_ENTITY
        .replace_all(s, |caps: &Captures<'_>| match &caps[1] {
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "apos" | "#39" => "'",
            "amp" => "&",
            _ => unreachable!(),
        })
        .into_owned()
}
