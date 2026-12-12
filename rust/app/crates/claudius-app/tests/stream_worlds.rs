//! The stream worlds' own tests (U21d): `support/streams.rs`
//! (`script_from_events`: a spec's events in, a fake-CLI script out) and
//! `support/canned.rs` (`CannedTransport` and `mock_chat_backend`, the port
//! of `tests/e2e/helpers/mock-chat.ts`: the session POST, `/stream`, the
//! side endpoints). No engine and no window: the flows that use them are
//! `flow_chat_smoke.rs`.

#[path = "support/canned.rs"]
mod canned;
#[path = "support/streams.rs"]
mod streams;

use std::sync::Arc;

use async_trait::async_trait;
use canned::{
    CannedTransport, Reply, Seen, assistant_text, glob_matches, init_event, mock_chat_backend,
    sse_body, user_text,
};
use claudius_transport::{Request, Response, StreamResponse, Transport, TransportError};
use futures::executor::block_on;
use serde_json::{Value, json};
use streams::script_from_events;

// ---- script_from_events ----------------------------------------------------

/// A stream as the specs write one: the engine's events around the CLI's.
fn retry_stream() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": "sid-1"}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-init-0", "model": "claude-sonnet-4-6"}}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        json!({"type": "turn_status", "status": "running"}),
        json!({"type": "sdk", "at": 1_774_000_000_000_u64, "message": {
            "type": "assistant", "uuid": "a1", "parent_tool_use_id": null,
            "message": {"content": [{"type": "text", "text": "Let me check"}]},
        }}),
        json!({"type": "sdk", "message": {
            "type": "system", "subtype": "api_retry", "uuid": "retry-1", "attempt": 1,
            "max_retries": 5, "error": "server_error", "error_status": 500,
        }}),
    ]
}

#[test]
fn a_stream_with_no_user_message_is_an_init_and_one_lead_turn_left_open() {
    let s = script_from_events(&retry_stream());
    // The engine's events are gone, the init lost its type and subtype, the
    // messages are steps as written (no envelope, so no `at`), and the turn
    // has no `match` and no result of its own.
    assert_eq!(
        s.script,
        json!({
            "init": {"uuid": "sys-init-0", "model": "claude-sonnet-4-6"},
            "turns": [{
                "steps": [
                    {
                        "type": "assistant", "uuid": "a1", "parent_tool_use_id": null,
                        "message": {"content": [{"type": "text", "text": "Let me check"}]},
                    },
                    {
                        "type": "system", "subtype": "api_retry", "uuid": "retry-1", "attempt": 1,
                        "max_retries": 5, "error": "server_error", "error_status": 500,
                    },
                ],
                "result": false,
            }],
        })
    );
    assert_eq!(s.prompts, [None]);
    assert!(s.script["turns"][0].get("match").is_none());
}

#[test]
fn a_typed_user_message_starts_a_turn_that_matches_its_text() {
    let events = [
        init_event("i1"),
        user_text("u1", "List the files."),
        assistant_text("a1", "Here they are."),
        json!({"type": "sdk", "message": {"type": "result", "uuid": "r1", "subtype": "success"}}),
        // A string body is a typed prompt too.
        json!({"type": "sdk", "message": {"type": "user", "uuid": "u2", "message": {"role": "user", "content": "And again"}}}),
        assistant_text("a2", "Again."),
    ];
    let s = script_from_events(&events);
    assert_eq!(
        s.prompts,
        [
            Some("List the files.".to_owned()),
            Some("And again".to_owned())
        ]
    );
    assert_eq!(
        s.script,
        json!({
            "init": {"uuid": "i1", "model": "claude-sonnet-4-6"},
            "turns": [
                {
                    "match": "List the files.",
                    "steps": [
                        {"type": "assistant", "uuid": "a1", "message": {"id": "msg_a1", "role": "assistant", "content": [{"type": "text", "text": "Here they are."}]}},
                        {"type": "result", "uuid": "r1", "subtype": "success"},
                    ],
                    "result": false,
                },
                {
                    "match": "And again",
                    "steps": [
                        {"type": "assistant", "uuid": "a2", "message": {"id": "msg_a2", "role": "assistant", "content": [{"type": "text", "text": "Again."}]}},
                    ],
                    "result": false,
                },
            ],
        })
    );
}

