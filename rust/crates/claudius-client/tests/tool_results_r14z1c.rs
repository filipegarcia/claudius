//! Main's 2026-12-20 `useSession` changes to tool results and replayed records
//! (R14z1c):
//!
//! 1. WebFetch `fetchStatus` (`2aa2f324`, CC 2.1.332);
//! 2. Search tools' `found` count (`lib/shared/search-found.ts`, `9c2ce2ee` /
//!    `db00c17a`, CC 2.1.336);
//! 3. `coerceToolInput` and `objectTodoItems` (`97770ac7` / `db00c17a`,
//!    CC 2.1.334 / 2.1.336);
//! 4. `stripPastedContentTags` on replayed and history prompts
//!    (`lib/shared/large-paste.ts`, `e4301aab` / `9936fbfb`, CC 2.1.334);
//! 5. Subagent trail dropping synthetic `<task-notification>` wake-ups
//!    (`a8a96918`, CC 2.1.327);
//! 6. `isBackgroundedToolUse(block, result.text)` for the forked-skill
//!    background ack (`lib/client/task-status.ts`, `1008c911` + `70d23009`,
//!    CC 2.1.337);
//! 7. `tool_progress` `description` (`7576eb38`, SDK 0.3.333).

use claudius_client::blocks::{
    blocks_from_sdk_content, coerce_todos, extract_tool_result, extract_user_content,
    tool_progress_info_from_sdk_message,
};
use claudius_client::messages::{build_subagent_messages, synthesize_older};
use claudius_client::shared::{
    SEARCH_FOUND_MAX_FILES, WebFetchOutcomeKind, coerce_tool_input, object_todo_items,
    read_search_found, search_found_label, strip_pasted_content_tags, web_fetch_outcome,
};
use claudius_client::state::ChatState;
use claudius_client::task_status::{
    TaskInfo, is_backgrounded_tool_use, is_skill_background_ack, seed_task_status,
};
use claudius_client::{
    DisplayBlock, FixedEnv, SearchFound, ToolResult, WebFetchStatus, record_set,
};
use serde_json::{Value, json};

const NOW: f64 = 1_763_300_000_000.0;

fn bound() -> (ChatState, FixedEnv) {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("sess-1".into());
    (s, FixedEnv::new(NOW))
}

fn feed(s: &mut ChatState, env: &mut FixedEnv, ev: Value) {
    s.on_message(&ev.to_string(), env);
}

fn sdk(message: Value) -> Value {
    json!({ "type": "sdk", "message": message })
}

// ------------------------------------------------ 1. WebFetch fetchStatus

#[test]
fn webfetch_fetch_status_extracts_and_flows_through_live_and_history() {
    let content = json!([{
        "type": "tool_result",
        "tool_use_id": "wf-1",
        "content": "The server returned HTTP 404 Not Found.",
    }]);
    let tur = json!({ "code": 404, "codeText": "Not Found" });
    let info = extract_tool_result(Some(&content), Some(&tur), None)
        .unwrap()
        .unwrap();
    assert_eq!(
        info.fetch_status,
        Some(WebFetchStatus {
            code: 404.0,
            code_text: "Not Found".into(),
        })
    );

    // Wrong types or missing fields yield None.
    let bad = json!({ "code": "404", "codeText": "Not Found" });
    let info_bad = extract_tool_result(Some(&content), Some(&bad), None)
        .unwrap()
        .unwrap();
    assert_eq!(info_bad.fetch_status, None);

    // Live ChatState attaches fetchStatus to the tool_use block's result.
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "assistant",
            "uuid": "a1",
            "message": {
                "id": "m1",
                "content": [{ "type": "tool_use", "id": "wf-1", "name": "WebFetch", "input": { "url": "https://example.com" } }]
            }
        })),
    );
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "u1",
            "tool_use_result": { "code": 301, "codeText": "Moved Permanently" },
            "message": {
                "content": [{ "type": "tool_result", "tool_use_id": "wf-1", "content": "REDIRECT DETECTED:\n  Status: 301 Moved Permanently" }]
            }
        })),
    );
    let DisplayBlock::ToolUse {
        result: Some(res), ..
    } = &s.messages[0].blocks[0]
    else {
        panic!("expected tool_use result");
    };
    assert_eq!(
        res.fetch_status,
        Some(WebFetchStatus {
            code: 301.0,
            code_text: "Moved Permanently".into(),
        })
    );

    // History replay (synthesize_older) carries fetchStatus too.
    let raw = vec![
        json!({
            "type": "assistant",
            "uuid": "a1",
            "message": {
                "id": "m1",
                "content": [{ "type": "tool_use", "id": "wf-1", "name": "WebFetch", "input": {} }]
            }
        }),
        json!({
            "type": "user",
            "uuid": "u1",
            "tool_use_result": { "code": 0, "codeText": "Not Fetched" },
            "message": {
                "content": [{ "type": "tool_result", "tool_use_id": "wf-1", "content": "Not fetched: blocked" }]
            }
        }),
    ];
    let hist = synthesize_older(&raw, &mut FixedEnv::new(NOW)).unwrap();
    let DisplayBlock::ToolUse {
        result: Some(hres), ..
    } = &hist[0].blocks[0]
    else {
        panic!("expected history tool_use result");
    };
    assert_eq!(
        hres.fetch_status,
        Some(WebFetchStatus {
            code: 0.0,
            code_text: "Not Fetched".into(),
        })
    );
}

