//! `lib/shared/read-tool-paths.ts` and the session's B2.3 re-seed: the
//! files the model has Read, so that after a `compact_boundary` (which strips
//! the CLI's readFileState cache) they can be replayed through
//! `seed_read_state(path, mtime)` and a later Edit doesn't fail "file not
//! read yet".

use std::collections::HashMap;
use std::time::SystemTime;

use claudius_agent::js;
use indexmap::IndexMap;
use serde_json::Value;

/// `extractReadPaths(message)`: the non-empty `file_path` of every `Read`
/// `tool_use` block in an assistant message's `message.content`, in order
/// and with repeats. Anything else, including an unexpected shape, yields
/// nothing.
pub fn extract_read_paths(message: &Value) -> Vec<String> {
    if message.get("type").and_then(Value::as_str) != Some("assistant") {
        return Vec::new();
    }
    let Some(content) = message
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    content
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
        .filter(|b| b.get("name").and_then(Value::as_str) == Some("Read"))
        .filter_map(|b| b.get("input")?.get("file_path")?.as_str())
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The files Claude has read whole, each with its time at the last read, or
/// at Claude's own edit after it (GF820).
#[derive(Debug, Default)]
pub struct ReadTimes {
    times: IndexMap<String, i64>,
    /// Calls without a result yet, by `tool_use` id.
    open: HashMap<String, (String, bool)>,
}

impl ReadTimes {
    /// Reads a message of the CLI. The files whose time to take now: a read or
    /// an edit of theirs went well.
    pub fn note(&mut self, message: &Value) -> Vec<String> {
        // A subagent's reads aren't Claude's.
        if message.get("parent_tool_use_id").is_some_and(js::truthy) {
            return Vec::new();
        }
        let blocks = message.get("message").and_then(|m| m.get("content"));
        let Some(blocks) = blocks.and_then(Value::as_array) else {
            return Vec::new();
        };
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let mut seen = Vec::new();
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    let input = block.get("input").unwrap_or(&Value::Null);
                    let name = block.get("name").and_then(Value::as_str);
                    let read = name == Some("Read");
                    let part = ["offset", "limit", "pages"]
                        .iter()
                        .any(|k| input.get(k).is_some_and(|v| !v.is_null()));
                    let edit = matches!(name, Some("Edit" | "MultiEdit" | "Write"));
                    if let Some(id) = text(block, "id")
                        && let Some(path) = text(input, "file_path").filter(|p| !p.is_empty())
                        && (read && !part || edit)
                    {
                        self.open.insert(id, (path, read));
                    }
                }
                Some("tool_result") => {
                    let call = text(block, "tool_use_id").and_then(|id| self.open.remove(&id));
                    let Some((path, read)) = call else {
                        continue;
                    };
                    let file = message.get("tool_use_result").and_then(|r| r.get("file"));
                    let lines = |k: &str| file.and_then(|f| f.get(k)).and_then(Value::as_f64);
                    let cut =
                        lines("numLines") < lines("totalLines") && lines("numLines").is_some();
                    if block.get("is_error").is_some_and(js::truthy)
                        || read && cut
                        || !read && !self.times.contains_key(&path)
                    {
                        continue;
                    }
                    seen.push(path);
                }
                _ => {}
            }
        }
        seen
    }

    /// The time `path` has now; None, where it has none, forgets it.
    pub fn set(&mut self, path: String, modified: Option<SystemTime>) {
        match modified {
            Some(t) => {
                self.times.insert(path, floored_mtime_ms(t));
            }
            None => {
                self.times.shift_remove(&path);
            }
        }
    }

    pub fn get(&self, i: usize) -> Option<(String, i64)> {
        self.times.get_index(i).map(|(p, t)| (p.clone(), *t))
    }
}

/// `Math.floor(stat.mtimeMs)`: Node's `mtimeMs` is the double
/// `sec * 1e3 + nsec / 1e6`, so a time a few nanoseconds short of a whole
/// second floors up to it. The CLI derives the mtime it compares against the
/// same way.
pub fn floored_mtime_ms(t: SystemTime) -> i64 {
    crate::node_fs::mtime_ms(t).floor() as i64
}

#[cfg(test)]
mod tests {
    use super::floored_mtime_ms;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn the_mtime_floors_nodes_double() {
        for (sec, nsec, want) in [
            (1_700_000_000, 999_999_999, 1_700_000_001_000),
            (1_700_000_000, 999_999_000, 1_700_000_000_999),
            (1_792_970_818, 569_123_456, 1_792_970_818_569),
            (0, 1, 0),
        ] {
            let t = UNIX_EPOCH + Duration::new(sec, nsec);
            assert_eq!(floored_mtime_ms(t), want, "{sec}.{nsec}");
        }
        for (before, want) in [
            (Duration::new(1, 500_000_000), -1500),
            (Duration::new(2, 0), -2000),
            (Duration::new(0, 1), -1),
            // Far enough back that a truncating split rounds differently.
            (
                Duration::new(380_674_193_700_000, 844_687_930),
                -380_674_193_700_000_896,
            ),
        ] {
            assert_eq!(floored_mtime_ms(UNIX_EPOCH - before), want, "{before:?}");
        }
    }
}
