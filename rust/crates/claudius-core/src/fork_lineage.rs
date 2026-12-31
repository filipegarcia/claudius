//! `lib/server/fork-lineage.ts` (CC 2.1.330): "[VSCode] Fixed a forked
//! conversation running the original conversation's `/loop` schedules a second
//! time".
//!
//! The SDK's `forkSession` copies the source transcript into a new file, giving
//! every copied line a fresh `uuid` and a `forkedFrom: { sessionId,
//! messageUuid }`. `getSessionMessages` (and our `transcript::session_messages`)
//! drops that field, so Claudius's replay couldn't tell copied history from the
//! fork's own turns: the source's `CronCreate` / `ScheduleWakeup` calls were
//! tracked as the fork's loops — shown as running in the Activity rail and
//! holding the fork's process alive in the idle reaper — though they live in
//! the source session, not the fork.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};

use crate::jsonl_lines::JsonlLines;
use crate::{node_path, paths};

/// `{ sessionId, messageUuid }` stamped by `forkSession` on every copied line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForkedFrom {
    pub session_id: String,
    pub message_uuid: String,
}

impl ForkedFrom {
    pub fn to_json(&self) -> Value {
        json!({
            "sessionId": self.session_id,
            "messageUuid": self.message_uuid,
        })
    }
}

/// `readForkedFromByUuid(file, projectsBase)`: map each copied line's own
/// `uuid` to its `forkedFrom`, read straight from the JSONL. Empty for a
/// session that isn't a fork, when `file` escapes `projects_base`, and on any
/// read error.
pub fn read_forked_from_by_uuid(file: &Path, projects_base: &Path) -> HashMap<String, ForkedFrom> {
    let mut out = HashMap::new();
    let base = node_path::resolve(&[&projects_base.to_string_lossy()]);
    let target = node_path::resolve(&[&base, &file.to_string_lossy()]);
    let prefix = if base.ends_with(std::path::MAIN_SEPARATOR) {
        base.clone()
    } else {
        format!("{base}{}", std::path::MAIN_SEPARATOR)
    };
    if !target.starts_with(&prefix) {
        return out;
    }
    let Ok(f) = crate::read_meter::open(Path::new(&target)) else {
        return out;
    };
    for line in JsonlLines::new(f) {
        let Ok(line) = line else {
            return HashMap::new();
        };
        if !line.contains("\"forkedFrom\"") {
            continue;
        }
        let Some(entry) = crate::transcript::read_line(&line) else {
            continue; // torn line
        };
        let Some(uuid) = entry.get("uuid").and_then(Value::as_str) else {
            continue;
        };
        let Some(ff) = entry.get("forkedFrom").and_then(Value::as_object) else {
            continue;
        };
        let session_id = ff
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let message_uuid = ff
            .get("messageUuid")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        out.insert(
            uuid.to_owned(),
            ForkedFrom {
                session_id,
                message_uuid,
            },
        );
    }
    out
}

/// [`read_forked_from_by_uuid`] against the default Claude projects root
/// ([`paths::sdk_projects_dir`]).
pub fn read_forked_from_by_uuid_default(file: &Path) -> HashMap<String, ForkedFrom> {
    read_forked_from_by_uuid(file, &paths::sdk_projects_dir())
}

/// `withForkedFrom(msg, forked)`: put `forkedFrom` back on a replayed message
/// whose `uuid` was copied from the source session, so the loop trackers
/// (server and client) can tell it apart. Returns the message itself when it
/// wasn't copied.
pub fn with_forked_from(mut msg: Value, forked: &HashMap<String, ForkedFrom>) -> Value {
    if forked.is_empty() {
        return msg;
    }
    let ff = msg
        .get("uuid")
        .and_then(Value::as_str)
        .and_then(|u| forked.get(u));
    if let Some(ff) = ff
        && let Some(obj) = msg.as_object_mut()
    {
        obj.insert("forkedFrom".into(), ff.to_json());
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_copied_lines_and_skips_own_and_torn_lines() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("proj-a");
        std::fs::create_dir_all(&proj).unwrap();
        let file = proj.join("fork.jsonl");
        std::fs::write(
            &file,
            [
                r#"{"type":"user","uuid":"u1","forkedFrom":{"sessionId":"src","messageUuid":"m1"}}"#,
                r#"{"type":"assistant","uuid":"a1","forkedFrom":{"sessionId":"src","messageUuid":"m2"}}"#,
                r#"{"type":"assistant","uuid":"a2","forkedFrom":{"sessionId":123}}"#,
                r#"{"type":"assistant","uuid":"own"}"#,
                r#"{"type":"assistant","uuid":"torn","forkedFrom":{"sessionId":"#,
                r#"{"type":"assistant","uuid":"nullff","forkedFrom":null}"#,
            ]
            .join("\n"),
        )
        .unwrap();

        let map = read_forked_from_by_uuid(&file, dir.path());
        assert_eq!(map.len(), 3);
        assert_eq!(
            map.get("u1"),
            Some(&ForkedFrom {
                session_id: "src".into(),
                message_uuid: "m1".into(),
            })
        );
        assert_eq!(
            map.get("a1"),
            Some(&ForkedFrom {
                session_id: "src".into(),
                message_uuid: "m2".into(),
            })
        );
        assert_eq!(
            map.get("a2"),
            Some(&ForkedFrom {
                session_id: String::new(),
                message_uuid: String::new(),
            })
        );
        assert!(!map.contains_key("own"));
        assert!(!map.contains_key("nullff"));
    }

    #[test]
    fn rejects_path_escape_and_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let file = outside.path().join("escape.jsonl");
        std::fs::write(
            &file,
            r#"{"uuid":"u1","forkedFrom":{"sessionId":"src","messageUuid":"m1"}}"#,
        )
        .unwrap();
        assert!(read_forked_from_by_uuid(&file, dir.path()).is_empty());
        assert!(read_forked_from_by_uuid(Path::new("../escape.jsonl"), dir.path()).is_empty());
        assert!(read_forked_from_by_uuid(&dir.path().join("nope.jsonl"), dir.path()).is_empty());
    }

    #[test]
    fn with_forked_from_attaches_only_for_copied_uuids() {
        let mut forked = HashMap::new();
        forked.insert(
            "a1".into(),
            ForkedFrom {
                session_id: "src".into(),
                message_uuid: "m1".into(),
            },
        );
        let copied = with_forked_from(json!({"type": "assistant", "uuid": "a1"}), &forked);
        assert_eq!(
            copied["forkedFrom"],
            json!({"sessionId": "src", "messageUuid": "m1"})
        );
        let own = with_forked_from(json!({"type": "assistant", "uuid": "a2"}), &forked);
        assert!(own.get("forkedFrom").is_none());
        let no_uuid = with_forked_from(json!({"type": "assistant"}), &forked);
        assert!(no_uuid.get("forkedFrom").is_none());
    }
}