#[test]
fn web_fetch_outcome_handles_structured_and_text_fallbacks() {
    let ok = WebFetchStatus {
        code: 200.0,
        code_text: "OK".into(),
    };
    assert_eq!(web_fetch_outcome(Some(&ok), "page body"), None);

    let redir = WebFetchStatus {
        code: 301.0,
        code_text: "Moved Permanently".into(),
    };
    let out = web_fetch_outcome(Some(&redir), "").unwrap();
    assert_eq!(out.kind, WebFetchOutcomeKind::Redirect);
    assert_eq!(
        out.label,
        "Redirect not followed \u{00b7} 301 Moved Permanently"
    );

    let err = WebFetchStatus {
        code: 404.0,
        code_text: "Not Found".into(),
    };
    let out = web_fetch_outcome(Some(&err), "").unwrap();
    assert_eq!(out.kind, WebFetchOutcomeKind::HttpError);
    assert_eq!(out.label, "HTTP 404 Not Found");

    let nf = WebFetchStatus {
        code: 0.0,
        code_text: "Not Fetched".into(),
    };
    let out = web_fetch_outcome(Some(&nf), "").unwrap();
    assert_eq!(out.kind, WebFetchOutcomeKind::NotFetched);
    assert_eq!(out.label, "Not fetched");

    // Replayed transcript (no structured status) falls back to engine openings.
    assert_eq!(
        web_fetch_outcome(None, "REDIRECT DETECTED: host\n    Status: 302 Found\n")
            .unwrap()
            .label,
        "Redirect not followed \u{00b7} 302 Found"
    );
    assert_eq!(
        web_fetch_outcome(None, "The server returned HTTP 503 Service Unavailable.\n")
            .unwrap()
            .label,
        "HTTP 503 Service Unavailable"
    );
    assert_eq!(
        web_fetch_outcome(None, "Not fetched: https://x.test failed")
            .unwrap()
            .label,
        "Not fetched"
    );
    assert_eq!(web_fetch_outcome(None, "Normal fetched summary"), None);
}

// ------------------------------------------------ 2. Search tools' found

