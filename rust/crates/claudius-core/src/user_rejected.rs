//! `lib/shared/user-rejected-stamp.ts` (CC 2.1.323, R14x): "Not run ·
//! rejected" for the tool calls the user denied.
//!
//! The engine stamps each error `tool_result` on the wrapper `SDKUserMessage`
//! with an @internal `tool_result_meta: [{ id, non_execution_kind }]`. A
//! host's `canUseTool` deny, which is how the permission card answers, is
//! stamped `permission-rule`, the same kind as a settings deny rule. Only the
//! session knows which tool-use ids the *user* turned down (a permission-card
//! deny, a rejected plan), so it records them in [`UserRejectedIds`] and the
//! consume loop re-stamps their results `user-rejected` before the `sdk`
//! broadcast. The client renders those dim, as "Not run · rejected"
//! (`claudius_client` `non_execution_kind_of`, U01q).
//!
//! Replayed against the TS: `tests/user_rejected_golden.rs`.

use std::collections::HashSet;

use claudius_agent::js;
use serde_json::{Map, Value, json};

/// `USER_REJECTED_KIND`: the `non_execution_kind` the CLI renders as "Not
/// run · rejected".
pub const USER_REJECTED_KIND: &str = "user-rejected";

/// `markUserRejected` clears the set once it holds more than this many ids.
pub const USER_REJECTED_CAP: usize = 200;

/// `userRejectedToolUseIds`: the tool-use ids the user denied, waiting for
/// their error `tool_result`. A JS `Set` of whatever `toolUseID` the CLI
/// sent: a string is matched by a result's string `tool_use_id`; a truthy
/// non-string (no real CLI sends one) only counts toward the bound, as it
/// does in the TS `Set` (a number or `true` once per value, an object or
/// array once per deny, since each is its own parsed object).
#[derive(Debug, Default)]
pub struct UserRejectedIds {
    strings: HashSet<String>,
    others: HashSet<Other>,
    next_object: u64,
}

#[derive(Debug, Hash, PartialEq, Eq)]
enum Other {
    /// `SameValueZero`: `7` and `7.0` are one entry (`-0` and `NaN` never
    /// get here: falsy, or not JSON).
    Number(u64),
    True,
    Object(u64),
}

impl UserRejectedIds {
    /// `Set.size`.
    pub fn len(&self) -> usize {
        self.strings.len() + self.others.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `Set.has(id)` for a string id.
    pub fn contains(&self, id: &str) -> bool {
        self.strings.contains(id)
    }

    /// `markUserRejected(toolUseId)`: a falsy id is skipped; past
    /// [`USER_REJECTED_CAP`] ids the set starts over (ids leave it once their
    /// result is stamped, so only results that never came pile up).
    pub fn mark(&mut self, tool_use_id: Option<&Value>) {
        let Some(id) = tool_use_id.filter(|v| js::truthy(v)) else {
            return;
        };
        if self.len() > USER_REJECTED_CAP {
            self.strings.clear();
            self.others.clear();
        }
        match id {
            Value::String(s) => {
                self.strings.insert(s.clone());
            }
            Value::Number(n) => {
                let f = n.as_f64().unwrap_or(f64::NAN);
                self.others.insert(Other::Number(f.to_bits()));
            }
            Value::Bool(_) => {
                self.others.insert(Other::True);
            }
            _ => {
                self.next_object += 1;
                self.others.insert(Other::Object(self.next_object));
            }
        }
    }
}

/// `stampUserRejectedToolResults(message, rejectedIds)`: `message` with
/// `tool_result_meta` marking every error `tool_result` whose `tool_use_id`
/// is in `ids` as `user-rejected`, those ids taken out of `ids`. Anything
/// else comes back as it was.
///
/// The engine's entry for a hit keeps its keys and their order, its
/// `non_execution_kind` replaced (or added last); a hit with no entry gets
/// `{id, non_execution_kind}` appended. Entries that aren't objects or
/// arrays are dropped. `tool_result_meta` keeps its place in the message,
/// or goes last.
pub fn stamp_user_rejected_tool_results(mut message: Value, ids: &mut UserRejectedIds) -> Value {
    if ids.is_empty() || message.get("type").and_then(Value::as_str) != Some("user") {
        return message;
    }
    let Some(content) = message
        .get("message")
        .and_then(Value::as_object)
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    else {
        return message;
    };
    let hits: Vec<String> = content
        .iter()
        .filter_map(Value::as_object)
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
        .filter(|b| b.get("is_error") == Some(&Value::Bool(true)))
        .filter_map(|b| b.get("tool_use_id").and_then(Value::as_str))
        .filter(|id| ids.contains(id))
        .map(str::to_owned)
        .collect();
    if hits.is_empty() {
        return message;
    }
    let Some(obj) = message.as_object_mut() else {
        return message;
    };
    let is_hit = |e: &Value| {
        e.get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| hits.iter().any(|h| h == id))
    };
    // `typeof e === "object"`: arrays stay, as entries with no `id`.
    let mut meta: Vec<Value> = match obj.get("tool_result_meta") {
        Some(Value::Array(prior)) => prior
            .iter()
            .filter(|e| e.is_object() || e.is_array())
            .map(|e| match e {
                Value::Object(entry) if is_hit(e) => {
                    let mut entry: Map<String, Value> = entry.clone();
                    entry.insert("non_execution_kind".into(), json!(USER_REJECTED_KIND));
                    Value::Object(entry)
                }
                _ => e.clone(),
            })
            .collect(),
        _ => Vec::new(),
    };
    for id in &hits {
        if !meta
            .iter()
            .any(|e| e.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            meta.push(json!({"id": id, "non_execution_kind": USER_REJECTED_KIND}));
        }
        ids.strings.remove(id);
    }
    obj.insert("tool_result_meta".into(), Value::Array(meta));
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> UserRejectedIds {
        let mut set = UserRejectedIds::default();
        for id in list {
            set.mark(Some(&json!(id)));
        }
        set
    }

