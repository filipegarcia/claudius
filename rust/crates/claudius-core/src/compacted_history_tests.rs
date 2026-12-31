//! `fullHistoryMessages` (`session-viewer-compacted-history.test.ts`), and
//! a differential test against a plain `Value` port of the TS (each line
//! `JSON.parse`d, stitched as the TS stitches it, the chain built by
//! `transcript::reference_session_messages`, annotated).

use serde_json::{Value, json};

use super::*;
use crate::transcript;

// The generator `transcript_index`'s tests load too (their module is
// private to it, so it can't be shared through a `use`).
#[allow(clippy::duplicate_mod)]
#[path = "../tests/common_transcript/mod.rs"]
mod synth;

const S: &str = "5e551011-0000-4000-8000-00000000c0de";

fn id(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

const SUMMARY_1: &str = "This session is being continued from a previous conversation that ran out of context. Summary: the user asked two questions.";
const SUMMARY_2: &str = "This session is being continued from a previous conversation that ran out of context. Summary: the user asked three questions.";

/// The TS test's fixture: the shape of a real transcript (CLI 2.1.3xx). The
/// first boundary's `logicalParentUuid` points at a message never written,
/// the compaction kept its last messages (`preservedSegment` /
/// `preservedMessages`), and a subagent's sidechain line sits between the
/// kept tail and the boundary.
fn fixture(cwd: &str) -> Vec<Value> {
    let (u1, a1, u2, a2, stop, side) = (id(1), id(2), id(3), id(4), id(5), id(6));
    let (b1, att, cs1, u3, a3) = (id(7), id(8), id(9), id(10), id(11));
    let (b2, cs2, u4, a4) = (id(12), id(13), id(14), id(15));
    let never = id(99);
    let mut t = 0;
    let mut base = |mut v: Value| {
        let o = v.as_object_mut().unwrap();
        let mut b = serde_json::Map::new();
        b.insert("isSidechain".into(), json!(false));
        b.insert("cwd".into(), json!(cwd));
        b.insert("sessionId".into(), json!(S));
        b.insert(
            "timestamp".into(),
            json!(format!("2026-11-14T10:00:{t:02}.000Z")),
        );
        t += 1;
        for (k, x) in std::mem::take(o) {
            b.insert(k, x);
        }
        Value::Object(b)
    };
    let user = |uuid: &str, parent: Option<&str>, content: &str| json!({"type": "user", "uuid": uuid, "parentUuid": parent, "message": {"role": "user", "content": content}});
    let assistant = |uuid: &str, parent: &str, text: &str| json!({"type": "assistant", "uuid": uuid, "parentUuid": parent, "message": {"id": format!("msg_{uuid}"), "role": "assistant", "content": [{"type": "text", "text": text}]}});
    let summary = |uuid: &str, parent: &str, content: &str| {
        let mut v = user(uuid, Some(parent), content);
        v["isCompactSummary"] = json!(true);
        v["isVisibleInTranscriptOnly"] = json!(true);
        v
    };
    vec![
        base(user(&u1, None, "first question")),
        base(assistant(&a1, &u1, "first answer")),
        base(user(&u2, Some(&a1), "second question")),
        base(assistant(&a2, &u2, "second answer")),
        base(
            json!({"type": "system", "subtype": "stop_hook_summary", "uuid": stop, "parentUuid": a2, "content": ""}),
        ),
        base(
            json!({"type": "assistant", "uuid": side, "parentUuid": null, "isSidechain": true, "agentId": "a1", "message": {"id": "msg_side", "role": "assistant", "content": [{"type": "text", "text": "subagent"}]}}),
        ),
        json!({"type": "custom-title", "customTitle": "Fixture", "sessionId": S}),
        json!({"type": "mode", "mode": "normal", "sessionId": S}),
        base(json!({
            "type": "system", "subtype": "compact_boundary", "uuid": b1, "parentUuid": null,
            "logicalParentUuid": never, "content": "Conversation compacted",
            "compactMetadata": {
                "trigger": "auto", "preTokens": 369213, "postTokens": 15975, "durationMs": 75831,
                "preservedSegment": {"headUuid": u2, "anchorUuid": cs1, "tailUuid": stop},
                "preservedMessages": {"anchorUuid": cs1, "uuids": [u2, a2, stop], "allUuids": [u2, a2, stop, never]},
            },
        })),
        base(
            json!({"type": "attachment", "uuid": att, "parentUuid": b1, "attachment": {"type": "todo_reminder"}}),
        ),
        base(summary(&cs1, &att, SUMMARY_1)),
        base(user(&u3, Some(&cs1), "third question")),
        base(assistant(&a3, &u3, "third answer")),
        base(json!({
            "type": "system", "subtype": "compact_boundary", "uuid": b2, "parentUuid": null,
            "logicalParentUuid": a3, "content": "Conversation compacted",
            "compactMetadata": {"trigger": "manual", "preTokens": 111123, "postTokens": 7072},
        })),
        base(summary(&cs2, &b2, SUMMARY_2)),
        base(user(&u4, Some(&cs2), "fourth question")),
        base(assistant(&a4, &u4, "fourth answer")),
    ]
}

fn jsonl(entries: &[Value]) -> String {
    let mut s = entries
        .iter()
        .map(|e| serde_json::to_string(e).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    s.push('\n');
    s
}

/// The stitched entries, keyed by uuid.
fn stitched_by_uuid(text: &str) -> HashMap<String, Value> {
    stitch_text(text)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| Some((v.get("uuid")?.as_str()?.to_owned(), v)))
        .collect()
}

fn text(m: &Value) -> String {
    match &m["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| b["text"].as_str().unwrap_or_default())
            .collect(),
        _ => String::new(),
    }
}

fn at(list: &[Value], uuid: &str) -> usize {
    list.iter()
        .position(|m| m["uuid"] == uuid)
        .unwrap_or_else(|| panic!("{uuid} not listed"))
}

// ───────────────────────────── stitchCompactedHistory ─────────────────────

#[test]
fn a_dangling_logical_parent_links_to_the_last_main_chain_entry_before() {
    let s = stitched_by_uuid(&jsonl(&fixture("/x")));
    // Not the sidechain line written after it, not the never-written uuid.
    assert_eq!(s[&id(7)]["parentUuid"], json!(id(5)));
}

#[test]
fn a_logical_parent_earlier_in_the_file_is_used() {
    assert_eq!(
        stitched_by_uuid(&jsonl(&fixture("/x")))[&id(12)]["parentUuid"],
        json!(id(11))
    );
}

#[test]
fn preservation_metadata_is_dropped_the_rest_kept() {
    let s = stitched_by_uuid(&jsonl(&fixture("/x")));
    assert_eq!(
        s[&id(7)]["compactMetadata"],
        json!({"trigger": "auto", "preTokens": 369213, "postTokens": 15975, "durationMs": 75831})
    );
    // Key order kept: `parentUuid` in its place, the metadata's keys too.
    let line = stitch_text(&jsonl(&fixture("/x")))
        .unwrap()
        .lines()
        .find(|l| l.contains(&id(7)) && l.contains("compact_boundary"))
        .unwrap()
        .to_owned();
    assert!(
        line.starts_with(&format!(
            r#"{{"isSidechain":false,"cwd":"/x","sessionId":"{S}","timestamp":"2026-11-14T10:00:06.000Z","type":"system","subtype":"compact_boundary","uuid":"{}","parentUuid":"{}","#,
            id(7),
            id(5)
        )),
        "{line}"
    );
}

#[test]
fn a_boundary_with_nothing_before_it_stays_a_root() {
    let line = json!({"type": "system", "subtype": "compact_boundary", "uuid": id(7), "parentUuid": null, "logicalParentUuid": id(99)});
    let s = stitched_by_uuid(&jsonl(&[line]));
    assert_eq!(s[&id(7)]["parentUuid"], Value::Null);
    // A missing `parentUuid` is added (at the end).
    let line = json!({"type": "system", "subtype": "compact_boundary", "uuid": id(7)});
    let out = stitch_text(&jsonl(&[line])).unwrap();
    assert_eq!(
        out.trim_end(),
        format!(
            r#"{{"type":"system","subtype":"compact_boundary","uuid":"{}","parentUuid":null}}"#,
            id(7)
        )
    );
}

#[test]
fn which_entries_are_main_chain_for_the_relink() {
    let u = |n: u32, extra: Value| {
        let mut v =
            json!({"type": "user", "uuid": id(n), "parentUuid": null, "message": {"content": "x"}});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    let boundary =
        json!({"type": "system", "subtype": "compact_boundary", "uuid": id(50), "parentUuid": ""});
    for (extra, want) in [
        (json!({}), Some(2)),
        // `isSidechain !== true`: only `true` itself skips it.
        (json!({"isSidechain": true}), Some(1)),
        (json!({"isSidechain": "yes"}), Some(2)),
        (json!({"isSidechain": 1}), Some(2)),
        (json!({"teamName": "t"}), Some(1)),
        (json!({"teamName": ""}), Some(2)),
        (json!({"type": "progress"}), Some(1)),
        (json!({"type": "summary"}), Some(1)),
        (
            json!({"type": "attachment", "attachment": {"type": "fork_briefing"}}),
            Some(1),
        ),
        (
            json!({"type": "attachment", "attachment": {"type": "todo"}}),
            Some(2),
        ),
        (
            json!({"type": "user", "attachment": {"type": "fork_briefing"}}),
            Some(2),
        ),
        (json!({"uuid": 2}), Some(1)),
    ] {
        let lines = [u(1, json!({})), u(2, extra.clone()), boundary.clone()];
        let s = stitched_by_uuid(&jsonl(&lines));
        assert_eq!(
            s[&id(50)]["parentUuid"],
            json!(want.map(id)),
            "second entry {extra}"
        );
    }
}

#[test]
fn only_root_boundaries_are_relinked() {
    let lines = [
        json!({"type": "user", "uuid": id(1), "parentUuid": null, "message": {"content": "x"}}),
        // A parent already set: left as written, metadata and all.
        json!({"type": "system", "subtype": "compact_boundary", "uuid": id(2), "parentUuid": id(1), "compactMetadata": {"preservedSegment": {"headUuid": id(1)}}}),
        // Not a boundary.
        json!({"type": "system", "subtype": "local_command", "uuid": id(3), "parentUuid": null}),
        json!({"type": "user", "subtype": "compact_boundary", "uuid": id(4), "parentUuid": null}),
        // `parentUuid: 0` is falsy: a root.
        json!({"type": "system", "subtype": "compact_boundary", "uuid": id(5), "parentUuid": 0}),
    ];
    let src = jsonl(&lines);
    let s = stitched_by_uuid(&src);
    assert_eq!(s[&id(2)], lines[1]);
    assert_eq!(s[&id(3)]["parentUuid"], Value::Null);
    assert_eq!(s[&id(4)]["parentUuid"], Value::Null);
    assert_eq!(s[&id(5)]["parentUuid"], json!(id(4)));
}

#[test]
fn a_logical_parent_must_come_before_the_boundary() {
    let lines = [
        json!({"type": "user", "uuid": id(1), "parentUuid": null}),
        json!({"type": "system", "subtype": "compact_boundary", "uuid": id(2), "parentUuid": null, "logicalParentUuid": id(3)}),
        json!({"type": "user", "uuid": id(3), "parentUuid": id(2)}),
        // Any earlier entry with that uuid counts, even one the chain skips.
        json!({"type": "custom-title", "uuid": id(9)}),
        json!({"type": "system", "subtype": "compact_boundary", "uuid": id(4), "parentUuid": null, "logicalParentUuid": id(9)}),
        // Itself is not before itself.
        json!({"type": "system", "subtype": "compact_boundary", "uuid": id(5), "parentUuid": null, "logicalParentUuid": id(5)}),
    ];
    let s = stitched_by_uuid(&jsonl(&lines));
    assert_eq!(s[&id(2)]["parentUuid"], json!(id(1)));
    assert_eq!(s[&id(4)]["parentUuid"], json!(id(9)));
    assert_eq!(s[&id(5)]["parentUuid"], json!(id(4)));
}

#[test]
fn a_null_line_throws_where_the_ts_reads_its_uuid() {
    let src = format!("{}\nnull\n", jsonl(&fixture("/x")).trim_end());
    assert_eq!(stitch_text(&src).unwrap_err(), NULL_ENTRY);
    assert_eq!(messages_from_text(&src, true).unwrap_err(), NULL_ENTRY);
    // Other values are read and skipped.
    let src = format!("5\n\"s\"\n[null]\ntrue\n{}", jsonl(&fixture("/x")));
    assert!(messages_from_text(&src, true).is_ok());
}

#[test]
fn lines_are_read_as_import_session_to_store_reads_them() {
    let u = |n: u32, parent: Option<u32>| {
        serde_json::to_string(&json!({"type": "user", "uuid": id(n), "parentUuid": parent.map(id), "message": {"content": format!("m{n}")}})).unwrap()
    };
    // `\r\n` endings, blank lines, leading JSON whitespace: all read.
    let src = format!(
        "{}\r\n\n  {}\r\n\t{}\n",
        u(1, None),
        u(2, Some(1)),
        u(3, Some(2))
    );
    let got: Vec<String> = messages_from_text(&src, true)
        .unwrap()
        .iter()
        .map(text)
        .collect();
    assert_eq!(got, ["m1", "m2", "m3"]);
    // A leading control byte fails `JSON.parse`: that entry is gone, so the
    // chain stops after it. (`getSessionMessages`' own reader trims it.)
    let src = format!(
        "{}\n\u{b}{}\n{}\n",
        u(1, None),
        u(2, Some(1)),
        u(3, Some(2))
    );
    let got: Vec<String> = messages_from_text(&src, true)
        .unwrap()
        .iter()
        .map(text)
        .collect();
    assert_eq!(got, ["m3"]);
    let plain: Vec<String> = transcript::session_messages(&src, true)
        .iter()
        .map(text)
        .collect();
    assert_eq!(plain, ["m1", "m2", "m3"]);
}

// ───────────────────────────── fullHistoryMessages ─────────────────────────

#[test]
fn the_plain_chain_starts_at_the_last_compaction() {
    // The bug: `getSessionMessages` alone.
    let plain: Vec<String> = transcript::session_messages(&jsonl(&fixture("/x")), true)
        .iter()
        .map(text)
        .collect();
    assert!(plain.contains(&"fourth question".to_owned()));
    assert!(!plain.contains(&"first question".to_owned()));
}

#[test]
fn every_turn_before_and_after_each_compaction_in_order() {
    let all = messages_from_text(&jsonl(&fixture("/x")), true).unwrap();
    let convo: Vec<String> = all
        .iter()
        .filter(|m| m["type"] != "system" && m["isCompactSummary"] != true)
        .map(text)
        .collect();
    assert_eq!(
        convo,
        [
            "first question",
            "first answer",
            "second question",
            "second answer",
            "third question",
            "third answer",
            "fourth question",
            "fourth answer",
        ]
    );
    // Subagent lines stay out, as in the SDK's own listing.
    assert!(all.iter().all(|m| m["uuid"] != id(6).as_str()));
}

#[test]
fn each_compaction_is_a_boundary_row_with_its_stats_then_the_summary() {
    let all = messages_from_text(&jsonl(&fixture("/x")), true).unwrap();
    let b1 = &all[at(&all, &id(7))];
    assert_eq!(b1["type"], "system");
    assert_eq!(b1["subtype"], "compact_boundary");
    assert_eq!(
        b1["compactBoundary"],
        json!({"trigger": "auto", "preTokens": 369213, "postTokens": 15975, "durationMs": 75831})
    );
    assert_eq!(
        all[at(&all, &id(12))]["compactBoundary"],
        json!({"trigger": "manual", "preTokens": 111123, "postTokens": 7072})
    );
    assert_eq!(all[at(&all, &id(9))]["isCompactSummary"], true);
    // The kept messages stay where they were written: before the boundary.
    assert!(at(&all, &id(4)) < at(&all, &id(7)));
    assert!(at(&all, &id(7)) < at(&all, &id(9)));
    assert!(at(&all, &id(9)) < at(&all, &id(10)));
    assert_eq!(all[at(&all, &id(5))]["subtype"], "stop_hook_summary");
    // The annotation goes last, after the message's own keys.
    let keys: Vec<&str> = b1.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "type",
            "uuid",
            "session_id",
            "parent_tool_use_id",
            "parent_agent_id",
            "timestamp",
            "subtype",
            "compactBoundary"
        ]
    );
}