#[test]
fn read_search_found_and_labels_match_ts() {
    assert_eq!(read_search_found(None), None);
    assert_eq!(read_search_found(Some(&json!({ "numFiles": 2 }))), None);
    assert_eq!(
        read_search_found(Some(&json!({ "numFiles": -1, "filenames": [] }))),
        None
    );

    // Caps filenames at SEARCH_FOUND_MAX_FILES (500) and drops empty/non-strings.
    let mut big_files: Vec<Value> = vec![json!(""), json!(42)];
    for i in 0..(SEARCH_FOUND_MAX_FILES + 25) {
        big_files.push(json!(format!("f{i}.rs")));
    }
    let found = read_search_found(Some(&json!({
        "filenames": big_files,
        "numFiles": 525,
        "mode": "content",
        "numLines": 40,
        "totalLines": 120,
        "truncated": true,
        "countIsComplete": false,
        "timedOut": true,
    })))
    .unwrap();
    assert_eq!(found.filenames.len(), SEARCH_FOUND_MAX_FILES);
    assert_eq!(found.filenames[0], "f0.rs");
    assert_eq!(found.mode.as_deref(), Some("content"));
    assert_eq!(found.num_lines, Some(40.0));
    assert_eq!(found.total_lines, Some(120.0));
    assert_eq!(found.truncated, Some(true));
    assert_eq!(found.count_is_complete, Some(false));
    assert_eq!(found.timed_out, Some(true));

    // Labels for Glob.
    let mk = |num_files: f64| SearchFound {
        filenames: vec![],
        num_files,
        mode: None,
        num_lines: None,
        total_lines: None,
        num_matches: None,
        total_files: None,
        total_matches: None,
        truncated: None,
        count_is_complete: None,
        timed_out: None,
        stopped_by_message: None,
    };
    assert_eq!(
        search_found_label("Glob", &mk(0.0)).as_deref(),
        Some("No files found")
    );
    assert_eq!(
        search_found_label("Glob", &mk(1.0)).as_deref(),
        Some("1 file")
    );
    assert_eq!(
        search_found_label(
            "Glob",
            &SearchFound {
                total_matches: Some(250.0),
                count_is_complete: Some(false),
                ..mk(100.0)
            }
        )
        .as_deref(),
        Some("100 of 250+ files")
    );
    assert_eq!(
        search_found_label(
            "Glob",
            &SearchFound {
                truncated: Some(true),
                ..mk(1.0)
            }
        )
        .as_deref(),
        Some("1+ files")
    );

    // Labels for Grep modes.
    assert_eq!(
        search_found_label(
            "Grep",
            &SearchFound {
                mode: Some("content".into()),
                num_lines: Some(10.0),
                total_lines: Some(80.0),
                ..mk(2.0)
            }
        )
        .as_deref(),
        Some("10 of 80 lines")
    );
    assert_eq!(
        search_found_label(
            "Grep",
            &SearchFound {
                mode: Some("count".into()),
                num_matches: Some(15.0),
                ..mk(3.0)
            }
        )
        .as_deref(),
        Some("15 matches in 3 files")
    );
    assert_eq!(
        search_found_label(
            "Grep",
            &SearchFound {
                total_files: Some(312.0),
                ..mk(40.0)
            }
        )
        .as_deref(),
        Some("40 of 312 files")
    );
    assert_eq!(search_found_label("Read", &mk(1.0)), None);
}

#[test]
fn search_found_flows_on_success_and_is_omitted_on_error() {
    let tur = json!({
        "filenames": ["src/a.rs", "src/b.rs"],
        "numFiles": 2,
        "mode": "files_with_matches",
    });
    let ok_content = json!([{
        "type": "tool_result",
        "tool_use_id": "g-1",
        "content": "src/a.rs\nsrc/b.rs",
    }]);
    let ok_info = extract_tool_result(Some(&ok_content), Some(&tur), None)
        .unwrap()
        .unwrap();
    assert_eq!(ok_info.found.as_ref().unwrap().num_files, 2.0);
    assert_eq!(
        ok_info.found.as_ref().unwrap().filenames,
        vec!["src/a.rs", "src/b.rs"]
    );

    // `is_error: true` drops `found`.
    let err_content = json!([{
        "type": "tool_result",
        "tool_use_id": "g-1",
        "content": "bad regex",
        "is_error": true,
    }]);
    let err_info = extract_tool_result(Some(&err_content), Some(&tur), None)
        .unwrap()
        .unwrap();
    assert_eq!(err_info.found, None);

    // Live ChatState attaches `found` onto the tool_use result.
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "assistant",
            "uuid": "a1",
            "message": {
                "id": "m1",
                "content": [{ "type": "tool_use", "id": "g-1", "name": "Grep", "input": { "pattern": "foo" } }]
            }
        })),
    );
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "u1",
            "tool_use_result": tur,
            "message": { "content": ok_content }
        })),
    );
    let DisplayBlock::ToolUse {
        result: Some(res), ..
    } = &s.messages[0].blocks[0]
    else {
        panic!("expected tool_use result");
    };
    assert_eq!(res.found.as_ref().unwrap().num_files, 2.0);
}

// -------------------------------- 3. coerceToolInput & objectTodoItems