#[test]
fn messages_before_the_first_prompt_make_a_lead_turn() {
    let events = [
        assistant_text("a0", "Earlier."),
        user_text("u1", "Next"),
        assistant_text("a1", "Later."),
    ];
    let s = script_from_events(&events);
    assert_eq!(s.prompts, [None, Some("Next".to_owned())]);
    assert!(
        s.script.get("init").is_none(),
        "no init streamed, none scripted"
    );
    let turns = s.script["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 2);
    assert!(turns[0].get("match").is_none());
    assert_eq!(turns[0]["steps"][0]["uuid"], "a0");
    assert_eq!(turns[1]["match"], "Next");
    assert_eq!(turns[1]["steps"][0]["uuid"], "a1");
}

#[test]
fn a_prompt_s_text_blocks_join_and_its_images_are_left_out() {
    let events = [
        json!({"type": "sdk", "message": {"type": "user", "uuid": "u1", "message": {"role": "user", "content": [
            {"type": "text", "text": "Look at this"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
            {"type": "text", "text": "and this"},
        ]}}}),
    ];
    let s = script_from_events(&events);
    assert_eq!(s.prompts, [Some("Look at this\nand this".to_owned())]);
    assert_eq!(
        s.script,
        json!({"turns": [{"match": "Look at this\nand this", "steps": [], "result": false}]})
    );
}

#[test]
fn the_cli_s_own_user_messages_are_steps_not_prompts() {
    let tool_result = json!({"type": "user", "uuid": "t1", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": "toolu_1", "content": "ok"},
    ]}});
    let synthetic = json!({"type": "user", "uuid": "s1", "isSynthetic": true, "message": {"role": "user", "content": "made up"}});
    let subagent = json!({"type": "user", "uuid": "g1", "parent_tool_use_id": "toolu_2", "message": {"role": "user", "content": "to the agent"}});
    let images_only = json!({"type": "user", "uuid": "p1", "message": {"role": "user", "content": [
        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
    ]}});
    let no_body = json!({"type": "user", "uuid": "n1"});
    // A text block must have its text.
    let bad_text = json!({"type": "user", "uuid": "b1", "message": {"role": "user", "content": [
        {"type": "text", "text": "half"},
        {"type": "text"},
    ]}});
    let all = [
        tool_result,
        synthetic,
        subagent,
        images_only,
        no_body,
        bad_text,
    ];
    let events: Vec<Value> = std::iter::once(user_text("u1", "Go"))
        .chain(all.iter().map(|m| json!({"type": "sdk", "message": m})))
        .collect();
    let s = script_from_events(&events);
    assert_eq!(s.prompts, [Some("Go".to_owned())]);
    assert_eq!(s.script["turns"][0]["steps"], json!(all));
}

#[test]
fn a_typed_prompt_may_say_it_is_not_synthetic_and_has_no_parent() {
    // slash-help.spec.ts:40-46 writes both keys out.
    let events = [json!({"type": "sdk", "at": 1, "message": {
        "type": "user", "uuid": "u1", "parent_tool_use_id": null, "isSynthetic": false,
        "message": {"role": "user", "content": [{"type": "text", "text": "List the files."}]},
    }})];
    assert_eq!(
        script_from_events(&events).prompts,
        [Some("List the files.".to_owned())]
    );
}

#[test]
fn only_the_first_init_before_any_turn_is_the_script_s_init() {
    let second =
        json!({"type": "system", "subtype": "init", "uuid": "i2", "model": "claude-opus-4-8"});
    let events = [
        init_event("i1"),
        json!({"type": "sdk", "message": second}),
        user_text("u1", "Go"),
        init_event("i3"),
    ];
    let s = script_from_events(&events);
    assert_eq!(
        s.script["init"],
        json!({"uuid": "i1", "model": "claude-sonnet-4-6"})
    );
    // The later ones are messages of the stream: a lead turn's, the turn's.
    assert_eq!(s.prompts, [None, Some("Go".to_owned())]);
    assert_eq!(s.script["turns"][0]["steps"], json!([second]));
    assert_eq!(s.script["turns"][1]["steps"][0]["uuid"], "i3");
    assert_eq!(s.script["turns"][1]["steps"][0]["subtype"], "init");

    // An init after a turn began is a step, even when it is the first.
    let late = [assistant_text("a0", "Hi"), init_event("i9")];
    let s = script_from_events(&late);
    assert!(s.script.get("init").is_none());
    assert_eq!(s.script["turns"][0]["steps"][1]["uuid"], "i9");
}