#[test]
fn without_system_messages_the_conversation_is_still_complete() {
    let all = messages_from_text(&jsonl(&fixture("/x")), false).unwrap();
    assert!(all.iter().all(|m| m["type"] != "system"));
    assert!(all.iter().map(text).any(|t| t == "first question"));
}

#[test]
fn the_annotation_reads_the_raw_entry() {
    let lines = [
        json!({"type": "user", "uuid": id(1), "parentUuid": null, "message": {"content": "q"}}),
        // A truthy non-string subtype is copied as it is.
        json!({"type": "system", "uuid": id(2), "parentUuid": id(1), "subtype": 7}),
        // A falsy one adds nothing.
        json!({"type": "system", "uuid": id(3), "parentUuid": id(2), "subtype": ""}),
        // Stats only of the right types; a missing or non-object metadata
        // still gives an (empty) `compactBoundary`.
        json!({"type": "system", "uuid": id(4), "parentUuid": id(3), "subtype": "compact_boundary", "compactMetadata": {"trigger": 1, "preTokens": "9", "postTokens": 2.5, "durationMs": -0.0, "x": 1}}),
        json!({"type": "system", "uuid": id(5), "parentUuid": id(4), "subtype": "compact_boundary", "compactMetadata": "meta"}),
        json!({"type": "system", "uuid": id(6), "parentUuid": id(5), "subtype": "compact_boundary"}),
        json!({"type": "assistant", "uuid": id(8), "parentUuid": id(6), "message": {"id": "m", "content": [{"type": "text", "text": "a"}]}}),
        // The last system entry with a uuid is the one read.
        json!({"type": "system", "uuid": id(2), "parentUuid": id(1), "subtype": "later"}),
    ];
    let all = messages_from_text(&jsonl(&lines), true).unwrap();
    let get = |n: u32| all[at(&all, &id(n))].clone();
    assert_eq!(get(2)["subtype"], "later");
    assert!(get(3).get("subtype").is_none());
    assert_eq!(
        js::stringify(&get(4)["compactBoundary"]),
        r#"{"postTokens":2.5,"durationMs":0}"#
    );
    assert_eq!(get(5)["compactBoundary"], json!({}));
    assert_eq!(get(6)["compactBoundary"], json!({}));
    assert!(get(8).get("subtype").is_none());
}