#[test]
fn coerce_tool_input_wraps_non_objects_across_all_paths() {
    assert_eq!(coerce_tool_input(None), json!({}));
    assert_eq!(coerce_tool_input(Some(&Value::Null)), json!({}));
    assert_eq!(coerce_tool_input(Some(&json!({"a": 1}))), json!({"a": 1}));
    assert_eq!(
        coerce_tool_input(Some(&json!("raw string"))),
        json!({"input": "raw string"})
    );
    assert_eq!(
        coerce_tool_input(Some(&json!([1, 2]))),
        json!({"input": [1, 2]})
    );
    assert_eq!(coerce_tool_input(Some(&json!(42))), json!({"input": 42}));

    // blocks_from_sdk_content
    let blocks = blocks_from_sdk_content(
        Some(&json!([{ "type": "tool_use", "id": "t1", "name": "Bash", "input": "ls -la" }])),
        &mut FixedEnv::new(NOW),
    )
    .unwrap();
    let DisplayBlock::ToolUse { input, .. } = &blocks[0] else {
        panic!("expected tool_use");
    };
    assert_eq!(input, &json!({ "input": "ls -la" }));

    // Live fast assistant path
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "assistant",
            "uuid": "a1",
            "message": {
                "id": "m1",
                "content": [{ "type": "tool_use", "id": "t1", "name": "Bash", "input": "pwd" }]
            }
        })),
    );
    let DisplayBlock::ToolUse { input, .. } = &s.messages[0].blocks[0] else {
        panic!("expected tool_use");
    };
    assert_eq!(input, &json!({ "input": "pwd" }));

    // Streaming stream_event partialJson parsing
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "stream_event",
            "uuid": "se0",
            "event": { "type": "message_start", "message": { "id": "m_stream" } }
        })),
    );
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "stream_event",
            "uuid": "se1",
            "event": {
                "type": "content_block_start",
                "index": 0,
                "content_block": { "type": "tool_use", "id": "ts1", "name": "Bash" }
            }
        })),
    );
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "stream_event",
            "uuid": "se2",
            "event": {
                "type": "content_block_delta",
                "index": 0,
                "delta": { "type": "input_json_delta", "partial_json": "\"just a string\"" }
            }
        })),
    );
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "stream_event",
            "uuid": "se3",
            "event": { "type": "content_block_stop", "index": 0 }
        })),
    );
    let DisplayBlock::ToolUse { input, .. } = &s.messages[0].blocks[0] else {
        panic!("expected streamed tool_use");
    };
    assert_eq!(input, &json!({ "input": "just a string" }));
}

#[test]
fn object_todo_items_drops_malformed_entries_in_coerce_and_live_todowrite() {
    let raw = vec![
        Value::Null,
        json!("bad string"),
        json!(123),
        json!(["nested"]),
        json!({ "content": "Keep me", "status": "in_progress" }),
        json!(false),
        json!({ "id": "custom", "subject": "Also keep" }),
    ];
    assert_eq!(object_todo_items(&raw).len(), 2);
    let todos = coerce_todos(&raw);
    assert_eq!(todos.len(), 2);
    assert_eq!(todos[0].id, "t0");
    assert_eq!(todos[0].content, "Keep me");
    assert_eq!(todos[1].id, "custom");
    assert_eq!(todos[1].content, "Also keep");

    // Live TodoWrite through ChatState
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "assistant",
            "uuid": "a1",
            "message": {
                "id": "m1",
                "content": [{
                    "type": "tool_use",
                    "id": "td1",
                    "name": "TodoWrite",
                    "input": { "todos": raw }
                }]
            }
        })),
    );
    assert_eq!(s.latest_todos.len(), 2);
    assert_eq!(s.latest_todos[0].id, "t0");
    assert_eq!(s.latest_todos[1].id, "custom");
}

// -------------------------------- 4. stripPastedContentTags on prompts

#[test]
fn strip_pasted_content_tags_handles_inline_multiline_empty_and_non_ascii_bad_id() {
    let inline = "Check <pasted_content id=\"1a2b\">\nfoo\n</pasted_content id=\"1a2b\"> please";
    assert_eq!(strip_pasted_content_tags(inline), "Check foo please");

    let multi = "Look:\n\n<pasted_content id=\"abcd\">\nline1\nline2\n</pasted_content id=\"abcd\">\n\nfix it";
    assert_eq!(
        strip_pasted_content_tags(multi),
        "Look:\nline1\nline2\nfix it"
    );

    // Empty body must not panic.
    let empty = "before <pasted_content id=\"00ff\">\n</pasted_content id=\"00ff\"> after";
    assert_eq!(strip_pasted_content_tags(empty), "before  after");

    // Malformed id containing multi-byte UTF-8 before a valid block must not abort scanning.
    let non_ascii = "<pasted_content id=\"aéé\"><pasted_content id=\"1a2b\">\nok\n</pasted_content id=\"1a2b\">";
    assert_eq!(
        strip_pasted_content_tags(non_ascii),
        "<pasted_content id=\"aéé\">\nok"
    );
}