    fn denied(id: &str, meta: Option<Value>) -> Value {
        let mut m = json!({
            "type": "user",
            "message": {"content": [
                {"type": "tool_result", "tool_use_id": id, "content": "Not now", "is_error": true}
            ]},
        });
        if let Some(meta) = meta {
            m["tool_result_meta"] = meta;
        }
        m
    }

    #[test]
    fn re_stamps_the_engine_entry_and_consumes_the_id() {
        let mut set = ids(&["tu1"]);
        let msg = denied(
            "tu1",
            Some(
                json!([{"id": "tu1", "non_execution_kind": "permission-rule", "built_in_tool": "Bash"}]),
            ),
        );
        let out = stamp_user_rejected_tool_results(msg, &mut set);
        assert_eq!(
            js::stringify(&out["tool_result_meta"]),
            r#"[{"id":"tu1","non_execution_kind":"user-rejected","built_in_tool":"Bash"}]"#
        );
        assert!(set.is_empty());
    }

    #[test]
    fn adds_an_entry_when_the_engine_sent_none() {
        let mut set = ids(&["tu2"]);
        let out = stamp_user_rejected_tool_results(denied("tu2", None), &mut set);
        assert_eq!(
            js::stringify(&out),
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu2","content":"Not now","is_error":true}]},"tool_result_meta":[{"id":"tu2","non_execution_kind":"user-rejected"}]}"#
        );
    }

    #[test]
    fn leaves_other_messages_ids_and_successful_results_alone() {
        let mut set = ids(&["tu3"]);
        let other = denied("tu9", None);
        assert_eq!(
            stamp_user_rejected_tool_results(other.clone(), &mut set),
            other
        );
        let ok = json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "tu3", "content": "fine", "is_error": false}
        ]}});
        assert_eq!(stamp_user_rejected_tool_results(ok.clone(), &mut set), ok);
        let truthy = json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "tu3", "is_error": 1}
        ]}});
        assert_eq!(
            stamp_user_rejected_tool_results(truthy.clone(), &mut set),
            truthy
        );
        let assistant = json!({"type": "assistant", "message": {"content": []}});
        assert_eq!(
            stamp_user_rejected_tool_results(assistant.clone(), &mut set),
            assistant
        );
        assert!(set.contains("tu3"));
    }

    #[test]
    fn the_bound_clears_past_200() {
        let mut set = UserRejectedIds::default();
        for i in 0..=USER_REJECTED_CAP {
            set.mark(Some(&json!(format!("t{i}"))));
        }
        assert_eq!(set.len(), 201);
        assert!(set.contains("t0"));
        set.mark(Some(&json!("t201")));
        assert_eq!(set.len(), 1);
        assert!(set.contains("t201") && !set.contains("t0"));
    }

    #[test]
    fn falsy_ids_are_skipped_and_non_strings_only_count() {
        let mut set = UserRejectedIds::default();
        for v in [json!(""), json!(0), json!(false), Value::Null] {
            set.mark(Some(&v));
        }
        set.mark(None);
        assert!(set.is_empty());
        set.mark(Some(&json!(7)));
        set.mark(Some(&json!(7.0)));
        set.mark(Some(&json!(true)));
        set.mark(Some(&json!({"a": 1})));
        set.mark(Some(&json!({"a": 1})));
        set.mark(Some(&json!([])));
        assert_eq!(set.len(), 5);
        assert!(!set.contains("7"));
    }
}