// ───────────────────────────── the read ─────────────────────────────

fn env_for(projects: &std::path::Path) -> ListEnv {
    ListEnv {
        projects: projects.to_path_buf(),
        project_dir_name: None,
    }
}

#[test]
fn the_read_fails_as_import_session_to_store_does() {
    let tmp = tempfile::tempdir().unwrap();
    let projects = tmp.path().join("projects");
    let p = projects.join("-x");
    std::fs::create_dir_all(&p).unwrap();
    let env = env_for(&projects);
    assert_eq!(
        full_history_in("nope", None, true, &env).unwrap_err(),
        "Invalid sessionId: nope"
    );
    assert_eq!(
        full_history_in(&id(1), None, true, &env).unwrap_err(),
        format!("Session {} not found", id(1))
    );
    // An empty transcript isn't found either (the lookup wants a size).
    std::fs::write(p.join(format!("{}.jsonl", id(1))), "").unwrap();
    assert_eq!(
        full_history_in(&id(1), None, true, &env).unwrap_err(),
        format!("Session {} not found", id(1))
    );
    // A directory named like a transcript opens, then fails to read.
    std::fs::create_dir_all(p.join(format!("{}.jsonl", id(2))).join("x")).unwrap();
    assert_eq!(
        full_history_in(&id(2), None, true, &env).unwrap_err(),
        "EISDIR: illegal operation on a directory, read"
    );
    std::fs::write(p.join(format!("{}.jsonl", id(3))), jsonl(&fixture("/x"))).unwrap();
    let all = full_history_in(&id(3), None, true, &env).unwrap();
    assert!(all.iter().map(text).any(|t| t == "first question"));
}

