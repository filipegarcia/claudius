//! The MCP page's rules without GPUI, each against what the TS does
//! (page.tsx, useMcp.ts): the row helpers, the merge and its order, the
//! add form's checks and the config it posts, the session pick, the
//! requests and how their answers are read, and the page's state machine.

use std::collections::HashMap;

use bytes::Bytes;
use claudius_mcp::data::{
    encode_uri_component, read_error, read_list, rejection_message, request, search_params,
};
use claudius_mcp::form::{AddForm, Texts, Transport, parse_record, split_whitespace};
use claudius_mcp::page::{McpPage, Out, pick_session};
use claudius_mcp::types::{
    self, ConfiguredServer, LiveStatus, MCP_REDACTED, McpConfigFileError, McpList,
    ReconnectAttempt, ReconnectOutcome, Scope, Tone, mcp_remove_hint, merge, needs_reconnect_count,
    raw_config, reconnect_outcome, redact_mcp_config_secrets, remove_message, row_scope_label,
    scope_label, status_tone, target_line, transport_tag, ui_resource_uri,
};
use claudius_transport::Response;
use serde_json::{Value, json};

fn server(scope: &str, name: &str, config: Value) -> ConfiguredServer {
    ConfiguredServer::new(scope, name, config)
}

fn status(v: Value) -> LiveStatus {
    LiveStatus::from_json(&v)
}