#[test]
fn pasted_content_tags_unwrapped_on_live_history_and_cli_trailing() {
    let wrapped = "Fix <pasted_content id=\"1a2b\">\nbug\n</pasted_content id=\"1a2b\"> now";

    // extract_user_content (string & array)
    let u_str = extract_user_content(Some(&json!(wrapped)));
    assert_eq!(u_str.text, "Fix bug now");
    let u_arr = extract_user_content(Some(&json!([
        { "type": "text", "text": wrapped },
        { "type": "text", "text": "!" }
    ])));
    assert_eq!(u_arr.text, "Fix bug now!");

    // Live ChatState (fast path, both string and block array)
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "u1",
            "message": { "content": wrapped }
        })),
    );
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "u2",
            "message": { "content": [{ "type": "text", "text": wrapped }] }
        })),
    );
    assert_eq!(
        s.messages[0].blocks,
        vec![DisplayBlock::text("Fix bug now")]
    );
    assert_eq!(
        s.messages[1].blocks,
        vec![DisplayBlock::text("Fix bug now")]
    );

    // Trailing bubble after a CLI wrapper unwraps paste tags too (9936fbfb).
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "u3",
            "message": {
                "content": format!("<command-name>/review</command-name>\n{wrapped}")
            }
        })),
    );
    assert_eq!(s.messages[2].uuid, "u3:trailing");
    assert_eq!(
        s.messages[2].blocks,
        vec![DisplayBlock::text("Fix bug now")]
    );

    // History replay (synthesize_older) unwraps paste tags too.
    let hist = synthesize_older(
        &[json!({
            "type": "user",
            "uuid": "h1",
            "message": { "content": wrapped }
        })],
        &mut FixedEnv::new(NOW),
    )
    .unwrap();
    assert_eq!(hist[0].blocks, vec![DisplayBlock::text("Fix bug now")]);
}

// --------------------- 5. Subagent trail drops <task-notification> wake-ups

#[test]
fn subagent_trail_drops_synthetic_task_notification_wakeups() {
    let notif = "<task-notification>\n<task-id>bg-1</task-id>\n<status>completed</status>\n</task-notification>";

    // Snapshot trail builder (build_subagent_messages)
    let built = build_subagent_messages(
        &[
            json!({
                "at": 1000,
                "message": { "type": "user", "uuid": "su1", "message": { "content": "Investigate bug" } }
            }),
            json!({
                "at": 2000,
                "message": { "type": "user", "uuid": "su2", "message": { "content": notif } }
            }),
            json!({
                "at": 3000,
                "message": { "type": "user", "uuid": "su3", "message": { "content": [{ "type": "text", "text": notif }] } }
            }),
        ],
        "parent-1",
        &mut FixedEnv::new(NOW),
    )
    .unwrap();
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].uuid, "su1");

    // Live subagent trail (both fast path and slow path)
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "su1",
            "parent_tool_use_id": "parent-1",
            "message": { "content": "Investigate bug" }
        })),
    );
    // Fast path string
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "su2",
            "parent_tool_use_id": "parent-1",
            "message": { "content": notif }
        })),
    );
    // Slow path (origin: {} forces fallback to on_user -> on_subagent_prompt)
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "su3",
            "parent_tool_use_id": "parent-1",
            "origin": {},
            "message": { "content": [{ "type": "text", "text": notif }] }
        })),
    );
    let trail = &s.subagent_messages["parent-1"];
    assert_eq!(trail.len(), 1);
    assert_eq!(trail[0].uuid, "su1");
}

// ----------------------- 6. Forked-skill background ack (isBackgroundedToolUse)