/// The chain rules of SDK 0.3.358 through the whole history (GF151, GF153,
/// GF156). Expected uuids: the TS `fullHistoryMessages` over the same lines,
/// run on the real SDK.
#[test]
fn late_results_and_reused_ids_across_a_compaction() {
    let row = |sec: u32, uuid: &str, parent: Value, ty: &str, more: Value| {
        let mut o = json!({"type": ty, "uuid": uuid, "parentUuid": parent, "timestamp": format!("2026-01-01T00:00:{sec:02}.000Z")});
        for (k, v) in more.as_object().unwrap() {
            o[k] = v.clone();
        }
        o
    };
    let say = |sec, uuid: &str, parent: Value| {
        let message = json!({"message": {"role": "user", "content": uuid}});
        row(sec, uuid, parent, "user", message)
    };
    let assistant = |sec, uuid: &str, parent: &str, msg: &str, block: Value| {
        let message = json!({"message": {"id": msg, "role": "assistant", "content": [block]}});
        row(sec, uuid, json!(parent), "assistant", message)
    };
    let reply = |sec, uuid: &str, parent: &str, msg: &str| {
        assistant(
            sec,
            uuid,
            parent,
            msg,
            json!({"type": "text", "text": uuid}),
        )
    };
    let call = |sec, uuid: &str, parent: &str, msg: &str, tool: &str| {
        let block = json!({"type": "tool_use", "id": tool, "name": "Bash", "input": {}});
        assistant(sec, uuid, parent, msg, block)
    };
    let result = |sec, uuid: &str, parent: &str, tool: &str, source: Value| {
        let block = json!({"type": "tool_result", "tool_use_id": tool, "content": "ok"});
        let more = json!({"message": {"role": "user", "content": [block]}, "sourceToolAssistantUUID": source});
        row(sec, uuid, json!(parent), "user", more)
    };
    let compaction = |sec, uuid: &str| {
        let more = json!({"subtype": "compact_boundary", "content": "Conversation compacted", "compactMetadata": {"trigger": "auto"}});
        row(sec, uuid, json!(null), "system", more)
    };
    let none = || json!(null);
    let cases = [
        // A message id used again: the parallel reply `x` stays before it.
        (
            vec![
                say(1, "a", none()),
                reply(2, "x", "a", "M"),
                reply(3, "b", "a", "M"),
                compaction(4, "B"),
                say(5, "s", json!("B")),
                reply(6, "f", "s", "M"),
            ],
            "a b x B s f",
        ),
        // A tool id used again: its later result answers for both.
        (
            vec![
                say(1, "a", none()),
                call(2, "b1", "a", "M1", "t1"),
                call(2, "b2", "b1", "M1", "t2"),
                row(
                    3,
                    "x",
                    json!("b2"),
                    "attachment",
                    json!({"attachment": {"type": "todo"}}),
                ),
                result(3, "r1", "x", "t1", none()),
                result(3, "r2", "b2", "t2", none()),
                reply(4, "c", "r2", "M2"),
                compaction(5, "B"),
                say(6, "s", json!("B")),
                call(7, "f", "s", "M3", "t1"),
                result(8, "g", "f", "t1", none()),
            ],
            "a b1 b2 r2 c B s f g",
        ),
        // A result the compaction overtook.
        (
            vec![
                say(1, "a", none()),
                call(2, "b", "a", "M", "t1"),
                compaction(4, "B"),
                say(4, "s", json!("B")),
                result(3, "e", "b", "t1", json!("b")),
                reply(6, "f", "e", "N"),
            ],
            "a b B s e f",
        ),
        // A late result on an abandoned branch.
        (
            vec![
                say(0, "q", none()),
                reply(1, "r", "q", "R"),
                say(2, "a", json!("r")),
                call(3, "b", "a", "M", "t1"),
                say(4, "c", json!("r")),
                reply(5, "d", "c", "D"),
                result(6, "e", "b", "t1", none()),
            ],
            "q r c d",
        ),
    ];
    for (entries, want) in cases {
        let list = messages_of(jsonl(&entries).as_bytes(), true).unwrap();
        let got: Vec<&str> = list.iter().map(|m| m["uuid"].as_str().unwrap()).collect();
        assert_eq!(got.join(" "), want);
    }
}

