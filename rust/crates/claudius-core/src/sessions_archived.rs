//! A session's `archived` mark (SDK 0.3.327, `archiveSession` /
//! `unarchiveSession`), as `listSessions` and `getSessionInfo` read it.
//!
//! - **Where:** `<project dir>/<sessionId>/archived.json`, beside the
//!   session's `custom-title.json` (`YT`).
//! - **Format:** what the SDK writes (`WQ`): `{"archived":<bool>,"at":<ISO
//!   time>,"by":"sdk"}`, mode 0600 in a 0700 folder; the CLI writes the same
//!   record. Read back (`Qh`) only if it opens without following a link and
//!   without blocking, is a regular file of at most 4096 bytes, `JSON.parse`s,
//!   and passes the zod object `{archived: boolean, at: iso.datetime({offset:
//!   true})}` (other keys are ignored). Anything else is no mark.
//! - **What a listing shows** (`$B`): no mark, no `archived` key; a mark with
//!   `archived: false`, `false`; with `archived: true`, `true` unless the
//!   transcript's tail (or its head, when the head isn't the tail) has a
//!   prompt the user sent after `at` (`HB` / `fNe`), which unarchives it
//!   (`false`) without touching the file. `listSessions` has no option to
//!   hide archived sessions: they are listed with `archived: true`.
//!
//! Claudius never writes the mark (the TS app calls neither function); only
//! the listing's read is ported.

use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::sessions_store::{self, HeadTail, parse_line};

/// `qT`: the largest mark read.
const MAX_MARK_BYTES: u64 = 4096;

/// zod 4's `iso.datetime({ offset: true })` pattern (`IH`): a calendar date
/// (leap years checked), `T`, a time with seconds and an optional fraction,
/// then `Z` or a `±hh:mm` offset. JS `\d` is ASCII.
static ISO_DATETIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:(?:[0-9][0-9][2468][048]|[0-9][0-9][13579][26]|[0-9][0-9]0[48]|[02468][048]00|[13579][26]00)-02-29",
        r"|[0-9]{4}-(?:(?:0[13578]|1[02])-(?:0[1-9]|[12][0-9]|3[01])|(?:0[469]|11)-(?:0[1-9]|[12][0-9]|30)|(?:02)-(?:0[1-9]|1[0-9]|2[0-8])))",
        r"T(?:(?:[01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9](?:\.[0-9]+)?(?:Z|([+-](?:[01][0-9]|2[0-3]):[0-5][0-9])))$",
    ))
    .unwrap()
});

/// A mark read back (`Qh`'s `{ archived, atMs }`). `at_ms` is `None` where
/// `Date.parse(at)` is `NaN`.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchiveMark {
    pub archived: bool,
    pub at_ms: Option<i64>,
}

/// `Qh(transcript, sessionId)`: the mark beside `transcript`, if it reads.
pub fn read_mark(transcript: &Path, session_id: &str) -> Option<ArchiveMark> {
    let path = transcript.parent()?.join(session_id).join("archived.json");
    let raw = read_gated(&path)?;
    parse_mark(&parse_line(&raw)?)
}

