//! Stream worlds for flow ports (U21d, part 1): a Playwright spec's canned
//! SSE events as a turn of the fake CLI's script (`FAKE_CLAUDE_SCRIPT`), so
//! a flow test plays them through the real engine over the fake CLI
//! (`claudius-fake-claude`) instead of mocking the stream. Part 2, for
//! specs that also mock API replies, is `support/canned.rs`.
//!
//! The spec's events are what the engine sends a browser:
//! `{type: "sdk", message}` wraps one line of the CLI's stdout, the other
//! types are the engine's own. [`script_from_events`] keeps the CLI's half
//! and leaves the engine to make the rest:
//!
//! - `ready`, `replay_done`, `turn_status`: dropped. The engine sends its
//!   own (a `turn_status` of `running` once the prompt goes in, `idle` at
//!   the `result`). Any other engine event panics, naming it: the fake CLI
//!   can't make it, so that spec needs `canned.rs`.
//! - The first `system/init` before any turn: the script's `init`, which
//!   the fake CLI merges over its own at `initialize` (the spec's model,
//!   uuid and the rest).
//! - A user message the person typed (a string, or text and image blocks;
//!   not synthetic, not a subagent's, not tool results): it starts a turn
//!   that `match`es its text. The engine writes the user message itself
//!   when the prompt goes in, so it isn't a step; the test sends the text.
//! - Every other CLI message (assistant, the other system subtypes, tool
//!   results, `result`, stream events): a step of the current turn, as
//!   written (the fake CLI adds `session_id`, and `uuid` when missing). A
//!   turn never adds a `result` of its own (`"result": false`): a spec
//!   whose stream stops mid-turn leaves the turn running, as it does.
//! - Messages before the first user message make a lead turn with no
//!   `match`: it answers whatever prompt comes first.
//! - The envelope's other keys (`at`) are the engine's, so they go.
//!
//! The fake CLI rewrites `$SESSION_ID`, `$MODEL` and `$PROMPT` inside any
//! string, and a string that is exactly `$UUID`, `$N`, `$LAST…` or
//! `$HOOK:…`: a spec string like that panics rather than change on the
//! way.
#![allow(dead_code)] // each includer uses a different part

use serde_json::{Map, Value, json};

/// A spec's events as a fake-CLI script, and the prompts that play it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scripted {
    /// `FAKE_CLAUDE_SCRIPT`'s JSON: `init`, if the spec streams one, and
    /// `turns`, one per prompt.
    pub script: Value,
    /// What starts each turn, in order: the spec's user text; `None` for a
    /// lead turn (any prompt plays it).
    pub prompts: Vec<Option<String>>,
}

impl Scripted {
    /// The script as `FAKE_CLAUDE_SCRIPT` takes it (inline, or a file's
    /// text).
    pub fn json(&self) -> String {
        self.script.to_string()
    }

    /// Writes the script to `path`, for a world whose `FAKE_CLAUDE_SCRIPT`
    /// names that file: each CLI reads it as it starts, so a test rewrites
    /// it before it opens the next session.
    pub fn write(&self, path: &std::path::Path) {
        std::fs::write(path, self.json()).unwrap();
    }
}

/// The engine's own events, which the engine makes again over the fake CLI.
const ENGINE_MADE: [&str; 3] = ["ready", "replay_done", "turn_status"];

/// See the module docs.
pub fn script_from_events(events: &[Value]) -> Scripted {
    let mut init: Option<Map<String, Value>> = None;
    let mut turns: Vec<(Option<String>, Vec<Value>)> = Vec::new();
    for (i, ev) in events.iter().enumerate() {
        let kind = ev.get("type").and_then(Value::as_str).unwrap_or_default();
        if kind != "sdk" {
            assert!(
                ENGINE_MADE.contains(&kind),
                "event {i} is the engine's `{kind}`: the fake CLI can't make it \
                 (mock the stream with support/canned.rs instead)"
            );
            continue;
        }
        let msg = ev
            .get("message")
            .filter(|m| m.is_object())
            .unwrap_or_else(|| panic!("event {i}: an sdk event without a message object"));
        placeholder_free(msg, &format!("event {i}"));
        if init.is_none() && turns.is_empty() && is_init(msg) {
            let mut over = msg.as_object().cloned().unwrap_or_default();
            over.remove("type");
            over.remove("subtype");
            init = Some(over);
            continue;
        }
        if let Some(text) = typed_prompt(msg) {
            turns.push((Some(text), Vec::new()));
            continue;
        }
        if turns.is_empty() {
            turns.push((None, Vec::new()));
        }
        turns.last_mut().unwrap().1.push(msg.clone());
    }
    let mut script = Map::new();
    if let Some(init) = init {
        script.insert("init".into(), Value::Object(init));
    }
    let prompts = turns.iter().map(|(p, _)| p.clone()).collect();
    let turns: Vec<Value> = turns
        .into_iter()
        .map(|(prompt, steps)| {
            let mut t = Map::new();
            if let Some(p) = prompt {
                t.insert("match".into(), json!(p));
            }
            t.insert("steps".into(), Value::Array(steps));
            t.insert("result".into(), json!(false));
            Value::Object(t)
        })
        .collect();
    script.insert("turns".into(), Value::Array(turns));
    Scripted {
        script: Value::Object(script),
        prompts,
    }
}

fn is_init(msg: &Value) -> bool {
    msg["type"] == "system" && msg["subtype"] == "init"
}

/// The text of a user message the person typed: a string, or the text of
/// text blocks (images may sit beside them). `None` for the CLI's own user
/// messages: tool results, a subagent's, synthetic ones.
fn typed_prompt(msg: &Value) -> Option<String> {
    if msg["type"] != "user"
        || msg["isSynthetic"] == true
        || msg.get("parent_tool_use_id").is_some_and(|p| !p.is_null())
    {
        return None;
    }
    match &msg["message"]["content"] {
        Value::String(s) => Some(s.clone()),
        Value::Array(blocks) => {
            let mut text = Vec::new();
            for b in blocks {
                match b["type"].as_str() {
                    Some("text") => text.push(b["text"].as_str()?.to_owned()),
                    Some("image") => {}
                    _ => return None,
                }
            }
            (!text.is_empty()).then(|| text.join("\n"))
        }
        _ => None,
    }
}

/// Panics on a string the fake CLI would rewrite (see the module docs).
fn placeholder_free(v: &Value, at: &str) {
    match v {
        Value::String(s) => {
            let inside = ["$SESSION_ID", "$MODEL", "$PROMPT"]
                .iter()
                .find(|p| s.contains(*p));
            let whole = s == "$UUID"
                || s == "$N"
                || s == "$LAST"
                || s.starts_with("$LAST:")
                || s.starts_with("$HOOK:");
            assert!(
                inside.is_none() && !whole,
                "{at}: {s:?} is a fake-CLI placeholder, it would be rewritten"
            );
        }
        Value::Array(a) => a.iter().for_each(|x| placeholder_free(x, at)),
        Value::Object(o) => o.values().for_each(|x| placeholder_free(x, at)),
        _ => {}
    }
}