// ───────────────────────────── differential ─────────────────────────────

/// `stitchCompactedHistory` + `getSessionMessages` + `annotateSystemMessages`
/// as the TS runs them, on `Value`s, with the pre-F03 chain builder.
fn reference(src: &[u8], include_system: bool) -> Result<Vec<Value>, String> {
    // `importSessionToStore`: split at `\n`, one `\r` off, empty skipped.
    let mut raw: Vec<Value> = Vec::new();
    for line in src.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if let Some(v) = transcript::read_line(&String::from_utf8_lossy(line)) {
            raw.push(v);
        }
    }
    if raw.iter().any(Value::is_null) {
        return Err(NULL_ENTRY.into());
    }
    let mut first: HashMap<String, usize> = HashMap::new();
    for (i, e) in raw.iter().enumerate() {
        if let Some(u) = e.get("uuid").and_then(Value::as_str) {
            first.entry(u.to_owned()).or_insert(i);
        }
    }
    let main = |e: &Value| {
        e.get("uuid").is_some_and(Value::is_string)
            && matches!(
                e.get("type").and_then(Value::as_str),
                Some("user" | "assistant" | "system" | "attachment")
            )
            && e.get("isSidechain") != Some(&Value::Bool(true))
            && !e.get("teamName").is_some_and(js::truthy)
            && !(e.get("type").and_then(Value::as_str) == Some("attachment")
                && e.get("attachment")
                    .and_then(|a| a.get("type"))
                    .and_then(Value::as_str)
                    == Some("fork_briefing"))
    };
    let mut last: Option<String> = None;
    let mut stitched = Vec::new();
    for (i, e) in raw.iter().enumerate() {
        let mut e = e.clone();
        if e.get("type").and_then(Value::as_str) == Some("system")
            && e.get("subtype").and_then(Value::as_str) == Some("compact_boundary")
            && !e.get("parentUuid").is_some_and(js::truthy)
        {
            let logical = e
                .get("logicalParentUuid")
                .and_then(Value::as_str)
                .filter(|u| first.get(*u).is_some_and(|&at| at < i))
                .map(str::to_owned);
            let target = logical.or(last.clone());
            e["parentUuid"] = target.map_or(Value::Null, Value::String);
            if let Some(cm) = e.get("compactMetadata").filter(|v| js::truthy(v)).cloned() {
                let mut meta = Map::new();
                crate::js_string::spread_into(&mut meta, &cm);
                meta.shift_remove("preservedSegment");
                meta.shift_remove("preservedMessages");
                e["compactMetadata"] = Value::Object(meta);
            }
        }
        if main(&e) {
            last = e["uuid"].as_str().map(str::to_owned);
        }
        stitched.push(serde_json::to_string(&e).unwrap());
    }
    let mut list = transcript::reference_session_messages(&stitched.join("\n"), include_system);
    let mut systems: HashMap<String, Value> = HashMap::new();
    for e in &raw {
        if e.get("type").and_then(Value::as_str) == Some("system")
            && let Some(u) = e.get("uuid").and_then(Value::as_str)
        {
            systems.insert(u.to_owned(), e.clone());
        }
    }
    for m in &mut list {
        if m["type"] != "system" {
            continue;
        }
        let Some(r) = m["uuid"].as_str().and_then(|u| systems.get(u)) else {
            continue;
        };
        let st = r.get("subtype").cloned().unwrap_or(Value::Null);
        if !js::truthy(&st) {
            continue;
        }
        m["subtype"] = st.clone();
        if st != "compact_boundary" {
            continue;
        }
        let meta = r.get("compactMetadata").cloned().unwrap_or(json!({}));
        let mut info = Map::new();
        if meta.get("trigger").is_some_and(Value::is_string) {
            info.insert("trigger".into(), meta["trigger"].clone());
        }
        for k in ["preTokens", "postTokens", "durationMs"] {
            if meta.get(k).is_some_and(Value::is_number) {
                info.insert(k.into(), meta[k].clone());
            }
        }
        m["compactBoundary"] = Value::Object(info);
    }
    Ok(list)
}