#[test]
fn forked_skill_background_ack_keeps_task_running() {
    let ack = r#"Skill "deploy" launched (forked execution, running in the background)."#;
    let ack_prefixed = r#"Used 2 tools. Skill "deploy" launched (forked execution, running in the background). Output follows."#;
    let completed = r#"Skill "deploy" completed (forked execution). Result: Skill "deploy" launched (forked execution, running in the background)."#;

    assert!(is_skill_background_ack(Some(ack)));
    assert!(is_skill_background_ack(Some(ack_prefixed)));
    assert!(!is_skill_background_ack(Some(completed)));
    assert!(!is_skill_background_ack(Some(&format!("line1\n{ack}"))));
    assert!(!is_skill_background_ack(None));
    assert!(!is_skill_background_ack(Some("")));

    let skill_block = DisplayBlock::ToolUse {
        id: "sk-1".into(),
        name: "Skill".into(),
        input: json!({ "skill": "deploy" }),
        result: None,
        started_at: None,
    };
    assert!(is_backgrounded_tool_use(Some(&skill_block), Some(ack)).unwrap());
    assert!(!is_backgrounded_tool_use(Some(&skill_block), Some(completed)).unwrap());
    // Nested subagent Skill (block not in main transcript): ack stands alone (70d23009).
    assert!(is_backgrounded_tool_use(None, Some(ack)).unwrap());
    assert!(!is_backgrounded_tool_use(None, Some("ordinary result")).unwrap());

    // seed_task_status reads block.result.content when result arrives before task_started.
    let skill_with_ack = DisplayBlock::ToolUse {
        id: "sk-1".into(),
        name: "Skill".into(),
        input: json!({ "skill": "deploy" }),
        result: Some(ToolResult {
            content: ack.into(),
            ..Default::default()
        }),
        started_at: None,
    };
    assert_eq!(seed_task_status(Some(&skill_with_ack)).unwrap(), "running");

    // Live ChatState: both main-transcript Skill and nested-subagent Skill stay running on ack.
    let (mut s, mut env) = bound();
    let mut t1 = TaskInfo::new("task-sk1", "deploy", "running");
    t1.tool_use_id = Some("sk-1".into());
    record_set(&mut s.tasks, "task-sk1", t1);
    let mut t2 = TaskInfo::new("task-sk2", "nested deploy", "running");
    t2.tool_use_id = Some("sk-nested".into());
    record_set(&mut s.tasks, "task-sk2", t2);

    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "assistant",
            "uuid": "a1",
            "message": {
                "id": "m1",
                "content": [{ "type": "tool_use", "id": "sk-1", "name": "Skill", "input": { "skill": "deploy" } }]
            }
        })),
    );
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "u1",
            "message": { "content": [{ "type": "tool_result", "tool_use_id": "sk-1", "content": ack }] }
        })),
    );
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "user",
            "uuid": "u2",
            "message": { "content": [{ "type": "tool_result", "tool_use_id": "sk-nested", "content": ack_prefixed }] }
        })),
    );
    assert_eq!(s.tasks["task-sk1"].status, "running");
    assert_eq!(s.tasks["task-sk2"].status, "running");
}

// ----------------------------------------- 7. tool_progress description

#[test]
fn tool_progress_carries_non_empty_description() {
    let tp = tool_progress_info_from_sdk_message(&json!({
        "tool_use_id": "b1",
        "tool_name": "Bash",
        "elapsed_time_seconds": 3,
        "parent_tool_use_id": null,
        "description": "Run test suite",
    }))
    .unwrap();
    assert_eq!(tp.description.as_deref(), Some("Run test suite"));

    // Empty or non-string description is dropped.
    let tp_empty = tool_progress_info_from_sdk_message(&json!({
        "tool_use_id": "b2",
        "tool_name": "Bash",
        "elapsed_time_seconds": 1,
        "parent_tool_use_id": null,
        "description": "",
    }))
    .unwrap();
    assert_eq!(tp_empty.description, None);

    let tp_num = tool_progress_info_from_sdk_message(&json!({
        "tool_use_id": "b3",
        "tool_name": "Bash",
        "elapsed_time_seconds": 1,
        "parent_tool_use_id": null,
        "description": 123,
    }))
    .unwrap();
    assert_eq!(tp_num.description, None);

    // Live ChatState stores description on tool_progress.
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        sdk(json!({
            "type": "tool_progress",
            "tool_use_id": "b1",
            "tool_name": "Bash",
            "elapsed_time_seconds": 5,
            "parent_tool_use_id": null,
            "description": "Build release binary",
        })),
    );
    assert_eq!(
        s.tool_progress["b1"].description.as_deref(),
        Some("Build release binary")
    );
}
