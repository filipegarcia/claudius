//! The MCP page's rules without GPUI, each against what the TS does
//! (page.tsx, useMcp.ts): the row helpers, the merge and its order, the
//! add form's checks and the config it posts, the session pick, the
//! requests and how their answers are read, and the page's state machine.

use bytes::Bytes;
use claudius_mcp::data::{
    encode_uri_component, read_list, rejection_message, request, search_params,
};
use claudius_mcp::form::{AddForm, Texts, Transport, parse_record, split_whitespace};
use claudius_mcp::page::{McpPage, Out, pick_session};
use claudius_mcp::types::{
    self, ConfiguredServer, LiveStatus, McpList, Scope, Tone, merge, needs_reconnect_count,
    raw_config, remove_message, scope_label, status_tone, target_line, transport_tag,
    ui_resource_uri,
};
use claudius_transport::Response;
use serde_json::{Value, json};

fn server(scope: &str, name: &str, config: Value) -> ConfiguredServer {
    ConfiguredServer {
        scope: scope.into(),
        name: name.into(),
        config,
        warnings: Vec::new(),
    }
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
    // `type: "ws"` with a command is still stdio; an empty command is "?".
    assert_eq!(
        transport_tag(&json!({"type": "ws", "command": "x"})),
        "stdio"
    );
    assert_eq!(transport_tag(&json!({"command": ""})), "?");
    assert_eq!(transport_tag(&json!({"type": "stdio"})), "?");
    assert_eq!(transport_tag(&json!({"type": "HTTP", "url": "u"})), "?");
    assert_eq!(transport_tag(&Value::Null), "?");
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
    // `"url" in cfg && cfg.url`: an empty url falls through.
    assert_eq!(target_line(&json!({"url": "", "command": "c"})), "c");
    // `null` / `undefined` items join empty; numbers as JS prints them.
    assert_eq!(
        target_line(&json!({"command": "run", "args": [null, 1.0, true, "a"]})),
        "run  1 true a"
    );
    assert_eq!(target_line(&json!({"args": ["a"]})), "a");
    assert_eq!(target_line(&json!({"command": null})), "");
    assert_eq!(target_line(&json!({"command": ""})), "");
    assert_eq!(target_line(&json!({"command": "  x  "})), "x");
    // Not an array: no args (the TS would throw on `.join`).
    assert_eq!(target_line(&json!({"command": "c", "args": "a b"})), "c");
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
        // The same name again: the later one replaces it.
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
    assert_eq!(names, ["_tools", "Alpha", "beta", "delta", "eps", "gamma"]);
    let beta = &rows[2];
    assert_eq!(beta.server.scope, "local");
    assert_eq!(beta.status.as_ref().unwrap().status, json!("connected"));
    assert!(rows[1].status.is_none());
    // A live-only server: its own scope, else "user"; `{command: ""}`.
    assert_eq!(rows[5].server.scope, "dynamic");
    assert_eq!(rows[3].server.scope, "user");
    assert_eq!(rows[4].server.scope, "user");
    assert_eq!(rows[3].server.config, json!({"command": ""}));
    assert_eq!(needs_reconnect_count(&st), 1);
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
    // No cwd: the first session, wherever it runs.
    assert_eq!(pick_session("", &arr), Some("a".into()));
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
        Err("HTTP 400".into())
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
        status: names
            .iter()
            .map(|(n, s)| status(json!({"name": n, "status": s})))
            .collect(),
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
    let outs = p.upsert_settled(form, true);
    assert!(matches!(outs[0], Out::List { .. }));
    assert!(p.loading);
    assert!(!p.show_add);
    assert!(!p.form.submitting);
}

#[test]
fn a_failed_save_leaves_the_form_open_without_an_error() {
    let mut p = live_page(&[]);
    p.toggle_add();
    p.set_transport(Transport::Sse);
    p.set_scope(Scope::User);
    let outs = p.submit(&texts("ev", "", "", "https://e/sse", "", ""));
    let Out::Upsert { form, scope, .. } = outs[0].clone() else {
        panic!()
    };
    assert_eq!(scope, Scope::User);
    assert!(p.upsert_settled(form, false).is_empty());
    assert!(p.show_add);
    assert!(!p.form.submitting);
    assert_eq!(p.form.error, None);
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
    p.upsert_settled(form, false);
    assert!(p.show_add);
    assert!(p.form.bare_elicitation);
    assert!(p.form.submitting);
    // Its own failing re-enables it.
    p.upsert_settled(new_form, false);
    assert!(p.show_add);
    assert!(!p.form.submitting);
    assert!(p.form.bare_elicitation);
    // Cancel closes and resets.
    p.cancel_add();
    assert!(!p.show_add);
    assert_eq!(p.form, AddForm::default());
    // Save with no form shown does nothing.
    assert!(p.submit(&texts("a", "c", "", "", "", "")).is_empty());
}

#[test]
fn reconnect_and_toggle_refresh_later_when_ok() {
    let mut p = live_page(&[("a", "failed"), ("d", "disabled"), ("c", "connected")]);
    assert_eq!(
        p.reconnect("a"),
        [Out::Reconnect {
            name: "a".into(),
            session: "s".into()
        }]
    );
    assert_eq!(p.reconnect_settled(true), [Out::RefreshIn { ms: 800 }]);
    assert!(p.reconnect_settled(false).is_empty());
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
    assert_eq!(p.reconnect_all_settled(), [Out::RefreshIn { ms: 800 }]);
    assert!(!p.reconnecting_all);
    // Nothing to retry: nothing sent.
    let mut q = live_page(&[("b", "connected")]);
    assert!(!q.shows_reconnect_all());
    assert!(q.reconnect_all().is_empty());
    assert!(!q.reconnecting_all);
}

#[test]
fn remove_asks_then_deletes_then_refreshes() {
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
    assert!(matches!(p.remove_settled(true)[0], Out::List { .. }));
    assert!(p.remove_settled(false).is_empty());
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