/// `chaos` transcripts with root boundaries given `logicalParentUuid`s
/// (some written, some not), duplicated, and the odd `null` line.
fn with_logical_parents(seed: u64) -> Vec<u8> {
    let mut rng = synth::Rng::new(seed ^ 0x9e37_79b9);
    let src = synth::chaos(seed);
    let mut out = Vec::with_capacity(src.len() + 256);
    for line in src.split(|&b| b == b'\n') {
        let text = String::from_utf8_lossy(line);
        if text.contains("compact_boundary") && line.first() == Some(&b'{') && rng.chance(0.6) {
            let target = format!("u{}", rng.below(12));
            out.extend_from_slice(format!("{{\"logicalParentUuid\":\"{target}\",").as_bytes());
            out.extend_from_slice(&line[1..]);
        } else {
            out.extend_from_slice(line);
        }
        out.push(b'\n');
        if rng.chance(0.004) {
            out.extend_from_slice(b"null\n");
        }
        if rng.chance(0.01) {
            out.extend_from_slice(line);
            out.push(b'\n');
        }
    }
    out
}

#[test]
fn random_transcripts_match_the_value_port() {
    let (mut relinked, mut errors) = (0, 0);
    for seed in 0..4000u64 {
        let src = match seed {
            0..2500 => with_logical_parents(seed),
            _ => synth::chain_ends(seed),
        };
        for include_system in [true, false] {
            let want = reference(&src, include_system).map(|v| js::stringify(&Value::Array(v)));
            let got = messages_of(&src, include_system).map(|v| js::stringify(&Value::Array(v)));
            assert_eq!(
                got,
                want,
                "seed {seed} include_system={include_system}\n--- transcript ---\n{}",
                String::from_utf8_lossy(&src)
            );
            if want.is_err() {
                errors += 1;
            }
        }
        let (lines, _) = read_lines(&src);
        if relinks(&lines).is_ok_and(|r| r.values().any(Option::is_some)) {
            relinked += 1;
        }
    }
    // The generator does reach both paths.
    assert!(relinked > 200, "{relinked}");
    assert!(errors > 10, "{errors}");
}