fn response(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

// ---- row helpers ------------------------------------------------------------

#[test]
fn scope_labels_name_the_three_scopes_only() {
    assert_eq!(scope_label("user"), Some("User (~/.claude)"));
    assert_eq!(scope_label("project"), Some("Project (.mcp.json)"));
    assert_eq!(
        scope_label("local"),
        Some("Local (.claude/settings.local.json)")
    );
    assert_eq!(scope_label("dynamic"), None);
    assert_eq!(scope_label(""), None);
}

#[test]
fn the_remove_question_prints_undefined_for_an_unnamed_scope() {
    assert_eq!(
        remove_message("linear", "project"),
        "Remove MCP server \"linear\" from Project (.mcp.json)?"
    );
    assert_eq!(
        remove_message("x", "dynamic"),
        "Remove MCP server \"x\" from undefined?"
    );
}

#[test]
fn the_form_options_are_in_select_order() {
    let labels: Vec<_> = Scope::FORM_ORDER.iter().map(|s| s.option_label()).collect();
    assert_eq!(
        labels,
        [
            "project (.mcp.json)",
            "user (settings.json)",
            "local (settings.local.json)"
        ]
    );
    let t: Vec<_> = Transport::ALL.iter().map(|t| t.as_str()).collect();
    assert_eq!(t, ["stdio", "http", "sse"]);
    assert_eq!(AddForm::default().scope, Scope::Project);
    assert_eq!(AddForm::default().transport, Transport::Stdio);
    for s in ["user", "project", "local"] {
        assert_eq!(Scope::parse(s).unwrap().as_str(), s);
    }
    assert_eq!(Scope::parse("User"), None);
}

#[test]
fn the_transport_tag_reads_type_then_command() {
    assert_eq!(transport_tag(&json!({"type": "http", "url": "u"})), "http");
    assert_eq!(transport_tag(&json!({"type": "sse"})), "sse");
    assert_eq!(transport_tag(&json!({"command": "npx"})), "stdio");
    assert_eq!(
        transport_tag(&json!({"type": "stdio", "command": "npx"})),
        "stdio"
    );
    // `type: "ws"` is recognized as ws (CC 2.1.349); an empty command is "?".
    assert_eq!(transport_tag(&json!({"type": "ws", "command": "x"})), "ws");
    assert_eq!(transport_tag(&json!({"command": ""})), "?");
    assert_eq!(transport_tag(&json!({"type": "stdio"})), "?");
    assert_eq!(transport_tag(&json!({"type": "HTTP", "url": "u"})), "?");
    assert_eq!(transport_tag(&Value::Null), "?");
    // Malformed non-object configs don't crash.
    assert_eq!(transport_tag(&json!("npx foo")), "?");
    assert_eq!(transport_tag(&json!(["a"])), "?");
}

#[test]
fn the_target_is_the_url_or_the_command_line() {
    assert_eq!(
        target_line(&json!({"type": "http", "url": "https://x/mcp", "command": "c"})),
        "https://x/mcp"
    );
    assert_eq!(
        target_line(&json!({"command": "npx", "args": ["-y", "pkg"]})),
        "npx -y pkg"
    );
    // An empty url falls through.
    assert_eq!(target_line(&json!({"url": "", "command": "c"})), "c");
    // Only string args are kept (CC 2.1.349).
    assert_eq!(
        target_line(&json!({"command": "run", "args": [null, 1.0, true, "a"]})),
        "run a"
    );
    assert_eq!(target_line(&json!({"args": ["a"]})), "a");
    assert_eq!(target_line(&json!({"command": null})), "");
    assert_eq!(target_line(&json!({"command": ""})), "");
    assert_eq!(target_line(&json!({"command": "  x  "})), "x");
    // Not an array: no args; malformed non-object configs return empty.
    assert_eq!(target_line(&json!({"command": "c", "args": "a b"})), "c");
    assert_eq!(target_line(&json!("npx foo")), "");
    assert_eq!(target_line(&Value::Null), "");
    assert_eq!(types::collapse_whitespace("uvx  a\t b"), "uvx a b");
}

#[test]
fn the_ui_resource_badge_needs_a_ui_scheme_string() {
    let uri = |m: Value| ui_resource_uri(Some(&m));
    assert_eq!(
        uri(json!({"ui": {"resourceUri": "ui://w/d", "visibility": ["app"]}})),
        Some("ui://w/d".into())
    );
    assert_eq!(
        uri(json!({"ui/resourceUri": "ui://flat"})),
        Some("ui://flat".into())
    );
    // The nested one wins; a bad nested one falls back to the flat key.
    assert_eq!(
        uri(json!({"ui": {"resourceUri": "ui://a"}, "ui/resourceUri": "ui://b"})),
        Some("ui://a".into())
    );
    assert_eq!(
        uri(json!({"ui": {"resourceUri": "https://a"}, "ui/resourceUri": "ui://b"})),
        Some("ui://b".into())
    );
    assert_eq!(uri(json!({"ui": {"resourceUri": 7}})), None);
    assert_eq!(uri(json!({"ui": "ui://x"})), None);
    assert_eq!(uri(json!({"ui/resourceUri": "UI://x"})), None);
    assert_eq!(uri(json!("ui://x")), None);
    assert_eq!(uri(json!({})), None);
    assert_eq!(ui_resource_uri(None), None);
}

#[test]
fn status_tones_follow_status_tones() {
    assert_eq!(
        status_tone(&json!("connected")),
        Some(Tone::Palette("emerald"))
    );
    assert_eq!(status_tone(&json!("failed")), Some(Tone::Palette("red")));
    assert_eq!(
        status_tone(&json!("needs-auth")),
        Some(Tone::Palette("amber"))
    );
    assert_eq!(status_tone(&json!("pending")), Some(Tone::Palette("sky")));
    assert_eq!(status_tone(&json!("disabled")), Some(Tone::Muted));
    assert_eq!(status_tone(&json!("weird")), None);
    assert_eq!(status_tone(&Value::Null), None);
}

#[test]
fn a_status_reads_as_react_prints_it() {
    let s = status(json!({
        "name": "g", "status": "connected", "source": "sdk",
        "serverInfo": {"name": "gh", "version": 2},
        "error": "", "tools": [{"name": "t", "description": "", "_meta": {"ui/resourceUri": "ui://t"}}]
    }));
    assert_eq!(s.source_badge(), Some(("sdk".into(), true)));
    assert_eq!(s.server_info_text(), Some(("gh".into(), "2".into())));
    assert_eq!(s.error_text(), None);
    assert_eq!(s.listed_tools().len(), 1);
    assert_eq!(s.listed_tools()[0].description_text(), None);
    assert_eq!(
        s.listed_tools()[0].ui_resource_uri().as_deref(),
        Some("ui://t")
    );
    let p = status(
        json!({"name": "p", "status": "failed", "source": "project", "error": "boom", "tools": {"x": 1}}),
    );
    assert_eq!(p.source_badge(), Some(("project".into(), false)));
    assert_eq!(p.error_text().as_deref(), Some("boom"));
    assert!(p.listed_tools().is_empty());
    assert!(p.needs_reconnect());
    assert!(!p.is_disabled());
    let q = status(json!({"name": "q", "status": "disabled", "source": ""}));
    assert_eq!(q.source_badge(), None);
    assert!(q.is_disabled());
    assert!(!q.needs_reconnect());
    assert_eq!(q.server_info_text(), None);
    // `{value}` in JSX: null and booleans print nothing, the rest
    // `String(v)`.
    assert_eq!(types::react_text(&json!(null)), "");
    assert_eq!(types::react_text(&json!(true)), "");
    assert_eq!(types::react_text(&json!(false)), "");
    assert_eq!(types::react_text(&json!(1.5)), "1.5");
    assert_eq!(types::react_text(&json!("x")), "x");
}

#[test]
fn the_raw_config_is_json_stringify_with_two_spaces() {
    assert_eq!(
        raw_config(&json!({"command": "node", "args": ["a"], "env": {}, "n": 1.0})),
        "{\n  \"command\": \"node\",\n  \"args\": [\n    \"a\"\n  ],\n  \"env\": {},\n  \"n\": 1\n}"
    );
}

// ---- merge -----------------------------------------------------------------------

#[test]
fn merge_attaches_statuses_and_sorts_by_locale_compare() {
    let configured = vec![
        server("user", "beta", json!({"command": "b"})),
        server("project", "Alpha", json!({"command": "a"})),
        // The same name again: the one a chat uses is first.
        server("local", "beta", json!({"url": "u"})),
        server("user", "_tools", json!({"command": "t"})),
    ];
    let st = vec![
        status(json!({"name": "beta", "status": "failed"})),
        status(json!({"name": "beta", "status": "connected"})),
        status(json!({"name": "gamma", "status": "connected", "scope": "dynamic"})),
        status(json!({"name": "delta", "status": "pending"})),
        status(json!({"name": "eps", "status": "pending", "scope": null})),
    ];
    let rows = merge(&configured, &st);
    let names: Vec<_> = rows.iter().map(|r| r.server.name.as_str()).collect();
    assert_eq!(
        names,
        ["_tools", "Alpha", "beta", "beta", "delta", "eps", "gamma"]
    );
    let beta = &rows[2];
    assert_eq!(
        (beta.server.scope.as_str(), &beta.not_used),
        ("local", &None)
    );
    assert_eq!(beta.status.as_ref().unwrap().status, json!("connected"));
    let other = &rows[3];
    assert_eq!(other.server.scope, "user");
    assert_eq!(
        other.not_used.as_deref(),
        Some("Local (.claude/settings.local.json)")
    );
    assert!(other.status.is_none() && other.editable);
    assert_ne!(other.key(), beta.key());
    assert!(rows[1].status.is_none());
    // A live-only server: its own scope, else "user"; `{command: ""}`.
    assert_eq!(rows[6].server.scope, "dynamic");
    assert_eq!(rows[4].server.scope, "user");
    assert_eq!(rows[5].server.scope, "user");
    assert_eq!(rows[4].server.config, json!({"command": ""}));
    assert_eq!(needs_reconnect_count(&st), 1);
}

/// The order `bridged_mcp_servers_in` and Claude Code use.
#[test]
fn of_one_name_the_row_in_use_is_the_one_chats_start() {
    let cli = |scope: &str| {
        let mut s = server(scope, "db", json!({"command": "cli"}));
        s.source = Some("claude-json".into());
        s
    };
    let mut project = server("project", "db", json!({"command": "p"}));
    project.pending_approval = true;
    let mut all = vec![
        server("user", "db", json!({"command": "u"})),
        cli("user"),
        server("local", "db", json!({"command": "l"})),
        project,
        cli("local"),
    ];
    for used in [
        "Local (~/.claude.json)",
        "Project (.mcp.json)",
        "User (~/.claude.json)",
        "Local (.claude/settings.local.json)",
        "User (~/.claude)",
    ] {
        let rows = merge(&all, &[]);
        assert_eq!(rows.len(), all.len());
        assert_eq!(rows[0].server.place(), used);
        assert_eq!(rows[0].not_used, None);
        assert!(
            rows[1..]
                .iter()
                .all(|r| r.not_used.as_deref() == Some(used))
        );
        let project = rows.iter().find(|r| r.server.scope == "project");
        assert!(project.is_none_or(|r| r.server.pending_approval));
        all.retain(|s| s.place() != used);
    }
    assert!(all.is_empty());
}

#[test]
fn the_list_reads_the_route_answer() {
    let d = McpList::from_json(&json!({
        "cwd": "/w",
        "configured": [{"scope": "project", "name": "n", "config": {"url": " u"}, "warnings": ["url has leading/trailing whitespace"]}],
        "status": null,
        "statusError": null
    }));
    assert_eq!(d.configured.len(), 1);
    assert_eq!(
        d.configured[0].warnings,
        ["url has leading/trailing whitespace"]
    );
    assert!(d.status.is_empty());
    assert_eq!(d.status_error, None);
    let e = McpList::from_json(&json!({"configured": [], "statusError": "session closed"}));
    assert_eq!(e.status_error.as_deref(), Some("session closed"));
    let f = McpList::from_json(&json!({"configured": [], "statusError": ""}));
    assert_eq!(f.status_error, None);
}

// ---- the add form ----------------------------------------------------------------------

#[test]
fn parse_record_reads_a_json_object_as_strings() {
    assert_eq!(parse_record("").unwrap(), serde_json::Map::new());
    assert_eq!(parse_record(" \n\t").unwrap(), serde_json::Map::new());
    let r = parse_record(r#"{"b": 1.50, "a": true, "n": null, "o": {"x": 1}, "l": [1, null, "z"], "s": "v", "2": "two", "1": "one"}"#)
        .unwrap();
    assert_eq!(
        Value::Object(r).to_string(),
        r#"{"1":"one","2":"two","b":"1.5","a":"true","n":"null","o":"[object Object]","l":"1,,z","s":"v"}"#
    );
    // `out["__proto__"] = …` sets the prototype, not a key.
    let p = parse_record(r#"{"__proto__": "x", "k": "v"}"#).unwrap();
    assert_eq!(Value::Object(p).to_string(), r#"{"k":"v"}"#);
    // A repeated key keeps its first place and its last value.
    let d = parse_record(r#"{"a": "1", "b": "2", "a": "3"}"#).unwrap();
    assert_eq!(Value::Object(d).to_string(), r#"{"a":"3","b":"2"}"#);
}

#[test]
fn parse_record_names_what_is_wrong() {
    for not_object in ["[1]", "null", "1", "\"s\"", "true"] {
        assert_eq!(
            parse_record(not_object),
            Err("must be a JSON object".into()),
            "{not_object}"
        );
    }
    // V8's SyntaxError messages.
    assert_eq!(
        parse_record("{\"Authorization\": Bearer}"),
        Err("Unexpected token 'B', ...\"ization\": Bearer}\" is not valid JSON".into())
    );
    assert_eq!(
        parse_record("{"),
        Err("Expected property name or '}' in JSON at position 1 (line 1 column 2)".into())
    );
    assert_eq!(
        parse_record("{'a': 1}"),
        Err("Expected property name or '}' in JSON at position 1 (line 1 column 2)".into())
    );
    assert_eq!(
        parse_record("{\"a\": 1"),
        Err(
            "Expected ',' or '}' after property value in JSON at position 7 (line 1 column 8)"
                .into()
        )
    );
}

#[test]
fn args_split_on_js_whitespace() {
    assert_eq!(
        split_whitespace("-y  pkg\t--x\u{a0}y"),
        ["-y", "pkg", "--x", "y"]
    );
    assert_eq!(split_whitespace("one"), ["one"]);
}

fn texts(name: &str, command: &str, args: &str, url: &str, headers: &str, env: &str) -> Texts {
    Texts {
        name: name.into(),
        command: command.into(),
        args: args.into(),
        url: url.into(),
        headers: headers.into(),
        env: env.into(),
    }
}

#[test]
fn the_form_checks_in_order_with_the_ts_texts() {
    let stdio = AddForm::default();
    let check = |f: &AddForm, t: Texts| f.validate(&t).map(|s| s.config.to_string());
    assert_eq!(
        check(&stdio, texts("  ", "", "", "", "", "")),
        Err("Name required".into())
    );
    assert_eq!(
        check(&stdio, texts("n", " \t", "", "u", "", "")),
        Err("Command required for stdio".into())
    );
    assert_eq!(
        check(&stdio, texts("n", "c", "", "", "", "[]")),
        Err("env: must be a JSON object".into())
    );
    // The stdio form ignores bad headers; the http one bad env.
    assert!(check(&stdio, texts("n", "c", "", "", "{", "")).is_ok());
    let http = AddForm {
        transport: Transport::Http,
        ..AddForm::default()
    };
    assert_eq!(
        check(&http, texts("n", "", "", "  ", "", "")),
        Err("URL required".into())
    );
    assert_eq!(
        check(&http, texts("n", "", "", "u", "{", "{")),
        Err(
            "headers: Expected property name or '}' in JSON at position 1 (line 1 column 2)".into()
        )
    );
    assert!(check(&http, texts("n", "", "", "u", "", "{")).is_ok());
}

#[test]
fn the_stdio_config_has_the_ts_keys_in_order() {
    let mut f = AddForm::default();
    let s = f
        .validate(&texts(
            " fs ",
            " npx ",
            " -y  pkg ",
            "ignored",
            "ignored",
            "{\"K\": 1}",
        ))
        .unwrap();
    assert_eq!(s.name, "fs");
    assert_eq!(s.scope, Scope::Project);
    assert_eq!(
        s.config.to_string(),
        r#"{"type":"stdio","command":"npx","args":["-y","pkg"],"env":{"K":"1"}}"#
    );
    // No args, an empty env object: left out; the checkboxes only when on.
    f.always_load = true;
    f.bare_elicitation = true;
    f.scope = Scope::Local;
    let s = f.validate(&texts("fs", "npx", "  ", "", "", "{}")).unwrap();
    assert_eq!(s.scope, Scope::Local);
    assert_eq!(
        s.config.to_string(),
        r#"{"type":"stdio","command":"npx","alwaysLoad":true,"bareElicitationCapability":true}"#
    );
}

#[test]
fn the_http_and_sse_configs_have_the_ts_keys_in_order() {
    for t in [Transport::Http, Transport::Sse] {
        let f = AddForm {
            transport: t,
            always_load: true,
            ..AddForm::default()
        };
        let s = f
            .validate(&texts(
                "x",
                "ignored",
                "ignored",
                " https://e/mcp ",
                "{\"A\":\"B\"}",
                "[",
            ))
            .unwrap();
        assert_eq!(
            s.config.to_string(),
            format!(
                r#"{{"type":"{}","url":"https://e/mcp","headers":{{"A":"B"}},"alwaysLoad":true}}"#,
                t.as_str()
            )
        );
    }
}

// ---- the session pick ----------------------------------------------------------------------

#[test]
fn the_session_is_the_first_live_one_in_the_workspace() {
    let arr = json!([
        {"id": "a", "cwd": "/other"},
        {"id": "b", "cwd": "/w"},
        {"id": "c", "cwd": "/w"}
    ]);
    assert_eq!(pick_session("/w", &arr), Some("b".into()));
    assert_eq!(pick_session("/none", &arr), None);
    // No cwd, no session.
    assert_eq!(pick_session("", &arr), None);
    assert_eq!(pick_session("", &json!([])), None);
    assert_eq!(pick_session("", &json!([null])), None);
    assert_eq!(pick_session("/w", &json!({"error": "x"})), None);
    // A `null` before the match throws (`s.cwd`): no session.
    assert_eq!(
        pick_session("/w", &json!([null, {"id": "b", "cwd": "/w"}])),
        None
    );
    // After it, never read.
    assert_eq!(
        pick_session("/w", &json!([{"id": "b", "cwd": "/w"}, null])),
        Some("b".into())
    );
    // Primitive entries have no `cwd`.
    assert_eq!(
        pick_session("/w", &json!([5, "s", {"id": "b", "cwd": "/w"}])),
        Some("b".into())
    );
    // A falsy id counts as none.
    assert_eq!(pick_session("/w", &json!([{"id": "", "cwd": "/w"}])), None);
    assert_eq!(pick_session("/w", &json!([{"cwd": "/w"}])), None);
}

// ---- the requests ----------------------------------------------------------------------

#[test]
fn the_requests_are_the_hooks() {
    assert_eq!(request::sessions().url, "/api/sessions");
    assert_eq!(request::sessions().method, "GET");
    let l = request::list("/Users/me/my repo", Some("s 1"));
    assert_eq!(l.method, "GET");
    assert_eq!(l.url, "/api/mcp?cwd=%2FUsers%2Fme%2Fmy+repo&sessionId=s+1");
    assert_eq!(request::list("", None).url, "/api/mcp?");
    assert_eq!(request::list("/w", Some("")).url, "/api/mcp?cwd=%2Fw");

    let u = request::upsert(
        Scope::User,
        "/w",
        "fs",
        &json!({"type": "stdio", "command": "npx", "n": 1.0}),
    );
    assert_eq!(u.method, "POST");
    assert_eq!(u.url, "/api/mcp");
    assert_eq!(
        u.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        u.body.as_deref(),
        Some(br#"{"scope":"user","cwd":"/w","name":"fs","config":{"type":"stdio","command":"npx","n":1}}"#.as_slice())
    );

    let d = request::remove("project", "/a b", "my server/x");
    assert_eq!(d.method, "DELETE");
    assert_eq!(d.url, "/api/mcp/my%20server%2Fx?scope=project&cwd=%2Fa+b");
    assert_eq!(
        request::remove("dynamic", "", "n").url,
        "/api/mcp/n?scope=dynamic"
    );

    let r = request::reconnect("a b", "s/1");
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "/api/mcp/a%20b/reconnect?sessionId=s%2F1");
    assert!(r.body.is_none());

    let t = request::toggle("n", "s", false);
    assert_eq!(t.method, "POST");
    assert_eq!(t.url, "/api/mcp/n/toggle");
    assert_eq!(
        t.body.as_deref(),
        Some(br#"{"sessionId":"s","enabled":false}"#.as_slice())
    );
}

#[test]
fn encodings_match_the_browser() {
    assert_eq!(
        encode_uri_component("a b/c?d=é~*'()"),
        "a%20b%2Fc%3Fd%3D%C3%A9~*'()"
    );
    assert_eq!(
        search_params(&[("k", "a b~!*'()é")]),
        "k=a+b%7E%21*%27%28%29%C3%A9"
    );
}

#[test]
fn the_list_answer_is_read_as_use_mcp_reads_it() {
    assert_eq!(
        read_list(&response(400, r#"{"error":"unknown cwd"}"#)),
        Err("unknown cwd".into())
    );
    assert_eq!(read_list(&response(500, "")), Err("HTTP 500".into()));
    assert_eq!(
        read_list(&response(200, "<html>")),
        Err("Unexpected token '<', \"<html>\" is not valid JSON".into())
    );
    assert_eq!(
        read_list(&response(200, "")),
        Err("Unexpected end of JSON input".into())
    );
    assert_eq!(
        read_list(&response(200, "null")),
        Err("Cannot read properties of null (reading 'configured')".into())
    );
    let ok = read_list(&response(
        200,
        "\u{feff}{\"cwd\":\"/w\",\"configured\":[{\"scope\":\"user\",\"name\":\"a\",\"config\":{}}],\"status\":[{\"name\":\"a\",\"status\":\"connected\"}],\"statusError\":null}",
    ))
    .unwrap();
    assert_eq!(ok.configured.len(), 1);
    assert_eq!(ok.status.len(), 1);
    assert_eq!(
        rejection_message("TypeError: Failed to fetch"),
        "Failed to fetch"
    );
    assert_eq!(
        rejection_message("TypeError: network error"),
        "network error"
    );
    assert_eq!(rejection_message("other"), "other");
}

// ---- the page --------------------------------------------------------------------------------

fn list_with(names: &[(&str, &str)]) -> McpList {
    McpList {
        configured: names
            .iter()
            .map(|(n, _)| server("project", n, json!({"command": "c"})))
            .collect(),
        config_file_errors: Vec::new(),
        status: names
            .iter()
            .map(|(n, s)| status(json!({"name": n, "status": s})))
            .collect(),
        has_status: true,
        status_error: None,
    }
}

/// A page mounted on `/w` with session `s` and the list read.
fn live_page(names: &[(&str, &str)]) -> McpPage {
    let (mut p, _) = McpPage::mount("/w");
    let outs = p.sessions_settled(1, Ok(json!([{"id": "s", "cwd": "/w"}])));
    let Out::List { generation, .. } = outs[0].clone() else {
        panic!("{outs:?}")
    };
    p.list_settled(generation, Ok(list_with(names)));
    p
}

#[test]
fn mounting_reads_the_sessions_and_the_list_at_once() {
    let (p, outs) = McpPage::mount("/w");
    assert_eq!(
        outs,
        [
            Out::Sessions { generation: 1 },
            Out::List {
                generation: 1,
                cwd: "/w".into(),
                session: None
            }
        ]
    );
    assert!(p.loading);
    assert!(p.rows().is_empty());
    assert_eq!(p.session_id(), None);
    assert!(!p.show_add);
}

#[test]
fn a_session_in_the_workspace_rereads_the_list_and_drops_the_first() {
    let (mut p, _) = McpPage::mount("/w");
    let outs = p.sessions_settled(1, Ok(json!([{"id": "s", "cwd": "/w"}])));
    assert_eq!(
        outs,
        [Out::List {
            generation: 2,
            cwd: "/w".into(),
            session: Some("s".into())
        }]
    );
    // The first read, answering late, is dropped (still loading).
    p.list_settled(1, Ok(list_with(&[("old", "connected")])));
    assert!(p.loading);
    assert!(p.rows().is_empty());
    p.list_settled(2, Ok(list_with(&[("a", "failed"), ("b", "needs-auth")])));
    assert!(!p.loading);
    assert_eq!(p.rows().len(), 2);
    assert!(p.shows_reconnect_all());
    assert_eq!(p.needs_reconnect_count(), 2);
}

#[test]
fn no_session_or_a_failed_read_keeps_the_first_list() {
    for reply in [
        Ok(json!([{"id": "s", "cwd": "/other"}])),
        Err("Failed to fetch".into()),
        Ok(json!({})),
    ] {
        let (mut p, _) = McpPage::mount("/w");
        assert_eq!(p.sessions_settled(1, reply), Vec::<Out>::new());
        p.list_settled(1, Ok(list_with(&[("a", "failed")])));
        assert_eq!(p.rows().len(), 1);
        // No session: no "Reconnect all", no reconnect / toggle requests.
        assert!(!p.shows_reconnect_all());
        assert_eq!(p.reconnect("a"), Vec::<Out>::new());
        assert_eq!(p.toggle("a"), Vec::<Out>::new());
        assert_eq!(p.reconnect_all(), Vec::<Out>::new());
    }
    // A stale sessions answer is dropped.
    let (mut p, _) = McpPage::mount("/w");
    assert!(
        p.sessions_settled(7, Ok(json!([{"id": "s", "cwd": "/w"}])))
            .is_empty()
    );
}

#[test]
fn a_failed_read_shows_its_error_and_keeps_the_rows() {
    let mut p = live_page(&[("a", "connected")]);
    let outs = p.refresh();
    assert!(p.loading);
    let Out::List {
        generation,
        session,
        ..
    } = outs[0].clone()
    else {
        panic!()
    };
    assert_eq!(session.as_deref(), Some("s"));
    p.list_settled(generation, Err("HTTP 500".into()));
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    assert!(!p.loading);
    assert_eq!(p.rows().len(), 1);
    // The next good read clears it.
    let Out::List { generation, .. } = p.refresh()[0].clone() else {
        panic!()
    };
    p.list_settled(generation, Ok(McpList::default()));
    assert_eq!(p.error, None);
    assert!(p.rows().is_empty());
}

#[test]
fn save_checks_then_posts_then_closes_on_ok() {
    let mut p = live_page(&[]);
    p.toggle_add();
    assert!(p.show_add);
    // Nothing typed: the error, no request.
    assert!(p.submit(&Texts::default()).is_empty());
    assert_eq!(p.form.error.as_deref(), Some("Name required"));
    let t = texts("fs", "npx", "", "", "", "");
    let outs = p.submit(&t);
    assert_eq!(p.form.error, None);
    assert!(p.form.submitting);
    let Out::Upsert {
        form,
        scope,
        cwd,
        name,
        config,
    } = outs[0].clone()
    else {
        panic!("{outs:?}")
    };
    assert_eq!(
        (scope, cwd.as_str(), name.as_str()),
        (Scope::Project, "/w", "fs")
    );
    assert_eq!(config, json!({"type": "stdio", "command": "npx"}));
    // A second Save while one is in flight does nothing.
    assert!(p.submit(&t).is_empty());
    let outs = p.upsert_settled(form, Ok(()));
    assert!(matches!(outs[0], Out::List { .. }));
    assert!(p.loading);
    assert!(!p.show_add);
    assert!(!p.form.submitting);
}

#[test]
fn a_failed_save_leaves_the_form_open_with_the_error() {
    let mut p = live_page(&[]);
    p.toggle_add();
    p.set_transport(Transport::Sse);
    p.set_scope(Scope::User);
    let outs = p.submit(&texts("ev", "", "", "https://e/sse", "", ""));
    let Out::Upsert { form, scope, .. } = outs[0].clone() else {
        panic!()
    };
    assert_eq!(scope, Scope::User);
    assert!(
        p.upsert_settled(form, Err("flat .mcp.json not supported".into()))
            .is_empty()
    );
    assert!(p.show_add);
    assert!(!p.form.submitting);
    assert_eq!(
        p.form.error.as_deref(),
        Some("flat .mcp.json not supported")
    );
    // What was chosen stays.
    assert_eq!(p.form.transport, Transport::Sse);
    assert_eq!(p.form.scope, Scope::User);
}

#[test]
fn closing_the_form_drops_it_and_a_late_reply_leaves_a_new_one_alone() {
    let mut p = live_page(&[]);
    p.toggle_add();
    p.set_scope(Scope::Local);
    p.toggle_always_load();
    let outs = p.submit(&texts("a", "c", "", "", "", ""));
    let Out::Upsert { form, .. } = outs[0].clone() else {
        panic!()
    };
    // The header's Add closes it; opening again starts fresh, as a new
    // form.
    p.toggle_add();
    assert!(!p.show_add);
    p.toggle_add();
    assert_eq!(p.form, AddForm::default());
    assert_ne!(p.form_generation(), form);
    p.toggle_bare_elicitation();
    let outs = p.submit(&texts("b", "c", "", "", "", ""));
    let Out::Upsert { form: new_form, .. } = outs[0].clone() else {
        panic!()
    };
    assert_ne!(new_form, form);
    // The old save failing leaves the new form, and its save, as they are.
    p.upsert_settled(form, Err("old error".into()));
    assert!(p.show_add);
    assert!(p.form.bare_elicitation);
    assert!(p.form.submitting);
    assert_eq!(p.form.error, None);
    // Its own failing re-enables it and shows the error.
    p.upsert_settled(new_form, Err("new error".into()));
    assert!(p.show_add);
    assert!(!p.form.submitting);
    assert!(p.form.bare_elicitation);
    assert_eq!(p.form.error.as_deref(), Some("new error"));
    // Cancel closes and resets.
    p.cancel_add();
    assert!(!p.show_add);
    assert_eq!(p.form, AddForm::default());
    // Save with no form shown does nothing.
    assert!(p.submit(&texts("a", "c", "", "", "", "")).is_empty());
}

#[test]
fn reconnect_and_toggle_refresh_later() {
    let mut p = live_page(&[("a", "failed"), ("d", "disabled"), ("c", "connected")]);
    assert_eq!(
        p.reconnect("a"),
        [Out::Reconnect {
            name: "a".into(),
            session: "s".into()
        }]
    );
    assert_eq!(
        p.reconnect_settled("a", Ok(())),
        [Out::RefreshIn { ms: 800 }]
    );
    // A failed reconnect still refreshes 800ms later (CC 2.1.330).
    assert_eq!(
        p.reconnect_settled("a", Err("spawn npx ENOENT".into())),
        [Out::RefreshIn { ms: 800 }]
    );
    assert_eq!(
        p.toggle("d"),
        [Out::Toggle {
            name: "d".into(),
            session: "s".into(),
            enabled: true
        }]
    );
    assert_eq!(
        p.toggle("c"),
        [Out::Toggle {
            name: "c".into(),
            session: "s".into(),
            enabled: false
        }]
    );
    assert!(p.toggle("missing").is_empty());
    assert_eq!(p.toggle_settled(true), [Out::RefreshIn { ms: 500 }]);
    assert!(p.toggle_settled(false).is_empty());
}

#[test]
fn reconnect_all_retries_the_failed_and_the_unauthenticated() {
    let mut p = live_page(&[
        ("a", "failed"),
        ("b", "connected"),
        ("c", "needs-auth"),
        ("d", "disabled"),
        ("e", "pending"),
    ]);
    let outs = p.reconnect_all();
    assert_eq!(
        outs,
        [Out::ReconnectAll {
            names: vec!["a".into(), "c".into()],
            session: "s".into()
        }]
    );
    assert!(p.reconnecting_all);
    // Disabled while it runs.
    assert!(p.reconnect_all().is_empty());
    assert_eq!(
        p.reconnect_all_settled(HashMap::new()),
        [Out::RefreshIn { ms: 800 }]
    );
    assert!(!p.reconnecting_all);
    // Nothing to retry: nothing sent.
    let mut q = live_page(&[("b", "connected")]);
    assert!(!q.shows_reconnect_all());
    assert!(q.reconnect_all().is_empty());
    assert!(!q.reconnecting_all);
}

#[test]
fn remove_asks_then_deletes_then_refreshes_or_records_error() {
    let mut p = live_page(&[("a", "connected")]);
    p.ask_remove("project", "a");
    assert_eq!(
        p.confirm.as_ref().map(|c| c.message.as_str()),
        Some("Remove MCP server \"a\" from Project (.mcp.json)?")
    );
    assert!(p.answer_remove(false).is_empty());
    assert!(p.confirm.is_none());
    p.ask_remove("project", "a");
    assert_eq!(
        p.answer_remove(true),
        [Out::Remove {
            scope: "project".into(),
            cwd: "/w".into(),
            name: "a".into()
        }]
    );
    assert!(p.answer_remove(true).is_empty());
    assert!(
        p.remove_settled("project", "a", Err("permission denied".into()))
            .is_empty()
    );
    assert_eq!(p.remove_error("project", "a"), Some("permission denied"));
    assert_eq!(p.remove_error("user", "a"), None);
    assert!(matches!(
        p.remove_settled("project", "a", Ok(()))[0],
        Out::List { .. }
    ));
    assert_eq!(p.remove_error("project", "a"), None);
}

#[test]
fn a_taken_name_is_added_on_the_second_save() {
    let mut p = live_page(&[]);
    p.configured = vec![server("project", "db", json!({"command": "p"}))];
    p.toggle_add();
    p.set_scope(Scope::Local);
    let texts = Texts {
        name: "db".into(),
        command: "mine".into(),
        ..Texts::default()
    };
    assert!(p.submit(&texts).is_empty());
    let warning = p.form.error.clone().unwrap();
    assert!(
        warning.contains("Chats will use the one in Project (.mcp.json)"),
        "{warning}"
    );
    assert!(matches!(p.submit(&texts)[..], [Out::Upsert { .. }]));
    assert_eq!(p.form.error, None);
}

#[test]
fn rows_open_and_close_and_forget_a_server_that_left() {
    let mut p = live_page(&[("a", "connected"), ("b", "connected")]);
    p.toggle_row("a");
    p.toggle_raw("a");
    p.toggle_row("b");
    assert!(p.is_open("a") && p.is_raw_open("a") && p.is_open("b"));
    // Collapsing a row closes its details.
    p.toggle_row("a");
    assert!(!p.is_open("a") && !p.is_raw_open("a"));
    p.toggle_row("a");
    assert!(!p.is_raw_open("a"));
    p.toggle_raw("a");
    p.toggle_raw("a");
    assert!(!p.is_raw_open("a"));
    // "b" leaves the list: its state goes with it.
    let Out::List { generation, .. } = p.refresh()[0].clone() else {
        panic!()
    };
    p.list_settled(generation, Ok(list_with(&[("a", "connected")])));
    assert!(p.is_open("a"));
    let Out::List { generation, .. } = p.refresh()[0].clone() else {
        panic!()
    };
    p.list_settled(
        generation,
        Ok(list_with(&[("a", "connected"), ("b", "connected")])),
    );
    assert!(!p.is_open("b"));
}

#[test]
fn the_chat_link_goes_home() {
    let (p, _) = McpPage::mount("/w");
    assert_eq!(p.chat_link(), [Out::Navigate("/".into())]);
    assert_eq!(p.cwd(), "/w");
}

/// A new root under the page (U21p6i4) runs the `[cwd]` effects again,
/// in the page's order and with no "loading…": the session lookup
/// (page.tsx:67-87; an earlier one dropped, `cancelled`) and the list with
/// the session it has (useMcp.ts:58-91, the read in flight aborted); a
/// lookup that finds another session reads it again. The rows, the form,
/// the confirm stay, and the confirm removes from the root it was asked
/// over.
#[test]
fn a_new_root_looks_the_session_up_and_reads_the_list_again() {
    let (mut p, _) = McpPage::mount("/w");
    let outs = p.sessions_settled(1, Ok(json!([{"id": "s1", "cwd": "/w"}])));
    assert_eq!(
        outs,
        [Out::List {
            generation: 2,
            cwd: "/w".into(),
            session: Some("s1".into())
        }]
    );
    p.list_settled(2, Ok(list_with(&[("a", "failed")])));
    p.toggle_row("a");
    p.toggle_add();
    p.ask_remove("user", "a");
    let kept = |p: &McpPage| {
        (
            p.is_open("a"),
            p.show_add,
            p.form.clone(),
            p.confirm.clone(),
        )
    };
    let before = kept(&p);

    // The same root: nothing.
    assert_eq!(p.set_cwd("/w"), []);
    // A new one: the lookup and the list, with the session it has.
    assert_eq!(
        p.set_cwd("/v"),
        [
            Out::Sessions { generation: 2 },
            Out::List {
                generation: 3,
                cwd: "/v".into(),
                session: Some("s1".into())
            },
        ]
    );
    assert_eq!(p.cwd(), "/v");
    assert!(!p.loading);
    assert_eq!(kept(&p), before);

    // The old root's lookup, landing late, is dropped.
    assert_eq!(
        p.sessions_settled(1, Ok(json!([{"id": "s9", "cwd": "/v"}]))),
        []
    );
    assert_eq!(p.session_id(), Some("s1"));
    // The new root's: another session, read again.
    assert_eq!(
        p.sessions_settled(2, Ok(json!([{"id": "s2", "cwd": "/v"}]))),
        [Out::List {
            generation: 4,
            cwd: "/v".into(),
            session: Some("s2".into())
        }]
    );
    p.list_settled(3, Err("aborted".into()));
    assert_eq!(p.error, None);

    // The confirm asked over the old root removes there.
    assert_eq!(
        p.answer_remove(true),
        [Out::Remove {
            scope: "user".into(),
            cwd: "/w".into(),
            name: "a".into()
        }]
    );
}

// ---- U50b parity rules -------------------------------------------------------

#[test]
fn read_error_extracts_body_error_or_falls_back_to_http_status() {
    assert_eq!(
        read_error(&response(409, r#"{"error":"flat .mcp.json"}"#)),
        "flat .mcp.json"
    );
    assert_eq!(read_error(&response(409, r#"{"error":""}"#)), "HTTP 409");
    assert_eq!(read_error(&response(500, "not json")), "HTTP 500");
    assert_eq!(
        read_list(&response(409, r#"{"error":"broken"}"#)),
        Err("broken".into())
    );
    assert_eq!(
        read_list(&response(503, "<html>err</html>")),
        Err("HTTP 503".into())
    );
}

#[test]
fn mcp_list_from_json_reads_config_file_errors_and_optional_server_flags() {
    let list = McpList::from_json(&json!({
        "configured": [
            {
                "scope": "project",
                "name": "bad",
                "config": "npx foo",
                "configErrors": ["entry must be an object"],
                "rejected": true,
                "pendingApproval": true,
                "source": "claude-json"
            },
            {
                "scope": "user",
                "name": "plain",
                "config": {"command": "npx"}
            }
        ],
        "configFileErrors": [
            {"displayPath": ".mcp.json", "reason": "Unexpected token"}
        ],
        "status": null,
        "statusError": null
    }));
    assert_eq!(
        list.config_file_errors,
        [McpConfigFileError {
            display_path: ".mcp.json".into(),
            reason: "Unexpected token".into(),
        }]
    );
    assert!(!list.has_status);
    assert_eq!(
        list.configured[0].config_errors,
        ["entry must be an object"]
    );
    assert!(list.configured[0].rejected);
    assert!(list.configured[0].pending_approval);
    assert_eq!(list.configured[0].source.as_deref(), Some("claude-json"));
    // Missing optional fields default cleanly.
    assert!(list.configured[1].config_errors.is_empty());
    assert!(!list.configured[1].rejected);
    assert!(!list.configured[1].pending_approval);
    assert_eq!(list.configured[1].source, None);
}

#[test]
fn row_scope_labels_and_remove_hints_cover_all_sources() {
    assert_eq!(row_scope_label("plugin:foo:bar", "user", None), "Plugin");
    assert_eq!(
        row_scope_label("cli-user", "user", Some("claude-json")),
        "User (~/.claude.json)"
    );
    assert_eq!(
        row_scope_label("cli-local", "local", Some("claude-json")),
        "Local (~/.claude.json)"
    );
    assert_eq!(row_scope_label("c", "claudeai", None), "claude.ai");
    assert_eq!(row_scope_label("d", "dynamic", None), "Dynamic");
    assert_eq!(row_scope_label("m", "managed", None), "Managed");
    assert_eq!(row_scope_label("e", "enterprise", None), "Enterprise");
    assert_eq!(row_scope_label("s", "sdk", None), "SDK");
    assert_eq!(row_scope_label("a", "agent", None), "Agent");
    assert_eq!(row_scope_label("x", "custom", None), "custom");

    let claude_ai = mcp_remove_hint("claude.ai Linear", "user");
    assert_eq!(claude_ai.label, "Remove on claude.ai");
    assert_eq!(
        claude_ai.href,
        Some("https://claude.ai/customize/connectors")
    );
    assert!(claude_ai.title.contains("Disable it"));

    let by_scope = mcp_remove_hint("linear", "claudeai");
    assert_eq!(by_scope.label, "Remove on claude.ai");

    let plugin = mcp_remove_hint("plugin:my-plug:srv", "user");
    assert_eq!(plugin.label, "Manage in Plugins");
    assert_eq!(plugin.href, Some("/plugins"));
    assert!(plugin.title.contains("my-plug"));

    let plugin_empty = mcp_remove_hint("plugin::srv", "user");
    assert!(plugin_empty.title.contains("a plugin"));

    let cli = mcp_remove_hint("my-srv", "user");
    assert_eq!(cli.label, "Not removable here");
    assert_eq!(cli.href, None);
    assert!(cli.title.contains("claude mcp remove \"my-srv\" -s user"));

    let dynamic = mcp_remove_hint("claudius_goal", "dynamic");
    assert_eq!(dynamic.label, "Not removable here");
    assert_eq!(dynamic.href, None);
    assert!(dynamic.title.contains("Dynamic configuration"));
}

#[test]
fn merge_marks_editable_only_for_files_claudius_writes() {
    let mut cli = server("user", "cli", json!({"command": "c"}));
    cli.source = Some("claude-json".into());
    let rows = merge(
        &[server("project", "proj", json!({"command": "c"})), cli],
        &[status(
            json!({"name": "sdk-srv", "status": "connected", "scope": "dynamic"}),
        )],
    );
    let by_name: HashMap<&str, bool> = rows
        .iter()
        .map(|r| (r.server.name.as_str(), r.editable))
        .collect();
    assert!(by_name["proj"]);
    assert!(!by_name["cli"]);
    assert!(!by_name["sdk-srv"]);
}

#[test]
fn reconnect_outcome_distinguishes_pre_press_status_from_refreshed_outcome() {
    let failed = status(json!({"name": "docs", "status": "failed", "error": "boom"}));
    let auth = status(json!({"name": "linear", "status": "needs-auth"}));
    let ok = status(json!({"name": "docs", "status": "connected"}));

    // No attempt: never shows cause.
    assert_eq!(
        reconnect_outcome(None, Some(&failed), 1),
        ReconnectOutcome {
            still_failing: false,
            show_cause: false,
        }
    );

    // Same generation as press, no call error: pre-press status is not mistaken for outcome.
    let attempt = ReconnectAttempt {
        before_generation: 1,
        error: None,
    };
    assert_eq!(
        reconnect_outcome(Some(&attempt), Some(&failed), 1),
        ReconnectOutcome {
            still_failing: false,
            show_cause: false,
        }
    );

    // Refreshed generation still failed or needs-auth: opens with cause.
    assert_eq!(
        reconnect_outcome(Some(&attempt), Some(&failed), 2),
        ReconnectOutcome {
            still_failing: true,
            show_cause: true,
        }
    );
    assert_eq!(
        reconnect_outcome(Some(&attempt), Some(&auth), 2),
        ReconnectOutcome {
            still_failing: true,
            show_cause: true,
        }
    );

    // Refreshed generation connected: does not stay failing.
    assert_eq!(
        reconnect_outcome(Some(&attempt), Some(&ok), 2),
        ReconnectOutcome {
            still_failing: false,
            show_cause: false,
        }
    );

    // Call error opens immediately even before refresh.
    let err_attempt = ReconnectAttempt {
        before_generation: 1,
        error: Some("spawn npx ENOENT".into()),
    };
    assert_eq!(
        reconnect_outcome(Some(&err_attempt), Some(&failed), 1),
        ReconnectOutcome {
            still_failing: false,
            show_cause: true,
        }
    );
}

#[test]
fn page_reconnect_opens_row_on_failure_and_collapsing_dismisses_cause() {
    let mut p = live_page(&[("docs", "failed"), ("linear", "needs-auth")]);
    assert!(!p.is_open("docs"));

    // Pressing Reconnect does not immediately open based on the pre-press failed status.
    p.reconnect("docs");
    assert!(!p.is_open("docs"));

    // A reconnect call error opens the row immediately.
    p.reconnect_settled("docs", Err("spawn npx ENOENT".into()));
    assert!(p.is_open("docs"));

    // Collapsing dismisses the reconnect attempt.
    p.toggle_row("docs");
    assert!(!p.is_open("docs"));
    assert!(p.reconnect_attempt("docs").is_none());

    // Reconnect succeeds at HTTP level, then refreshed list still says needs-auth -> opens.
    p.reconnect("linear");
    p.reconnect_settled("linear", Ok(()));
    assert!(!p.is_open("linear"));
    let outs = p.refresh();
    let Out::List { generation, .. } = outs[0] else {
        panic!()
    };
    p.list_settled(
        generation,
        Ok(list_with(&[("docs", "failed"), ("linear", "needs-auth")])),
    );
    assert!(p.is_open("linear"));
    assert!(!p.is_open("docs"));
}

#[test]
fn status_loaded_tracks_whether_live_status_matches_current_session() {
    let (mut p, _) = McpPage::mount("/w");
    assert!(!p.status_loaded());
    let outs = p.sessions_settled(1, Ok(json!([{"id": "s1", "cwd": "/w"}])));
    let Out::List { generation, .. } = outs[0] else {
        panic!()
    };
    assert!(!p.status_loaded());
    // status: null in response -> not loaded.
    p.list_settled(
        generation,
        Ok(McpList {
            has_status: false,
            ..McpList::default()
        }),
    );
    assert!(!p.status_loaded());
    // status: [] in response -> loaded.
    let outs = p.refresh();
    let Out::List { generation, .. } = outs[0] else {
        panic!()
    };
    p.list_settled(
        generation,
        Ok(McpList {
            has_status: true,
            ..McpList::default()
        }),
    );
    assert!(p.status_loaded());
}

#[test]
fn raw_config_redacts_header_and_env_values_only() {
    let cfg = json!({
        "type": "http",
        "url": "https://example.com/mcp?token=keep",
        "headersHelper": "echo secret",
        "headers": {
            "Authorization": "Bearer super-secret",
            "X-Api-Key": "sk-123"
        },
        "env": {
            "GITHUB_TOKEN": "ghp_secret",
            "EMPTY": ""
        }
    });
    let redacted = redact_mcp_config_secrets(&cfg);
    assert_eq!(redacted["url"], "https://example.com/mcp?token=keep");
    assert_eq!(redacted["headersHelper"], "echo secret");
    assert_eq!(redacted["headers"]["Authorization"], MCP_REDACTED);
    assert_eq!(redacted["headers"]["X-Api-Key"], MCP_REDACTED);
    assert_eq!(redacted["env"]["GITHUB_TOKEN"], MCP_REDACTED);
    assert_eq!(redacted["env"]["EMPTY"], MCP_REDACTED);

    let rendered = raw_config(&cfg);
    assert!(rendered.contains("[REDACTED]"));
    assert!(!rendered.contains("super-secret"));
    assert!(!rendered.contains("ghp_secret"));
    assert!(rendered.contains("Authorization"));
    assert!(rendered.contains("GITHUB_TOKEN"));

    // Non-object configs and non-object headers/env pass through safely.
    assert_eq!(
        redact_mcp_config_secrets(&json!("npx foo")),
        json!("npx foo")
    );
    assert_eq!(
        redact_mcp_config_secrets(&json!({"headers": ["a"], "env": null})),
        json!({"headers": ["a"], "env": null})
    );
}

/// GF682.
#[test]
fn the_chat_last_in_front_is_the_session() {
    claudius_core::last_chat::used("front");
    let (mut p, _) = McpPage::mount("/w");
    let rows = json!([{"id": "old", "cwd": "/w"}, {"id": "front", "cwd": "/w"}]);
    let outs = p.sessions_settled(1, Ok(rows));
    assert!(matches!(&outs[..], [Out::List { session: Some(s), .. }] if s == "front"));
}

/// GF774: half an emoji in an entry is saved as it was read or typed.
#[test]
fn half_an_emoji_in_a_server_is_written_back_whole() {
    let text = r#"{"name":"a\ud83d","config":{"env":{"K":"\udc00"}}}"#;
    let read = claudius_mcp::data::res_json(&response(200, text)).unwrap();
    let name = read["name"].as_str().unwrap();
    let r = request::upsert(Scope::User, "", name, &read["config"]);
    let body = String::from_utf8(r.body.unwrap().to_vec()).unwrap();
    assert_eq!(
        body,
        r#"{"scope":"user","cwd":"","name":"a\ud83d","config":{"env":{"K":"\udc00"}}}"#
    );
    let typed = Value::Object(parse_record(r#"{"K":"\ud83d"}"#).unwrap());
    let r = request::upsert(Scope::User, "", "a", &typed);
    let body = String::from_utf8(r.body.unwrap().to_vec()).unwrap();
    assert!(body.ends_with(r#""config":{"K":"\ud83d"}}"#), "{body}");
}