#[test]
fn no_events_are_a_script_with_no_turns() {
    let s = script_from_events(&[]);
    assert_eq!(s.script, json!({"turns": []}));
    assert!(s.prompts.is_empty());
    // The engine's events alone, too.
    let s = script_from_events(&[
        json!({"type": "ready", "sessionId": "x"}),
        json!({"type": "replay_done"}),
        json!({"type": "turn_status", "status": "idle"}),
    ]);
    assert_eq!(s.script, json!({"turns": []}));
}

#[test]
#[should_panic(expected = "event 1 is the engine's `notification`")]
fn an_engine_event_the_fake_cli_cannot_make_panics_naming_it() {
    script_from_events(&[
        init_event("i1"),
        json!({"type": "notification", "title": "Done"}),
    ]);
}

#[test]
#[should_panic(expected = "event 0 is the engine's ``")]
fn an_event_with_no_type_panics() {
    script_from_events(&[json!({"message": {"type": "assistant"}})]);
}

#[test]
#[should_panic(expected = "event 2: an sdk event without a message object")]
fn an_sdk_event_without_a_message_panics() {
    script_from_events(&[
        init_event("i1"),
        user_text("u1", "Go"),
        json!({"type": "sdk", "message": "text"}),
    ]);
}

/// Whether `script_from_events` takes a stream whose assistant says `text`.
fn takes(text: &str) -> bool {
    let events = [assistant_text("a1", text)];
    std::panic::catch_unwind(|| script_from_events(&events)).is_ok()
}

#[test]
fn a_string_the_fake_cli_would_rewrite_panics() {
    for s in [
        "in $SESSION_ID here",
        "the $MODEL",
        "$PROMPT",
        "$UUID",
        "$N",
        "$LAST",
        "$LAST:/a/b",
        "$HOOK:PreToolUse",
    ] {
        assert!(!takes(s), "{s:?} would be rewritten");
    }
    // The exact-match ones are left alone inside a longer string.
    for s in [
        "a $UUID b",
        "$N dollars",
        "$LASTING",
        "the $HOOK:x",
        "$5",
        "",
    ] {
        assert!(takes(s), "{s:?} stays as written");
    }
}

#[test]
#[should_panic(expected = "event 1: \"$UUID\" is a fake-CLI placeholder")]
fn a_placeholder_is_found_at_any_depth_and_named_with_its_event() {
    script_from_events(&[
        init_event("i1"),
        json!({"type": "sdk", "message": {"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "t", "name": "Bash", "input": {"args": ["ok", "$UUID"]}},
        ]}}}),
    ]);
}

#[test]
fn the_script_is_written_as_the_fake_cli_reads_it() {
    let s = script_from_events(&retry_stream());
    let back: Value = serde_json::from_str(&s.json()).unwrap();
    assert_eq!(back, s.script);
    // Inline, `FAKE_CLAUDE_SCRIPT` must start with `{`.
    assert!(s.json().starts_with('{'));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    s.write(&path);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), s.json());
}

// ---- CannedTransport --------------------------------------------------------

const SID: &str = "aaaaaaaa-bbbb-cccc-dddd-00000000d21d";

fn fetch(t: &CannedTransport, req: Request) -> Response {
    block_on(t.fetch(req)).unwrap()
}

fn header<'a>(res: &'a Response, name: &str) -> Option<&'a str> {
    res.headers.get(name).and_then(|v| v.to_str().ok())
}

/// The page with `mockChatBackend`'s routes and nothing behind them.
fn mocked(events: Vec<Value>, active: Option<&str>) -> CannedTransport {
    let t = CannedTransport::new(None);
    mock_chat_backend(&t, SID, events, active);
    t
}