#[test]
fn a_realistic_compacted_transcript_matches_the_value_port() {
    for (seed, segments) in [(1u64, 1usize), (2, 3), (3, 6)] {
        let shape = synth::Shape::new(seed, 400_000, segments);
        let mut src = Vec::new();
        synth::realistic(&shape, &mut src).unwrap();
        for include_system in [true, false] {
            let want = js::stringify(&Value::Array(reference(&src, include_system).unwrap()));
            let got = js::stringify(&Value::Array(messages_of(&src, include_system).unwrap()));
            assert_eq!(got, want, "seed {seed}");
        }
        // Every segment's turns are there, not just the last one's.
        let full = messages_of(&src, false).unwrap().len();
        let plain = transcript::session_messages(&String::from_utf8_lossy(&src), false).len();
        if segments > 1 {
            assert!(full > plain, "seed {seed}: {full} vs {plain}");
        }
    }
}

#[test]
fn a_big_transcript_is_read_in_runs_the_same_way() {
    let shape = synth::Shape::new(9, PARALLEL_BYTES + (PARALLEL_BYTES >> 2), 3);
    let mut src = Vec::new();
    synth::realistic(&shape, &mut src).unwrap();
    // Odd lines across the cuts: broken, blank, `\r\n`, `null`-free.
    let step = src.len() / 7;
    for k in (1..7).rev() {
        let at = k * step;
        let at = at + src[at..].iter().position(|&b| b == b'\n').unwrap() + 1;
        src.splice(at..at, b"not json\n\r\n\n  \n5\r\n".iter().copied());
    }
    assert!(src.len() >= PARALLEL_BYTES);
    let (one, refused_one) = read_range(&src, 0, src.len());
    let (many, refused_many) = read_lines(&src);
    assert_eq!(refused_many, refused_one);
    assert_eq!(
        many.iter().map(|l| (l.start, l.end)).collect::<Vec<_>>(),
        one.iter().map(|l| (l.start, l.end)).collect::<Vec<_>>()
    );
    let want = js::stringify(&Value::Array(reference(&src, true).unwrap()));
    assert_eq!(
        js::stringify(&Value::Array(messages_of(&src, true).unwrap())),
        want
    );
}

/// GF152: a boundary only V8 can read (half an emoji, deep nesting, a number
/// past `f64`) is re-linked like any other, so the history above it stays.
#[test]
fn an_odd_boundary_is_relinked() {
    let deep = format!("{}1{}", "[".repeat(200), "]".repeat(200));
    for odd in [r#""\ud83d""#, "1e400", deep.as_str()] {
        let text = [
            r#"{"type":"user","uuid":"a","parentUuid":null,"message":{"role":"user","content":"1"}}"#.to_owned(),
            r#"{"type":"assistant","uuid":"b","parentUuid":"a","message":{"id":"m","role":"assistant","content":[]}}"#.to_owned(),
            format!(r#"{{"type":"system","subtype":"compact_boundary","uuid":"c","parentUuid":null,"logicalParentUuid":"b","compactMetadata":{{"trigger":"auto"}},"odd":{odd}}}"#),
            r#"{"type":"user","uuid":"d","parentUuid":"c","message":{"role":"user","content":"2"}}"#.to_owned(),
        ]
        .join("\n");
        let got = messages_from_text(&text, true).unwrap();
        let ids: Vec<&str> = got.iter().map(|m| m["uuid"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a", "b", "c", "d"], "{odd:.20}");
    }
}
