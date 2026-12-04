//! The verbosity selector (`StatusLine.tsx`'s `VerboseSelector`) and the
//! level's store (`lib/client/useVerbose.ts`), as data. The levels are
//! claudius-chat's [`Verbose`] (`lib/shared/verbose.ts`). No GPUI.

use claudius_agent::js;
use claudius_chat::verbose::Verbose;
use claudius_client::effect::FetchOutcome;
use claudius_core::js_string;
use serde_json::{Map, Value, json};

/// `verboseDescription(level)` (verbose.ts:224).
pub fn description(level: Verbose) -> &'static str {
    match level {
        Verbose::UltraCompact => {
            "Only the prompt and the final answer of each turn. Intermediate messages, tool calls, and thinking are hidden from the chat (still visible in the right rail)."
        }
        Verbose::Compact => {
            "Only user + assistant text. Tool calls and thinking are hidden from the chat (still visible in the right rail)."
        }
        Verbose::Normal => "Text + tool calls + subagent (Task) blocks. Thinking stays hidden.",
        Verbose::Verbose => {
            "Everything \u{2014} text, tool calls, Task, and the full thinking stream. Cards start collapsed."
        }
        Verbose::UltraVerbose => {
            "Everything, with every tool call, thinking, Task, and workflow card expanded by default."
        }
    }
}

/// The trigger's tooltip (StatusLine.tsx:873).
pub fn trigger_title(level: Verbose) -> String {
    format!("Verbosity: {}\n{}", level.label(), description(level))
}

/// The menu's heading (StatusLine.tsx:892).
pub const MENU_HEADER: &str = "Chat verbosity";
/// The menu's footnote (StatusLine.tsx:925).
pub const MENU_NOTE: &str = "The right-side activity rail always shows every tool call, regardless of level. Saved per workspace.";

/// The level's `localStorage` key (useVerbose.ts:34).
pub fn cache_key(workspace_id: &str) -> String {
    format!("claudius.verbose.{workspace_id}")
}

/// `readCache` (useVerbose.ts:43): a stored level, else nothing.
pub fn read_cache(raw: Option<&str>) -> Option<Verbose> {
    raw.and_then(Verbose::from_id)
}

/// The workspace's request (useVerbose.ts:105, 141).
pub fn workspace_url(workspace_id: &str) -> String {
    format!("/api/workspaces/{workspace_id}")
}

/// The server reconcile (useVerbose.ts:107): a 2xx workspace's
/// `defaults.verbose` when it's a level, else the default; `None` (keep
/// the cached / default value) for a non-2xx, a failed fetch or a body
/// that isn't JSON.
pub fn server_level(outcome: &FetchOutcome) -> Option<Verbose> {
    let ws = workspace_from(outcome)?;
    let v = js::prop(js::prop(Some(&ws), "defaults"), "verbose");
    Some(
        v.and_then(Value::as_str)
            .and_then(Verbose::from_id)
            .unwrap_or_default(),
    )
}

fn workspace_from(outcome: &FetchOutcome) -> Option<Value> {
    let FetchOutcome::Response { body, .. } = outcome else {
        return None;
    };
    if !outcome.ok() {
        return None;
    }
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    let v = js_string::parse(text).ok()?;
    // `ws.defaults?.…` on a `null` body throws, into the `catch`.
    (!v.is_null()).then_some(v)
}

/// `setVerbose(next)`'s PATCH body (useVerbose.ts:142): the workspace's
/// defaults as the GET read them with `verbose` set, or `{ verbose }`
/// alone when that read failed (a non-2xx). `None`: the read threw (a
/// failed fetch, a body that isn't JSON) and nothing is sent.
pub fn patch_body(read: &FetchOutcome, next: Verbose) -> Option<String> {
    let mut d = Map::new();
    match read {
        FetchOutcome::Failed(_) => return None,
        FetchOutcome::Response { body, .. } if read.ok() => {
            let text = body.strip_prefix('\u{feff}').unwrap_or(body);
            let ws = js_string::parse(text).ok()?;
            if ws.is_null() {
                return None;
            }
            js_string::spread_into(
                &mut d,
                js::prop(Some(&ws), "defaults").unwrap_or(&Value::Null),
            );
        }
        FetchOutcome::Response { .. } => {}
    }
    d.insert("verbose".into(), json!(next.id()));
    Some(js_string::stringify(
        &json!({ "defaults": Value::Object(d) }),
    ))
}