#[test]
fn the_session_post_answers_the_id_and_other_methods_fall_through() {
    let t = mocked(vec![], None);
    let res = fetch(&t, Request::post("/api/sessions").json("{}"));
    assert_eq!(res.status, 200);
    assert_eq!(header(&res, "content-type"), Some("application/json"));
    assert_eq!(res.text(), format!(r#"{{"id":"{SID}"}}"#));
    // mock-chat.ts:28: anything but POST is `route.fallback()`; with no
    // fallback the page says what wasn't mocked.
    let res = fetch(&t, Request::get("/api/sessions"));
    assert_eq!(res.status, 404);
    assert_eq!(res.text(), r#"{"error":"not mocked: GET /api/sessions"}"#);
    // The glob is the whole path: a session's own routes aren't the POST's.
    let res = fetch(
        &t,
        Request::post(format!("/api/sessions/{SID}/input")).json("{}"),
    );
    assert_eq!(res.status, 404);
}

#[test]
fn the_stream_replays_the_events_then_a_bare_ready_and_ends() {
    let events = vec![init_event("i1"), assistant_text("a1", "Hello")];
    let t = mocked(events.clone(), None);
    let res = fetch(&t, Request::get(format!("/api/sessions/{SID}/stream")));
    assert_eq!(res.status, 200);
    assert_eq!(header(&res, "content-type"), Some("text/event-stream"));
    assert_eq!(header(&res, "cache-control"), Some("no-cache"));
    assert_eq!(header(&res, "connection"), Some("keep-alive"));
    let ready = format!(r#"{{"type":"ready","sessionId":"{SID}"}}"#);
    let want = format!(
        "data: {}\n\ndata: {}\n\ndata: {ready}\n\n",
        events[0], events[1]
    );
    assert_eq!(res.text(), want);
    // `stream*`: the reconnect's query is the same route, and it replays.
    let again = fetch(
        &t,
        Request::get(format!("/api/sessions/{SID}/stream?lastEventId=7")),
    );
    assert_eq!(again.text(), want);
    // Another session's stream isn't mocked.
    let other = fetch(&t, Request::get("/api/sessions/other/stream"));
    assert_eq!(other.status, 404);
}

#[test]
fn the_side_endpoints_answer_empty() {
    let t = mocked(vec![], None);
    let json_of = |req: Request| {
        let res = fetch(&t, req);
        assert_eq!(res.status, 200);
        assert_eq!(header(&res, "content-type"), Some("application/json"));
        res.text()
    };
    assert_eq!(
        json_of(Request::get("/api/sessions/open-tabs")),
        r#"{"activeId":null,"tabs":[]}"#
    );
    assert_eq!(
        json_of(Request::new("PUT", "/api/sessions/open-tabs").json(r#"{"tabs":[]}"#)),
        "{}"
    );
    assert_eq!(
        json_of(Request::new("delete", "/api/sessions/open-tabs")),
        "{}"
    );
    assert_eq!(
        json_of(Request::get(format!("/api/sessions/{SID}/pending-prompts"))),
        r#"{"asks":[],"permissions":[]}"#
    );
    assert_eq!(
        json_of(Request::get("/api/limits")),
        r#"{"limits":{"sessionUsd":0,"projectDailyUsd":0}}"#
    );
    assert_eq!(
        json_of(Request::get("/api/limits?session=abc")),
        r#"{"limits":{"sessionUsd":0,"projectDailyUsd":0}}"#
    );
    // `opts.activeId` (mock-chat.ts:45).
    let t = mocked(vec![], Some(SID));
    let res = fetch(&t, Request::get("/api/sessions/open-tabs"));
    assert_eq!(res.text(), format!(r#"{{"activeId":"{SID}","tabs":[]}}"#));
}

#[test]
fn the_helper_s_events_are_its_shapes() {
    // `JSON.stringify`'s bytes: the keys in the helper's order.
    assert_eq!(
        init_event("u").to_string(),
        r#"{"type":"sdk","message":{"type":"system","subtype":"init","uuid":"u","model":"claude-sonnet-4-6"}}"#
    );
    assert_eq!(
        user_text("u", "hi").to_string(),
        r#"{"type":"sdk","message":{"type":"user","uuid":"u","message":{"role":"user","content":[{"type":"text","text":"hi"}]}}}"#
    );
    assert_eq!(
        assistant_text("u", "yo").to_string(),
        r#"{"type":"sdk","message":{"type":"assistant","uuid":"u","message":{"id":"msg_u","role":"assistant","content":[{"type":"text","text":"yo"}]}}}"#
    );
    assert_eq!(sse_body(&[]), "");
    assert_eq!(
        sse_body(&[json!({"type": "ready"}), json!({"a": "é\n"})]),
        "data: {\"type\":\"ready\"}\n\ndata: {\"a\":\"é\\n\"}\n\n"
    );
}

#[test]
fn the_newest_route_is_asked_first_and_none_is_fallback() {
    let t = CannedTransport::new(None);
    t.route("**/api/thing", |_| Some(Reply::json(r#"{"from":"first"}"#)));
    t.route("**/api/thing", |r| {
        (r.method == "POST").then(|| Reply::json(r#"{"from":"second"}"#))
    });
    // The second route takes the POST; its `None` hands the GET to the first.
    assert_eq!(
        fetch(&t, Request::post("/api/thing")).text(),
        r#"{"from":"second"}"#
    );
    assert_eq!(
        fetch(&t, Request::get("/api/thing")).text(),
        r#"{"from":"first"}"#
    );
    // A route added later still comes first, for clones too.
    let clone = t.clone();
    clone.route("**/api/thing", |_| {
        Some(Reply {
            status: 503,
            headers: vec![("x-why", "down".into())],
            body: "no".into(),
        })
    });
    let res = fetch(&t, Request::post("/api/thing"));
    assert_eq!(res.status, 503);
    assert!(!res.ok());
    assert_eq!(header(&res, "x-why"), Some("down"));
    assert_eq!(header(&res, "content-type"), None);
    assert_eq!(res.text(), "no");
}

#[test]
fn a_handler_sees_the_request_and_the_log_counts_it() {
    let t = CannedTransport::new(None);
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Seen>::new()));
    let into = seen.clone();
    t.route("**/api/sessions/*/input", move |r| {
        into.lock().unwrap().push(r.clone());
        Some(Reply::json(r#"{"ok":true}"#))
    });
    assert_eq!(t.requests(), []);
    fetch(
        &t,
        Request::new("post", "/api/sessions/s1/input").json(r#"{"text":"hi"}"#),
    );
    fetch(&t, Request::get("/api/sessions/s2/input"));
    fetch(&t, Request::get("/api/other"));
    let first = Seen {
        method: "POST".into(),
        url: "/api/sessions/s1/input".into(),
        body: Some(r#"{"text":"hi"}"#.into()),
    };
    // The handler got the method uppercased, the URL as written, the body.
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert_eq!(seen.lock().unwrap()[0], first);
    // The log has every request, taken or not, in order.
    let log = t.requests();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0], first);
    assert_eq!(log[1].method, "GET");
    assert_eq!(log[1].body, None);
    assert_eq!(log[2].url, "/api/other");
    // A spec's counters.
    assert_eq!(t.count(None, "**/api/sessions/*/input"), 2);
    assert_eq!(t.count(Some("POST"), "**/api/sessions/*/input"), 1);
    assert_eq!(t.count(Some("post"), "**/api/sessions/*/input"), 1);
    assert_eq!(t.count(Some("PUT"), "**/api/sessions/*/input"), 0);
    assert_eq!(t.count(None, "**/api/sessions/s2/input"), 1);
    assert_eq!(t.count(None, "**/api/**"), 3);
    assert_eq!(t.count(None, "**/api/nothing"), 0);
    // A pattern is matched against the page's URL, as Playwright's is.
    assert_eq!(t.count(None, "http://localhost/api/other"), 1);
    assert_eq!(t.count(None, "/api/other"), 0);
}

/// The dev server behind the page: it answers every request with its URL.
struct Echo;

#[async_trait]
impl Transport for Echo {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        let t = CannedTransport::new(None);
        let body = format!("engine: {} {}", req.method, req.url);
        t.route("**", move |_| {
            Some(Reply {
                status: 201,
                headers: vec![],
                body: body.clone(),
            })
        });
        t.send(req).await
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(Echo)
    }
}

#[test]
fn what_no_route_takes_goes_to_the_fallback() {
    let t = CannedTransport::new(Some(Arc::new(Echo)));
    mock_chat_backend(&t, SID, vec![], None);
    // Mocked: the page answers.
    assert_eq!(fetch(&t, Request::post("/api/sessions")).status, 200);
    // `route.fallback()` and an unmocked URL reach the engine, as sent.
    let res = fetch(&t, Request::get("/api/sessions"));
    assert_eq!(
        (res.status, res.text().as_str()),
        (201, "engine: GET /api/sessions")
    );
    let res = fetch(&t, Request::new("PATCH", "/api/workspaces/w1"));
    assert_eq!(res.text(), "engine: PATCH /api/workspaces/w1");
    // Both are in the page's log all the same.
    assert_eq!(t.count(None, "**/api/**"), 3);
    // `shared()` is the same page: its routes and its log.
    let shared = t.shared();
    let res = block_on(shared.fetch(Request::get("/api/limits"))).unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(t.count(None, "**/api/limits*"), 1);
}

/// `route.abort()` (U21f): the request fails with no response, the engine
/// behind the page isn't asked, and the log counts it all the same.
#[test]
fn an_aborted_request_fails_and_never_reaches_the_fallback() {
    let t = CannedTransport::new(Some(Arc::new(Echo)));
    t.route("**/api/sessions/*/input", |r| {
        (r.method == "POST").then(|| Reply::abort("connectionrefused"))
    });
    let err = block_on(t.fetch(Request::post("/api/sessions/s1/input").json("{}"))).unwrap_err();
    assert_eq!(err, TransportError::Network("connectionrefused".into()));
    assert_eq!(err.page_text(), "TypeError: Failed to fetch");
    assert_eq!(t.count(Some("POST"), "**/api/sessions/s1/input"), 1);
    // Another method on the same URL falls through, as `route.fallback()`.
    let res = fetch(&t, Request::get("/api/sessions/s1/input"));
    assert_eq!(res.text(), "engine: GET /api/sessions/s1/input");
}

#[test]
fn the_glob_is_playwright_s() {
    let on = |p: &str, path: &str| glob_matches(p, &format!("http://localhost{path}"));
    // `**` is anything, slashes too; `*` stops at a slash.
    assert!(on("**/api/sessions", "/api/sessions"));
    assert!(!on("**/api/sessions", "/api/sessions/abc"));
    assert!(!on("**/api/sessions", "/api/sessions?x=1"));
    assert!(on("**/api/sessions/*/stream*", "/api/sessions/abc/stream"));
    assert!(on(
        "**/api/sessions/*/stream*",
        "/api/sessions/abc/stream?since=3"
    ));
    assert!(!on("**/api/sessions/*/stream*", "/api/sessions/a/b/stream"));
    assert!(!on(
        "**/api/sessions/*/stream*",
        "/api/sessions/abc/stream/x"
    ));
    assert!(on("**/api/limits*", "/api/limits"));
    assert!(!on("**/api/limits*", "/api/limit"));
    assert!(on("**", "/anything/at/all"));
    assert!(on("**/api/**", "/api/a/b/c"));
    // Every other character is itself, and the whole URL must match.
    assert!(!on("**/api/sessions", "/api/sessionsx"));
    assert!(!on("/api/sessions", "/api/sessions"));
    assert!(glob_matches("", ""));
    assert!(!glob_matches("", "x"));
    assert!(glob_matches("*", ""));
    assert!(glob_matches("a*c", "abc"));
    assert!(!glob_matches("a*c", "a/c"));
    assert!(glob_matches("a**c", "a/b/c"));
    // An absolute URL is matched as written.
    let t = CannedTransport::new(None);
    block_on(t.fetch(Request::get("https://example.test/api/x"))).unwrap();
    assert_eq!(t.count(None, "https://example.test/api/*"), 1);
    assert_eq!(t.count(None, "http://localhost/api/*"), 0);
}