/// `readFileFdGated(path, 4096)`: opened `O_NOFOLLOW | O_NONBLOCK`, a
/// regular file no larger than the cap, decoded as lossy UTF-8.
fn read_gated(path: &Path) -> Option<String> {
    let mut f = sessions_store::open_no_follow(path).ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_MARK_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    (&mut f).take(meta.len()).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// The zod object `cNe`: a non-array object with a boolean `archived` and an
/// `at` matching [`ISO_DATETIME`].
fn parse_mark(v: &Value) -> Option<ArchiveMark> {
    let o = v.as_object()?;
    let archived = o.get("archived")?.as_bool()?;
    let at = o.get("at")?.as_str()?;
    if !ISO_DATETIME.is_match(at) {
        return None;
    }
    Some(ArchiveMark {
        archived,
        at_ms: crate::js_date::date_parse(at),
    })
}

/// `$B(mark, headTail)`: the session's `archived` field, with the head and
/// tail's [`last_prompt`].
pub fn state(
    mark: Option<&ArchiveMark>,
    last_prompt: impl FnOnce() -> Option<i64>,
) -> Option<bool> {
    let mark = mark?;
    if !mark.archived {
        return Some(false);
    }
    let Some(at) = mark.at_ms else {
        // `o > NaN` is never true: nothing unarchives it.
        return Some(true);
    };
    Some(last_prompt().is_none_or(|t| t <= at))
}

/// The time of the last prompt the user sent in `ht`: `HB` (one after a
/// given time) for any time.
pub fn last_prompt(ht: &HeadTail) -> Option<i64> {
    let head = if ht.head == ht.tail { "" } else { &ht.head };
    let time = |line: &str| {
        if !(line.contains("\"user\"") || line.contains("\"queued_command\""))
            || line.contains("\"tool_result\"")
        {
            return None;
        }
        parse_line(line).and_then(|v| prompt_time(&v))
    };
    let lines = ht.tail.split('\n').chain(head.split('\n'));
    lines.filter_map(time).max()
}

/// `fNe(entry)`: the time of a prompt the user sent, read from a `user`
/// entry or a `queued_command` attachment that passes the zod union `dNe`;
/// `None` for anything else, a non-human origin, a tool result, a
/// command's own line, or a timestamp `Date.parse` can't read.
fn prompt_time(v: &Value) -> Option<i64> {
    let e = v.as_object()?;
    let (content, origin, timestamp) = match e.get("type")?.as_str()? {
        "user" => {
            if !user_entry_shape(e) {
                return None;
            }
            let message = e.get("message")?.as_object()?;
            (
                message.get("content").cloned(),
                e.get("origin"),
                e.get("timestamp")?.as_str()?,
            )
        }
        "attachment" => {
            if !optional_false(e, "isSidechain") {
                return None;
            }
            let timestamp = e.get("timestamp")?.as_str()?;
            let a = e.get("attachment")?.as_object()?;
            let mode_ok = match a.get("commandMode") {
                None => true,
                Some(m) => matches!(m.as_str(), Some("prompt" | "bash")),
            };
            if a.get("type").and_then(Value::as_str) != Some("queued_command")
                || !mode_ok
                || !optional_false(a, "isMeta")
            {
                return None;
            }
            (a.get("prompt").cloned(), a.get("origin"), timestamp)
        }
        _ => return None,
    };
    // Either variant's `origin` is `{ kind: string }` or absent; any origin
    // but `{ kind: "human" }` (a malformed one included) is not a prompt.
    let human = origin.map(|o| o.get("kind").and_then(Value::as_str) == Some("human"));
    if human == Some(false) {
        return None;
    }
    // `pNe`: an array of objects with a string `type`, or nothing.
    let blocks: Vec<Map<String, Value>> = match &content {
        Some(Value::String(s)) => vec![json!({"type": "text", "text": s}).as_object()?.clone()],
        Some(Value::Array(items))
            if items
                .iter()
                .all(|b| b.get("type").is_some_and(Value::is_string) && b.is_object()) =>
        {
            items
                .iter()
                .filter_map(|b| b.as_object().cloned())
                .collect()
        }
        _ => Vec::new(),
    };
    fn block_type(b: &Map<String, Value>) -> Option<&str> {
        b.get("type").and_then(Value::as_str)
    }
    if blocks.iter().any(|b| block_type(b) == Some("tool_result")) {
        return None;
    }
    let texts: Vec<&str> = blocks
        .iter()
        .map(|b| {
            b.get("text").and_then(Value::as_str).map_or("", |t| {
                t.trim_start_matches(claudius_agent::js::is_whitespace)
            })
        })
        .collect();
    let sent = if human.is_some() {
        texts.iter().any(|t| !t.is_empty())
            && !texts.iter().any(|t| t.starts_with("<command-name>"))
    } else {
        let entry = json!({"type": "user", "message": {"content": content}});
        sessions_store::prompt_of_entry(&entry, &mut String::new()).is_some()
            || texts.iter().any(|t| t.starts_with("<command-message>"))
    } || blocks
        .iter()
        .any(|b| matches!(block_type(b), Some("image" | "document")));
    if !sent {
        return None;
    }
    crate::js_date::date_parse(timestamp)
}

/// The zod object for a `user` entry in `dNe`, past `type`: the optional
/// fields it pins. (Its string `timestamp`, object `message` and `origin`
/// are checked where [`prompt_time`] reads them.)
fn user_entry_shape(e: &Map<String, Value>) -> bool {
    let absent = |k: &str| !e.contains_key(k);
    e.get("promptSource").is_none_or(Value::is_string)
        && absent("persist")
        && e.get("turnOrigin")
            .is_none_or(|t| matches!(t.as_str(), Some("human" | "sdk" | "unknown")))
        && e.get("toolUseResult").is_none_or(Value::is_null)
        && [
            "isCompactSummary",
            "isSidechain",
            "isVirtual",
            "isVisibleInTranscriptOnly",
            "isMeta",
            "textNotTyped",
            "handedOff",
            "queueSkipAttachments",
        ]
        .iter()
        .all(|k| optional_false(e, k))
        && absent("wakeupSource")
        && absent("scheduledTaskId")
}

/// `z.literal(false).optional()`.
fn optional_false(o: &Map<String, Value>, k: &str) -> bool {
    o.get(k).is_none_or(|v| *v == Value::Bool(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ht(head: &str, tail: &str) -> HeadTail {
        HeadTail {
            head: head.into(),
            tail: tail.into(),
            mtime_ms: 0,
            size: 0,
        }
    }

    fn mark(archived: bool, at: &str) -> ArchiveMark {
        parse_mark(&json!({"archived": archived, "at": at})).unwrap()
    }

    #[test]
    fn the_mark_parses_like_the_zod_object() {
        let ok = |v: Value| parse_mark(&v).is_some();
        assert!(ok(
            json!({"archived": true, "at": "2026-01-01T00:00:00Z", "by": "sdk"})
        ));
        assert!(ok(
            json!({"archived": false, "at": "2024-02-29T10:00:00.123456+05:30"})
        ));
        assert!(!ok(json!({"archived": true, "at": "2026-02-29T00:00:00Z"})));
        assert!(!ok(json!({"archived": true, "at": "2026-01-01T00:00Z"})));
        assert!(!ok(json!({"archived": true, "at": "2026-01-01T24:00:00Z"})));
        assert!(!ok(
            json!({"archived": true, "at": "2026-01-01T00:00:00+0530"})
        ));
        assert!(!ok(
            json!({"archived": "true", "at": "2026-01-01T00:00:00Z"})
        ));
        assert!(!ok(json!({"archived": true})));
        assert!(!ok(json!([true, "2026-01-01T00:00:00Z"])));
        assert!(ok(json!({"archived": true, "at": "2000-02-29T00:00:00Z"})));
        assert!(!ok(json!({"archived": true, "at": "1900-02-29T00:00:00Z"})));
        assert!(!ok(
            json!({"archived": true, "at": "\u{0661}026-01-01T00:00:00Z"})
        ));
    }

    #[test]
    fn a_prompt_after_the_mark_unarchives() {
        let m = mark(true, "2026-01-01T00:00:10Z");
        let state = |m: Option<&ArchiveMark>, ht: HeadTail| super::state(m, || last_prompt(&ht));
        let line = |extra: &str| {
            format!(
                r#"{{"type":"user","timestamp":"2026-01-01T00:00:11Z","message":{{"content":"hi"}}{extra}}}"#
            )
        };
        assert_eq!(state(Some(&m), ht("", &line(""))), Some(false));
        assert_eq!(state(Some(&m), ht("", "")), Some(true));
        assert_eq!(state(None, ht("", &line(""))), None);
        assert_eq!(
            state(Some(&mark(false, "2026-01-01T00:00:10Z")), ht("", "")),
            Some(false)
        );
        // Not a prompt the user sent.
        for extra in [
            r#","isMeta":true"#,
            r#","origin":{"kind":"task-notification"}"#,
            r#","wakeupSource":"cron""#,
            r#","persist":null"#,
            r#","toolUseResult":"x""#,
        ] {
            assert_eq!(state(Some(&m), ht("", &line(extra))), Some(true), "{extra}");
        }
        assert_eq!(
            state(Some(&m), ht("", &line(r#","origin":{"kind":"human"}"#))),
            Some(false)
        );
        // Only the head has it: read only when the head isn't the tail.
        assert_eq!(state(Some(&m), ht(&line(""), "{}")), Some(false));
        let same = line("");
        assert_eq!(
            state(
                Some(&ArchiveMark {
                    archived: true,
                    at_ms: Some(i64::MAX)
                }),
                ht(&same, &same)
            ),
            Some(true)
        );
    }

    #[test]
    fn what_counts_as_a_prompt() {
        let at = |content: Value, origin: Option<&str>| {
            let mut e = json!({"type": "user", "timestamp": "2026-01-01T00:00:01Z", "message": {"content": content}});
            if let Some(k) = origin {
                e["origin"] = json!({"kind": k});
            }
            prompt_time(&e).is_some()
        };
        assert!(at(json!("hello"), None));
        assert!(!at(json!("<command-name>/clear</command-name>"), None));
        assert!(at(json!("<command-message>x</command-message>"), None));
        assert!(!at(
            json!("<local-command-stdout>x</local-command-stdout>"),
            None
        ));
        assert!(at(
            json!("<local-command-stdout>x</local-command-stdout>"),
            Some("human")
        ));
        assert!(!at(
            json!("  <command-name>/x</command-name>"),
            Some("human")
        ));
        assert!(!at(json!("   "), Some("human")));
        assert!(at(json!([{"type": "image", "source": {}}]), None));
        assert!(!at(json!([{"type": "tool_result", "content": "x"}]), None));
        assert!(!at(
            json!([{"type": "tool_result", "content": "x"}, {"type": "text", "text": "hi"}]),
            Some("human")
        ));
        // Not all blocks typed: `pNe` fails, so no text, no image.
        assert!(!at(json!([{"type": "image"}, {"x": 1}]), Some("human")));
        assert!(at(json!([{"type": "text", "text": "hi"}, 5]), None));
        let queued = json!({"type": "attachment", "timestamp": "2026-01-01T00:00:01Z",
            "attachment": {"type": "queued_command", "prompt": "next"}});
        assert!(prompt_time(&queued).is_some());
        let mut bash = queued.clone();
        bash["attachment"]["commandMode"] = json!("task");
        assert!(prompt_time(&bash).is_none());
    }
}
