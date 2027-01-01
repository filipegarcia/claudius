//! The Agents page's rules without GPUI: the row helpers (meta badges,
//! search haystack), the JSON readers, the requests and how their answers
//! are read, and the page model's flows, each named after the TS rule it
//! pins (`app/[workspaceId]/agents/page.tsx`).

use claudius_agents_page::data::{self, LoadedReply, Reply, request};
use claudius_agents_page::page::{
    Active, After, AgentsPage, Banner, Dialog, Out, Put, pick_session,
};
use claudius_agents_page::types::{
    self, AgentFile, AgentScope, IaScope, LoadedAgent, ScopeFiles, TEMPLATE, is_creatable_name,
    loaded_agents_from_json, math_round, react_text, scopes_from_json, template_for,
};
use claudius_transport::Response;
use serde_json::{Value, json};

const CWD: &str = "/w/proj";

fn file(scope: AgentScope, name: &str, fm: Value) -> AgentFile {
    AgentFile {
        scope,
        name: name.into(),
        path: format!("/x/{name}.md"),
        frontmatter: fm,
        body: String::new(),
        raw: format!("raw of {name}"),
    }
}

fn badges(fm: Value) -> Vec<String> {
    file(AgentScope::Project, "a", fm).meta_badges()
}

fn scopes(user: &[&str], project: &[&str]) -> Vec<ScopeFiles> {
    vec![
        ScopeFiles {
            scope: AgentScope::User,
            files: user
                .iter()
                .map(|n| file(AgentScope::User, n, json!({})))
                .collect(),
        },
        ScopeFiles {
            scope: AgentScope::Project,
            files: project
                .iter()
                .map(|n| file(AgentScope::Project, n, json!({})))
                .collect(),
        },
    ]
}

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

/// A page mounted over `CWD` whose first read answered `s`.
fn loaded(s: Vec<ScopeFiles>) -> AgentsPage {
    let (mut p, _) = AgentsPage::mount(CWD);
    p.list_settled(CWD, Ok(s), After::Nothing);
    p
}

/// The save of what the editor shows.
fn sent(p: &AgentsPage) -> Put {
    Put::Save {
        agent: p.active.clone().unwrap(),
        cwd: p.cwd().to_owned(),
        raw: p.draft.clone(),
    }
}

fn put_out(outs: &[Out]) -> (Put, AgentScope, String, String, String) {
    match outs {
        [
            Out::Put {
                put,
                scope,
                cwd,
                name,
                raw,
            },
        ] => (put.clone(), *scope, cwd.clone(), name.clone(), raw.clone()),
        other => panic!("not one PUT: {other:?}"),
    }
}

// ---- labels and texts ---------------------------------------------------------

#[test]
fn scope_labels_and_the_toggle_sides() {
    assert_eq!(
        types::scope_label(AgentScope::User),
        "User (~/.claude/agents)"
    );
    assert_eq!(
        types::scope_label(AgentScope::Project),
        "Project (.claude/agents)"
    );
    assert_eq!(IaScope::default(), IaScope::Workspace);
    assert_eq!(IaScope::Workspace.agent_scope(), AgentScope::Project);
    assert_eq!(IaScope::Account.agent_scope(), AgentScope::User);
    assert_eq!(IaScope::Workspace.label(), "Workspace");
    assert_eq!(IaScope::Account.label(), "Account");
}

#[test]
fn the_banner_texts_pluralize_as_the_jsx_does() {
    assert_eq!(
        types::sdk_reports(1),
        "SDK reports 1 agent loaded for this session"
    );
    assert_eq!(
        types::sdk_reports(0),
        "SDK reports 0 agents loaded for this session"
    );
    assert_eq!(
        types::sdk_reports(5),
        "SDK reports 5 agents loaded for this session"
    );
    assert_eq!(
        types::sdk_unavailable("session not active"),
        "SDK agents unavailable: session not active"
    );
    assert_eq!(types::LOADING_SDK, "Loading SDK-reported agents\u{2026}");
}

#[test]
fn the_delete_confirm_names_the_agent_and_its_scope() {
    assert_eq!(
        types::delete_message(AgentScope::User, "docs-writer"),
        "Delete agent \"docs-writer\" from User (~/.claude/agents)?"
    );
    assert_eq!(
        types::delete_message(AgentScope::Project, "x"),
        "Delete agent \"x\" from Project (.claude/agents)?"
    );
}

#[test]
fn the_template_names_the_new_agent_on_its_first_name_line_only() {
    let t = template_for("reviewer");
    assert!(t.starts_with("---\nname: reviewer\ndescription: One-line"));
    assert_eq!(t.matches("name: reviewer").count(), 1);
    // The rest is the template as is.
    assert_eq!(t.replacen("name: reviewer", "name: my-agent", 1), TEMPLATE);
    assert!(TEMPLATE.contains(
        "# memory: project              # user | project | local \u{2014} auto-load agent memory\n"
    ));
    assert!(
        TEMPLATE
            .ends_with("---\n\nYou are a focused subagent. Describe how it should behave here.\n")
    );
}

#[test]
fn the_create_rule_is_ascii_word_characters_dots_and_dashes() {
    for ok in ["a", "my-agent", "x.y_z", "A1", "..", "-"] {
        assert!(is_creatable_name(ok), "{ok}");
    }
    for bad in ["", "my agent", "a/b", "caf\u{e9}", "a:b", "a$b"] {
        assert!(!is_creatable_name(bad), "{bad}");
    }
}

// ---- the row helpers ----------------------------------------------------------

#[test]
fn react_text_prints_what_jsx_prints() {
    assert_eq!(react_text(&json!("x")), "x");
    assert_eq!(react_text(&json!(1.5)), "1.5");
    assert_eq!(react_text(&json!(1e21)), "1e+21");
    assert_eq!(react_text(&json!(true)), "");
    assert_eq!(react_text(&Value::Null), "");
    assert_eq!(react_text(&json!(["a", 1, null, false])), "a1");
    assert_eq!(react_text(&json!({"a": 1})), "[object Object]");
}

#[test]
fn math_round_rounds_halves_up() {
    assert_eq!(math_round(1.5), 2.0);
    assert_eq!(math_round(2.5), 3.0);
    assert_eq!(math_round(2.4999), 2.0);
    assert_eq!(math_round(100.0), 100.0);
    // Past 2^52 the floats are integers: no `x + 0.5` rounding drift.
    let big = 4_503_599_627_370_497.0; // 2^52 + 1
    assert_eq!(math_round(big), big);
}

#[test]
fn description_model_and_tools_show_when_truthy() {
    let f = file(
        AgentScope::Project,
        "a",
        json!({"description": "Does things", "model": "opus", "tools": ["Read", 7, null]}),
    );
    assert_eq!(f.description().as_deref(), Some("Does things"));
    assert_eq!(f.model().as_deref(), Some("opus"));
    assert_eq!(f.tools(), ["Read", "7", ""]);
    let f = file(
        AgentScope::Project,
        "a",
        json!({"description": "", "model": 0, "tools": "Read, Grep"}),
    );
    assert_eq!(f.description(), None);
    assert_eq!(f.model(), None);
    // A comma string isn't an array: no chips.
    assert!(f.tools().is_empty());
    let f = file(AgentScope::Project, "a", json!({"model": 4}));
    assert_eq!(f.model().as_deref(), Some("4"));
    // No frontmatter object: nothing.
    let f = file(AgentScope::Project, "a", Value::Null);
    assert_eq!(f.description(), None);
    assert!(f.meta_badges().is_empty());
}

#[test]
fn the_meta_badges_in_the_pages_order() {
    assert_eq!(
        badges(json!({
            "mcpServers": ["a", "b"],
            "skills": ["pdf"],
            "permissionMode": "plan",
            "experimental": {"cacheTtl": "1h"},
            "autoCompactWindow": 100000,
            "maxTurns": 20,
            "isolation": "worktree",
            "memory": "project",
            "omitClaudeMd": true,
            "background": true,
            "effort": "high",
        })),
        [
            "effort high",
            "background",
            "no CLAUDE.md",
            "mem:project",
            "worktree",
            "\u{2264}20 turns",
            "compact@100k",
            "cache 1h",
            "plan",
            "1 skill",
            "2 mcp",
        ]
    );
    assert!(badges(json!({})).is_empty());
}

#[test]
fn effort_shows_any_non_null_value_as_js_prints_it() {
    assert_eq!(badges(json!({"effort": 3})), ["effort 3"]);
    assert_eq!(badges(json!({"effort": false})), ["effort false"]);
    assert_eq!(badges(json!({"effort": ""})), ["effort "]);
    assert_eq!(badges(json!({"effort": ["a", "b"]})), ["effort a,b"]);
    assert!(badges(json!({"effort": null})).is_empty());
}

#[test]
fn the_boolean_badges_need_true_itself() {
    assert!(badges(json!({"background": "true", "omitClaudeMd": 1})).is_empty());
    assert_eq!(badges(json!({"background": true})), ["background"]);
    assert_eq!(badges(json!({"omitClaudeMd": true})), ["no CLAUDE.md"]);
}

#[test]
fn memory_and_permission_mode_need_a_truthy_value() {
    assert!(badges(json!({"memory": "", "permissionMode": 0})).is_empty());
    assert_eq!(badges(json!({"memory": 1})), ["mem:1"]);
    assert_eq!(badges(json!({"permissionMode": 5})), ["5"]);
    // `true` is pushed as is; React prints it as nothing.
    assert_eq!(badges(json!({"permissionMode": true})), [""]);
}

#[test]
fn isolation_shows_only_for_the_worktree_string() {
    assert_eq!(badges(json!({"isolation": "worktree"})), ["worktree"]);
    assert!(badges(json!({"isolation": "Worktree"})).is_empty());
    assert!(badges(json!({"isolation": true})).is_empty());
}

#[test]
fn max_turns_shows_any_number() {
    assert_eq!(badges(json!({"maxTurns": 0})), ["\u{2264}0 turns"]);
    assert_eq!(badges(json!({"maxTurns": -1.5})), ["\u{2264}-1.5 turns"]);
    assert!(badges(json!({"maxTurns": "20"})).is_empty());
}

#[test]
fn compact_window_rounds_to_thousands_from_a_thousand_up() {
    assert_eq!(badges(json!({"autoCompactWindow": 999})), ["compact@999"]);
    assert_eq!(badges(json!({"autoCompactWindow": 1000})), ["compact@1k"]);
    assert_eq!(badges(json!({"autoCompactWindow": 1499})), ["compact@1k"]);
    assert_eq!(badges(json!({"autoCompactWindow": 1500})), ["compact@2k"]);
    assert_eq!(badges(json!({"autoCompactWindow": 0.5})), ["compact@0.5"]);
    assert_eq!(
        badges(json!({"autoCompactWindow": 1e25})),
        ["compact@1e+22k"]
    );
    assert!(badges(json!({"autoCompactWindow": 0})).is_empty());
    assert!(badges(json!({"autoCompactWindow": -5})).is_empty());
    assert!(badges(json!({"autoCompactWindow": "100000"})).is_empty());
}

#[test]
fn cache_ttl_needs_a_non_empty_string_under_experimental() {
    assert_eq!(
        badges(json!({"experimental": {"cacheTtl": "5m"}})),
        ["cache 5m"]
    );
    assert!(badges(json!({"experimental": {"cacheTtl": ""}})).is_empty());
    assert!(badges(json!({"experimental": {"cacheTtl": 60}})).is_empty());
    assert!(badges(json!({"experimental": null})).is_empty());
    assert!(badges(json!({"experimental": "1h"})).is_empty());
    assert!(badges(json!({"cacheTtl": "1h"})).is_empty());
}

#[test]
fn skills_count_a_non_empty_array() {
    assert_eq!(badges(json!({"skills": ["a", "b"]})), ["2 skills"]);
    assert!(badges(json!({"skills": []})).is_empty());
    assert!(badges(json!({"skills": "pdf"})).is_empty());
}

#[test]
fn mcp_servers_count_items_keys_or_a_strings_indices() {
    assert_eq!(badges(json!({"mcpServers": {"a": {}, "b": {}}})), ["2 mcp"]);
    assert_eq!(badges(json!({"mcpServers": ["a"]})), ["1 mcp"]);
    // `Object.keys("abc")` is three indices (UTF-16 units).
    assert_eq!(badges(json!({"mcpServers": "ab\u{1F600}"})), ["4 mcp"]);
    assert!(badges(json!({"mcpServers": {}})).is_empty());
    assert!(badges(json!({"mcpServers": []})).is_empty());
    assert!(badges(json!({"mcpServers": 3})).is_empty());
    assert!(badges(json!({"mcpServers": true})).is_empty());
}

#[test]
fn the_search_matches_name_description_model_and_tools_lowercased() {
    let f = file(
        AgentScope::Project,
        "Code-Reviewer",
        json!({"description": "Reads the DIFF", "model": "Opus", "tools": ["WebFetch", null, ["x", "y"]]}),
    );
    for q in [
        "code-rev",
        "the diff",
        "opus",
        "webfetch",
        "x,y",
        "reviewer reads",
    ] {
        assert!(f.matches(q), "{q}");
    }
    // The fields join with single spaces; `null` tools print empty.
    assert!(f.matches("opus webfetch  x,y"));
    assert!(!f.matches("bash"));
    // A non-string description prints as JS does.
    let f = file(AgentScope::Project, "a", json!({"description": {"k": 1}}));
    assert!(f.matches("[object object]"));
    let f = file(AgentScope::Project, "a", json!({"description": null}));
    assert!(f.matches("a  "));
    assert!(!f.matches("null"));
    // `toLowerCase` with final sigma.
    let f = file(AgentScope::Project, "\u{391}\u{3A3}", json!({}));
    assert!(f.matches("\u{3B1}\u{3C2}"));
}

// ---- the JSON readers ---------------------------------------------------------

#[test]
fn the_listing_reads_known_scopes_and_their_files() {
    let d = json!({"cwd": CWD, "scopes": [
        {"scope": "user", "files": [{"scope": "user", "name": "u", "path": "/h/u.md", "frontmatter": {"model": "m"}, "body": "b", "raw": "r"}]},
        {"scope": "project", "files": [{"name": "p"}]},
        {"scope": "plugin", "files": [{"name": "x"}]},
        {"scope": "user", "files": "nope"},
        null,
    ]});
    let s = scopes_from_json(&d).unwrap();
    assert_eq!(s.len(), 3);
    assert_eq!(s[0].scope, AgentScope::User);
    assert_eq!(
        s[0].files,
        [AgentFile {
            scope: AgentScope::User,
            name: "u".into(),
            path: "/h/u.md".into(),
            frontmatter: json!({"model": "m"}),
            body: "b".into(),
            raw: "r".into(),
        }]
    );
    // A file without its own scope takes its listing's.
    assert_eq!(s[1].files[0].scope, AgentScope::Project);
    assert_eq!(s[1].files[0].frontmatter, Value::Null);
    assert!(s[2].files.is_empty());
}

#[test]
fn a_listing_that_isnt_an_array_reads_as_the_type_error() {
    assert_eq!(
        scopes_from_json(&Value::Null),
        Err("Cannot read properties of null (reading 'scopes')".into())
    );
    assert_eq!(
        scopes_from_json(&json!({})),
        Err("Cannot read properties of undefined (reading 'filter')".into())
    );
    assert_eq!(
        scopes_from_json(&json!(5)),
        Err("Cannot read properties of undefined (reading 'filter')".into())
    );
    assert_eq!(
        scopes_from_json(&json!({"scopes": null})),
        Err("Cannot read properties of null (reading 'filter')".into())
    );
    assert_eq!(
        scopes_from_json(&json!({"scopes": {}})),
        Err("scopes.filter is not a function".into())
    );
}

#[test]
fn the_loaded_agents_read_names_and_truthy_extras() {
    assert_eq!(
        loaded_agents_from_json(&json!({"agents": [
            {"name": "Explore", "model": "haiku", "description": "Fast"},
            {"name": "x", "model": "", "description": null},
            {"name": 3},
        ]})),
        Ok(vec![
            LoadedAgent {
                name: "Explore".into(),
                model: Some("haiku".into()),
                description: Some("Fast".into()),
            },
            LoadedAgent {
                name: "x".into(),
                model: None,
                description: None,
            },
            LoadedAgent {
                name: "3".into(),
                model: None,
                description: None,
            },
        ])
    );
    assert_eq!(loaded_agents_from_json(&json!({})), Ok(vec![]));
    assert_eq!(loaded_agents_from_json(&json!({"agents": {}})), Ok(vec![]));
    assert_eq!(
        loaded_agents_from_json(&Value::Null),
        Err("Cannot read properties of null (reading 'agents')".into())
    );
}

// ---- the requests -------------------------------------------------------------

#[test]
fn the_list_request_carries_the_encoded_cwd_when_there_is_one() {
    let r = request::list("/Users/me/my proj");
    assert_eq!(r.method, "GET");
    assert_eq!(r.url, "/api/agents?cwd=%2FUsers%2Fme%2Fmy%20proj");
    assert_eq!(request::list("").url, "/api/agents");
}

#[test]
fn the_put_request_is_the_json_body_in_the_pages_key_order() {
    let r = request::put(AgentScope::Project, CWD, "x", "---\nname: x\n---\n");
    assert_eq!(r.method, "PUT");
    assert_eq!(r.url, "/api/agents");
    assert_eq!(
        r.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        std::str::from_utf8(r.body.as_deref().unwrap()).unwrap(),
        r#"{"scope":"project","cwd":"/w/proj","name":"x","raw":"---\nname: x\n---\n"}"#
    );
}

#[test]
fn the_delete_request_encodes_the_name_and_the_search_params() {
    let r = request::delete(AgentScope::User, "/a b/c&d", "my.agent");
    assert_eq!(r.method, "DELETE");
    assert_eq!(r.url, "/api/agents/my.agent?scope=user&cwd=%2Fa+b%2Fc%26d");
    assert_eq!(r.body, None);
}

#[test]
fn the_session_requests() {
    assert_eq!(request::sessions().url, "/api/sessions");
    assert_eq!(request::sessions().method, "GET");
    assert_eq!(
        request::session_agents("a b/c").url,
        "/api/sessions/a%20b%2Fc/agents"
    );
}

// ---- reading the answers ------------------------------------------------------

#[test]
fn the_list_answer_is_http_status_when_not_ok_else_the_scopes() {
    assert_eq!(
        data::read_list(&res(400, r#"{"error":"unknown cwd"}"#)),
        Err("HTTP 400".into())
    );
    assert_eq!(
        data::read_list(&res(200, "not json")),
        Err("Unexpected token 'o', \"not json\" is not valid JSON".into())
    );
    assert_eq!(
        data::read_list(&res(
            200,
            r#"{"cwd":"/w","scopes":[{"scope":"user","files":[]}]}"#
        )),
        Ok(vec![ScopeFiles {
            scope: AgentScope::User,
            files: vec![],
        }])
    );
    // A BOM before the JSON is dropped, as `res.json()` does.
    assert!(data::read_list(&res(200, "\u{feff}{\"scopes\":[]}")).is_ok());
}

#[test]
fn a_writes_answer_carries_the_status_and_body_error() {
    assert_eq!(data::read_reply(&res(200, "{}")), Reply::Ok);
    // `res.ok` is any 2xx.
    assert_eq!(data::read_reply(&res(201, "")), Reply::Ok);
    assert_eq!(data::read_reply(&res(204, "")), Reply::Ok);
    assert_eq!(
        data::read_reply(&res(400, r#"{"error":"invalid agent name"}"#)),
        Reply::Failed {
            status: 400,
            error: Some(json!("invalid agent name")),
        }
    );
    // Not JSON: `.catch(() => ({}))`, so no error.
    assert_eq!(
        data::read_reply(&res(500, "")),
        Reply::Failed {
            status: 500,
            error: None,
        }
    );
    assert_eq!(
        data::read_reply(&res(404, r#"{"error":null}"#)),
        Reply::Failed {
            status: 404,
            error: None,
        }
    );
    assert_eq!(
        data::read_reply(&res(400, r#"["x"]"#)),
        Reply::Failed {
            status: 400,
            error: None,
        }
    );
    // `null.error` throws.
    assert_eq!(
        data::read_reply(&res(400, "null")),
        Reply::Rejected("Cannot read properties of null (reading 'error')".into())
    );
}

#[test]
fn the_sdk_lists_answer() {
    assert_eq!(
        data::read_session_agents(&res(200, r#"{"agents":[{"name":"Explore"}]}"#)),
        LoadedReply::Agents(vec![LoadedAgent {
            name: "Explore".into(),
            model: None,
            description: None,
        }])
    );
    assert_eq!(
        data::read_session_agents(&res(503, r#"{"error":"session not active"}"#)),
        LoadedReply::Error("session not active".into())
    );
    assert_eq!(
        data::read_session_agents(&res(404, "")),
        LoadedReply::Error("HTTP 404".into())
    );
    assert_eq!(
        data::read_session_agents(&res(404, r#"{"error":7}"#)),
        LoadedReply::Error("7".into())
    );
    assert_eq!(
        data::read_session_agents(&res(503, r#"{"error":""}"#)),
        LoadedReply::Silent
    );
    assert_eq!(
        data::read_session_agents(&res(503, "null")),
        LoadedReply::Error("Cannot read properties of null (reading 'error')".into())
    );
    assert_eq!(
        data::read_session_agents(&res(200, "null")),
        LoadedReply::Error("Cannot read properties of null (reading 'agents')".into())
    );
    assert_eq!(
        data::read_session_agents(&res(200, "{")),
        LoadedReply::Error(
            "Expected property name or '}' in JSON at position 1 (line 1 column 2)".into()
        )
    );
}

#[test]
fn a_rejection_drops_its_type_error_prefix() {
    assert_eq!(
        data::rejection_message("TypeError: fetch failed"),
        "fetch failed"
    );
    assert_eq!(data::rejection_message("boom"), "boom");
}

#[test]
fn the_encoders_follow_encode_uri_component_and_url_search_params() {
    assert_eq!(data::encode_uri_component("a-_.!~*'()z"), "a-_.!~*'()z");
    assert_eq!(data::encode_uri_component("\u{e9} /"), "%C3%A9%20%2F");
    assert_eq!(
        data::search_params(&[("a", "x y!"), ("b", "\u{e9}~")]),
        "a=x+y%21&b=%C3%A9%7E"
    );
}

// ---- the session pick ---------------------------------------------------------

#[test]
fn the_session_is_the_first_whose_cwd_is_the_workspaces() {
    let arr = json!([
        {"id": "other", "cwd": "/elsewhere"},
        {"id": "mine", "cwd": CWD},
        {"id": "second", "cwd": CWD},
    ]);
    assert_eq!(pick_session(CWD, &arr), Ok(Some(json!("mine"))));
    assert_eq!(pick_session("/none", &arr), Ok(None));
    // Not an array: no match.
    assert_eq!(pick_session(CWD, &json!({"error": "x"})), Ok(None));
    // Entries that aren't objects are passed over; `null` throws.
    assert_eq!(
        pick_session(CWD, &json!([5, "x", [], {"id": 1, "cwd": CWD}])),
        Ok(Some(json!(1)))
    );
    assert_eq!(
        pick_session(CWD, &json!([null, {"id": "x", "cwd": CWD}])),
        Err("Cannot read properties of null (reading 'cwd')".into())
    );
    // A match after a `null`'s place is never reached; one before is.
    assert_eq!(
        pick_session(CWD, &json!([{"id": "x", "cwd": CWD}, null])),
        Ok(Some(json!("x")))
    );
    // `match?.id ?? null`.
    assert_eq!(pick_session(CWD, &json!([{"cwd": CWD}])), Ok(None));
    assert_eq!(
        pick_session(CWD, &json!([{"cwd": CWD, "id": null}])),
        Ok(None)
    );
    assert_eq!(
        pick_session(CWD, &json!([{"cwd": CWD, "id": ""}])),
        Ok(Some(json!("")))
    );
    // The empty workspace matches only an empty cwd.
    assert_eq!(pick_session("", &json!([{"id": "a"}])), Ok(None));
}

// ---- the page model -----------------------------------------------------------

#[test]
fn mounting_reads_the_list_and_the_sessions() {
    let (p, outs) = AgentsPage::mount(CWD);
    assert_eq!(
        outs,
        [
            Out::List {
                cwd: CWD.into(),
                after: After::Nothing,
            },
            Out::Sessions { ticket: 1 },
        ]
    );
    assert!(p.loading);
    assert_eq!(p.error, None);
    assert_eq!(p.ia_scope, IaScope::Workspace);
    assert_eq!(p.active, None);
    assert_eq!(p.banner(), Banner::NoSession);
    assert_eq!(p.cwd(), CWD);
}

#[test]
fn a_read_never_opens_an_agent() {
    let p = loaded(scopes(&["u1"], &["p1", "p2"]));
    assert!(!p.loading);
    assert_eq!(p.active, None);
    assert_eq!(p.draft, "");
}

#[test]
fn a_failed_read_keeps_the_listing_and_shows_the_error() {
    let mut p = loaded(scopes(&[], &["p1"]));
    let outs = p.refresh();
    assert_eq!(
        outs,
        [Out::List {
            cwd: CWD.into(),
            after: After::Nothing,
        }]
    );
    assert!(p.loading);
    p.list_settled(CWD, Err("HTTP 500".into()), After::Nothing);
    assert!(!p.loading);
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    assert_eq!(p.total_files(), 1);
    // The next read clears it.
    p.refresh();
    assert_eq!(p.error, None);
}

#[test]
fn the_toggle_only_filters_and_the_count_is_the_shown_scopes() {
    let mut p = loaded(scopes(&["u1", "u2", "u3"], &["p1"]));
    assert_eq!(p.total_files(), 1);
    assert_eq!(p.visible_scopes().len(), 1);
    assert_eq!(p.visible_scopes()[0].scope, AgentScope::Project);
    p.set_ia_scope(IaScope::Account);
    assert!(!p.loading, "no re-read");
    assert_eq!(p.total_files(), 3);
    assert_eq!(p.visible_scopes()[0].scope, AgentScope::User);
}

#[test]
fn the_search_filters_rows_but_not_the_count() {
    let mut s = scopes(&[], &["alpha", "beta"]);
    s[1].files[1].frontmatter = json!({"description": "Second Agent"});
    let mut p = loaded(s);
    p.set_query("  SECOND ");
    assert_eq!(p.q(), "second");
    let shown: Vec<_> = p
        .shown(p.visible_scopes()[0])
        .into_iter()
        .map(|f| f.name.clone())
        .collect();
    assert_eq!(shown, ["beta"]);
    assert_eq!(p.total_files(), 2);
    assert_eq!(p.empty_line(), "No agents match.");
    p.set_query("   ");
    assert_eq!(p.shown(p.visible_scopes()[0]).len(), 2);
    assert_eq!(p.empty_line(), "No agents yet.");
}

#[test]
fn opening_an_agent_takes_its_raw_and_re_reads_leave_the_draft_alone() {
    let mut p = loaded(scopes(&["u1"], &["p1"]));
    p.select(AgentScope::Project, "p1");
    assert_eq!(
        p.active,
        Some(Active {
            scope: AgentScope::Project,
            name: "p1".into(),
        })
    );
    assert_eq!(p.draft, "raw of p1");
    let rev = p.draft_rev;
    p.edit("typed");
    assert!(p.dirty);
    assert_eq!(p.draft_rev, rev, "typing isn't a replace");
    // A re-read with new file content keeps the draft and dirty.
    let mut s = scopes(&["u1"], &["p1"]);
    s[1].files[0].raw = "changed on disk".into();
    p.list_settled(CWD, Ok(s), After::Nothing);
    assert_eq!(p.draft, "typed");
    assert!(p.dirty);
    // Clicking the same row again changes nothing.
    p.select(AgentScope::Project, "p1");
    assert_eq!(p.draft, "typed");
    assert!(p.dirty);
    // Another agent asks first (GF375), then opens with its raw, clean.
    p.select(AgentScope::User, "u1");
    assert_eq!(p.draft, "typed");
    assert!(matches!(p.dialog, Some(Dialog::Discard { .. })));
    p.answer_confirm(true);
    assert_eq!(p.draft, "raw of u1");
    assert!(!p.dirty);
    assert!(p.draft_rev > rev);
    // An agent that isn't listed: an empty draft.
    p.select(AgentScope::User, "gone");
    assert_eq!(p.draft, "");
    assert_eq!(p.active_file(), None);
}

#[test]
fn the_isolation_toggle_edits_the_draft_and_makes_it_dirty() {
    let mut s = scopes(&[], &["p1"]);
    s[1].files[0].raw = "---\nname: p1\n---\nBody\n".into();
    let mut p = loaded(s);
    p.select(AgentScope::Project, "p1");
    assert!(!p.isolated());
    let rev = p.draft_rev;
    p.set_isolated(true);
    assert_eq!(p.draft, "---\nname: p1\nisolation: worktree\n---\nBody\n");
    assert!(p.isolated());
    assert!(p.dirty);
    assert!(p.draft_rev > rev);
    p.set_isolated(false);
    assert_eq!(p.draft, "---\nname: p1\n---\nBody\n");
    assert!(!p.isolated());
    // Dirty either way, even back at the file's text.
    assert!(p.dirty);
}

#[test]
fn nothing_edits_without_an_open_agent() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.edit("x");
    p.set_isolated(true);
    assert_eq!(p.draft, "");
    assert!(!p.dirty);
    assert!(!p.can_save());
    assert!(p.save().is_empty());
}

#[test]
fn save_is_enabled_only_when_dirty_and_sends_the_draft() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.select(AgentScope::Project, "p1");
    assert!(!p.can_save());
    assert!(p.save().is_empty());
    p.edit("new text");
    assert!(p.can_save());
    let (put, scope, cwd, name, raw) = put_out(&p.save());
    assert_eq!(put, sent(&p));
    assert_eq!(scope, AgentScope::Project);
    assert_eq!(cwd, CWD);
    assert_eq!(name, "p1");
    assert_eq!(raw, "new text");
}

#[test]
fn a_saved_draft_turns_clean_then_the_list_is_read() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.select(AgentScope::Project, "p1");
    p.edit("new");
    p.list_settled(CWD, Err("old".into()), After::Nothing);
    let outs = p.put_settled(sent(&p), Reply::Ok);
    assert!(!p.dirty);
    assert_eq!(
        outs,
        [Out::List {
            cwd: CWD.into(),
            after: After::Nothing,
        }]
    );
    assert_eq!(p.error, None);
    assert_eq!(p.draft, "new");
}

#[test]
fn a_refused_save_shows_the_body_error_or_the_status() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.select(AgentScope::Project, "p1");
    p.edit("new");
    let out = p.put_settled(
        sent(&p),
        Reply::Failed {
            status: 400,
            error: Some(json!(
                "agent name cannot contain ':' \u{2014} reserved for plugin namespacing"
            )),
        },
    );
    assert!(out.is_empty());
    assert_eq!(
        p.error.as_deref(),
        Some("agent name cannot contain ':' \u{2014} reserved for plugin namespacing")
    );
    assert!(p.dirty, "still dirty");
    p.put_settled(
        sent(&p),
        Reply::Failed {
            status: 500,
            error: None,
        },
    );
    assert_eq!(p.error.as_deref(), Some("save failed: 500"));
    // A falsy error hides the line; a number shows.
    p.put_settled(
        sent(&p),
        Reply::Failed {
            status: 400,
            error: Some(json!("")),
        },
    );
    assert_eq!(p.error, None);
    p.put_settled(
        sent(&p),
        Reply::Failed {
            status: 400,
            error: Some(json!(42)),
        },
    );
    assert_eq!(p.error.as_deref(), Some("42"));
    // A lost connection shows its message.
    p.put_settled(sent(&p), Reply::Rejected("fetch failed".into()));
    assert_eq!(p.error.as_deref(), Some("save failed: fetch failed"));
    assert!(p.dirty);
}

#[test]
fn a_save_doesnt_clear_the_error_before_it_answers() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.select(AgentScope::Project, "p1");
    p.edit("x");
    p.put_settled(
        sent(&p),
        Reply::Failed {
            status: 400,
            error: Some(json!("bad")),
        },
    );
    p.save();
    assert_eq!(p.error.as_deref(), Some("bad"));
}

#[test]
fn delete_asks_then_sends_and_an_ok_drops_the_open_agent() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.ask_delete();
    assert_eq!(p.dialog, None, "nothing open, nothing to delete");
    p.select(AgentScope::Project, "p1");
    p.ask_delete();
    assert_eq!(
        p.dialog,
        Some(Dialog::Delete {
            message: "Delete agent \"p1\" from Project (.claude/agents)?".into(),
            scope: AgentScope::Project,
            name: "p1".into(),
            cwd: CWD.into(),
        })
    );
    // Cancel: nothing.
    assert!(p.answer_delete(false).is_empty());
    assert_eq!(p.dialog, None);
    p.ask_delete();
    let outs = p.answer_delete(true);
    assert_eq!(
        outs,
        [Out::Delete {
            scope: AgentScope::Project,
            cwd: CWD.into(),
            name: "p1".into(),
        }]
    );
    p.edit("dirty");
    let outs = p.delete_settled(AgentScope::Project, "p1", Reply::Ok);
    assert_eq!(p.active, None);
    assert_eq!(p.draft, "");
    assert!(!p.dirty);
    assert_eq!(
        outs,
        [Out::List {
            cwd: CWD.into(),
            after: After::Nothing,
        }]
    );
}

#[test]
fn a_refused_or_other_delete_leaves_the_open_agent() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.select(AgentScope::Project, "p1");
    let out = p.delete_settled(
        AgentScope::Project,
        "p1",
        Reply::Failed {
            status: 404,
            error: Some(json!("not found")),
        },
    );
    assert!(out.is_empty());
    assert_eq!(p.error, None, "the TS shows nothing");
    assert!(p.active.is_some());
    assert!(
        p.delete_settled(AgentScope::Project, "p1", Reply::Rejected("x".into()))
            .is_empty()
    );
    // Another agent deleted: re-read, the open one stays.
    let outs = p.delete_settled(AgentScope::Project, "p2", Reply::Ok);
    assert_eq!(outs.len(), 1);
    assert_eq!(p.active.as_ref().unwrap().name, "p1");
    // Same name, other scope: stays too.
    p.delete_settled(AgentScope::User, "p1", Reply::Ok);
    assert_eq!(p.active.as_ref().unwrap().name, "p1");
}

#[test]
fn create_prompts_then_alerts_on_a_bad_name() {
    let mut p = loaded(scopes(&[], &[]));
    p.start_create(AgentScope::User);
    assert_eq!(
        p.dialog,
        Some(Dialog::Create {
            scope: AgentScope::User,
            cwd: CWD.into(),
        })
    );
    assert!(p.answer_create(Some("my agent")).is_empty());
    assert_eq!(
        p.dialog,
        Some(Dialog::Alert {
            message: "Name must be alphanumeric, dots, dashes, underscores.".into(),
        })
    );
    p.dismiss_alert();
    assert_eq!(p.dialog, None);
    // Cancel and an empty answer do nothing.
    p.start_create(AgentScope::User);
    assert!(p.answer_create(None).is_empty());
    assert_eq!(p.dialog, None);
    p.start_create(AgentScope::User);
    assert!(p.answer_create(Some("")).is_empty());
    assert_eq!(p.dialog, None);
    // No prompt open: an answer does nothing.
    assert!(p.answer_create(Some("x")).is_empty());
    // `dismiss_alert` leaves other dialogs.
    p.start_create(AgentScope::User);
    p.dismiss_alert();
    assert!(p.dialog.is_some());
}

#[test]
fn create_sends_the_template_and_an_ok_re_reads_then_opens_it() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.start_create(AgentScope::Project);
    let outs = p.answer_create(Some("reviewer"));
    let (put, scope, cwd, name, raw) = put_out(&outs);
    assert_eq!(
        put,
        Put::Create {
            scope: AgentScope::Project,
            name: "reviewer".into(),
        }
    );
    assert_eq!(
        (scope, cwd.as_str(), name.as_str()),
        (AgentScope::Project, CWD, "reviewer")
    );
    assert_eq!(raw, template_for("reviewer"));
    let outs = p.put_settled(put.clone(), Reply::Ok);
    assert_eq!(
        outs,
        [Out::List {
            cwd: CWD.into(),
            after: After::Created {
                scope: AgentScope::Project,
                name: "reviewer".into(),
            },
        }]
    );
    assert_eq!(p.active, None, "opened once the read lands");
    let mut s = scopes(&[], &["p1", "reviewer"]);
    s[1].files[1].raw = template_for("reviewer");
    p.list_settled(
        CWD,
        Ok(s),
        After::Created {
            scope: AgentScope::Project,
            name: "reviewer".into(),
        },
    );
    assert_eq!(p.active.as_ref().unwrap().name, "reviewer");
    assert_eq!(p.draft, template_for("reviewer"));
    assert!(!p.dirty);
}

#[test]
fn a_created_agent_opens_even_when_the_read_failed() {
    let mut p = loaded(scopes(&[], &[]));
    p.list_settled(
        CWD,
        Err("HTTP 500".into()),
        After::Created {
            scope: AgentScope::User,
            name: "n".into(),
        },
    );
    assert_eq!(p.active.as_ref().unwrap().name, "n");
    assert_eq!(p.draft, "");
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
}

#[test]
fn creating_the_open_agent_again_keeps_its_draft() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.select(AgentScope::Project, "p1");
    p.edit("mine");
    p.list_settled(
        CWD,
        Ok(scopes(&[], &["p1"])),
        After::Created {
            scope: AgentScope::Project,
            name: "p1".into(),
        },
    );
    assert_eq!(p.draft, "mine");
    assert!(p.dirty);
}

#[test]
fn a_refused_create_does_nothing() {
    let mut p = loaded(scopes(&[], &[]));
    let put = Put::Create {
        scope: AgentScope::User,
        name: "x".into(),
    };
    assert!(
        p.put_settled(
            put.clone(),
            Reply::Failed {
                status: 400,
                error: Some(json!("invalid agent name")),
            },
        )
        .is_empty()
    );
    assert_eq!(p.error, None);
    assert!(p.put_settled(put, Reply::Rejected("x".into())).is_empty());
}

#[test]
fn without_a_workspace_the_reads_run_but_nothing_writes() {
    let (mut p, outs) = AgentsPage::mount("");
    assert_eq!(outs.len(), 2);
    p.list_settled("", Ok(scopes(&[], &["p1"])), After::Nothing);
    p.select(AgentScope::Project, "p1");
    p.edit("x");
    assert!(p.can_save());
    assert!(p.save().is_empty());
    p.ask_delete();
    assert_eq!(p.dialog, None);
    p.start_create(AgentScope::Project);
    assert!(p.answer_create(Some("ok-name")).is_empty());
    // The prompt closes; no alert for a bad name either.
    p.start_create(AgentScope::Project);
    assert!(p.answer_create(Some("bad name")).is_empty());
    assert_eq!(p.dialog, None);
}

#[test]
fn the_banner_follows_the_session_then_the_sdks_answer() {
    let (mut p, _) = AgentsPage::mount(CWD);
    assert_eq!(p.banner(), Banner::NoSession);
    // No session here.
    assert!(
        p.sessions_settled(1, Ok(json!([{"id": "x", "cwd": "/else"}])))
            .is_empty()
    );
    assert_eq!(p.banner(), Banner::NoSession);
    let (mut p, _) = AgentsPage::mount(CWD);
    let outs = p.sessions_settled(1, Ok(json!([{"id": "s 1", "cwd": CWD}])));
    assert_eq!(
        outs,
        [Out::SessionAgents {
            id: "s 1".into(),
            ticket: 1
        }]
    );
    assert_eq!(p.banner(), Banner::Loading);
    p.session_agents_settled(
        1,
        LoadedReply::Agents(vec![LoadedAgent {
            name: "Explore".into(),
            model: None,
            description: None,
        }]),
    );
    let Banner::Loaded { agents, open } = p.banner() else {
        panic!("{:?}", p.banner());
    };
    assert_eq!(agents.len(), 1);
    assert!(!open);
    p.toggle_loaded();
    assert!(matches!(p.banner(), Banner::Loaded { open: true, .. }));
    p.toggle_loaded();
    assert!(matches!(p.banner(), Banner::Loaded { open: false, .. }));
}

#[test]
fn the_banner_errors() {
    let (mut p, _) = AgentsPage::mount(CWD);
    p.sessions_settled(1, Ok(json!([{"id": "s", "cwd": CWD}])));
    p.session_agents_settled(1, LoadedReply::Error("session not active".into()));
    assert_eq!(p.banner(), Banner::Unavailable("session not active"));
    // A silent (falsy) error: still loading.
    let (mut p, _) = AgentsPage::mount(CWD);
    p.sessions_settled(1, Ok(json!([{"id": "s", "cwd": CWD}])));
    p.session_agents_settled(1, LoadedReply::Silent);
    assert_eq!(p.banner(), Banner::Loading);
    p.session_agents_settled(1, LoadedReply::Error(String::new()));
    assert_eq!(p.banner(), Banner::Loading);
    // A sessions failure sets the error, but with no session the hint wins.
    let (mut p, _) = AgentsPage::mount(CWD);
    assert!(p.sessions_settled(1, Err("fetch failed".into())).is_empty());
    assert_eq!(p.loaded_error.as_deref(), Some("fetch failed"));
    assert_eq!(p.banner(), Banner::NoSession);
    let (mut p, _) = AgentsPage::mount(CWD);
    p.sessions_settled(1, Ok(json!([null])));
    assert_eq!(
        p.loaded_error.as_deref(),
        Some("Cannot read properties of null (reading 'cwd')")
    );
    assert_eq!(p.banner(), Banner::NoSession);
}

#[test]
fn a_falsy_session_id_is_kept_but_never_read() {
    let (mut p, _) = AgentsPage::mount(CWD);
    assert!(
        p.sessions_settled(1, Ok(json!([{"id": "", "cwd": CWD}])))
            .is_empty()
    );
    // `sessionId == null` is false: the banner waits forever, as the TS's.
    assert_eq!(p.banner(), Banner::Loading);
    let (mut p, _) = AgentsPage::mount(CWD);
    let outs = p.sessions_settled(1, Ok(json!([{"id": 12, "cwd": CWD}])));
    assert_eq!(
        outs,
        [Out::SessionAgents {
            id: "12".into(),
            ticket: 1
        }]
    );
}

#[test]
fn the_chat_link_goes_home() {
    let (mut p, _) = AgentsPage::mount(CWD);
    assert_eq!(p.chat_link(), [Out::Navigate("/".into())]);
}

/// A new root under the page (U21p6i4) runs the TS's `[cwd]` code again:
/// the render-phase reset (page.tsx:146-158: no agent open, no draft, no
/// error, no SDK banner state), the read (`refresh` is memoized on
/// `[cwd]`, page.tsx:80) and the session lookup (page.tsx:111). The scope
/// toggle, the search and the listings stay until the read lands. A lookup
/// for the root the page left, and its SDK list, are dropped
/// (`cancelled`); so is a list read sent over it. A dialog asked over the
/// old root writes there (the browser's `prompt()` / `confirm()` block the
/// page until answered).
#[test]
fn a_new_root_reads_again_and_resets_the_open_agent() {
    let mut p = loaded(scopes(&["u1"], &["p1", "p2"]));
    assert_eq!(
        p.sessions_settled(1, Ok(json!([{"id": "s1", "cwd": CWD}]))),
        [Out::SessionAgents {
            id: "s1".into(),
            ticket: 1
        }]
    );
    p.session_agents_settled(1, LoadedReply::Agents(vec![]));
    p.toggle_loaded();
    p.set_query("p");
    p.select(AgentScope::Project, "p1");
    p.edit("mine");
    p.list_settled(CWD, Err("HTTP 500".into()), After::Nothing);
    let listed = p.scopes.clone();
    let rev = p.draft_rev;

    // The same root: nothing.
    assert_eq!(p.set_cwd(CWD), []);
    assert!(p.dirty);
    // A new one: the read and the lookup, for it.
    assert_eq!(
        p.set_cwd("/v"),
        [
            Out::List {
                cwd: "/v".into(),
                after: After::Nothing,
            },
            Out::Sessions { ticket: 2 },
        ]
    );
    assert_eq!(p.cwd(), "/v");
    assert_eq!((p.query.as_str(), p.ia_scope), ("p", IaScope::Workspace));
    assert_eq!(p.scopes, listed);
    assert_eq!(p.active, None);
    assert_eq!(p.draft, "");
    assert!(p.draft_rev > rev, "the textarea takes the draft");
    assert!(!p.dirty && p.loading && !p.show_loaded);
    assert_eq!(p.error, None);
    assert_eq!(p.session_id, None);
    assert_eq!(
        (p.loaded_agents.clone(), p.loaded_error.clone()),
        (None, None)
    );
    assert_eq!(p.banner(), Banner::NoSession);

    // The old root's replies, landing late, are dropped.
    assert_eq!(p.list_settled(CWD, Err("old".into()), After::Nothing), []);
    assert_eq!(p.error, None);
    assert!(p.loading);
    assert_eq!(
        p.sessions_settled(1, Ok(json!([{"id": "s9", "cwd": "/v"}]))),
        []
    );
    assert_eq!(p.session_id, None);
    p.session_agents_settled(1, LoadedReply::Error("gone".into()));
    assert_eq!(p.loaded_error, None);

    // The new root's land.
    p.list_settled("/v", Ok(scopes(&[], &["q1"])), After::Nothing);
    assert!(!p.loading);
    assert_eq!(p.total_files(), 1);
    assert_eq!(
        p.sessions_settled(2, Ok(json!([{"id": "s2", "cwd": "/v"}]))),
        [Out::SessionAgents {
            id: "s2".into(),
            ticket: 2
        }]
    );
    p.session_agents_settled(2, LoadedReply::Error("not active".into()));
    assert_eq!(p.banner(), Banner::Unavailable("not active"));

    // A confirm or a prompt open across a move writes to the root it was
    // asked over.
    p.select(AgentScope::Project, "q1");
    p.ask_delete();
    p.set_cwd("/u");
    assert_eq!(
        p.answer_delete(true),
        [Out::Delete {
            scope: AgentScope::Project,
            cwd: "/v".into(),
            name: "q1".into(),
        }]
    );
    p.start_create(AgentScope::User);
    p.set_cwd("/t");
    let (put, scope, cwd, name, _) = put_out(&p.answer_create(Some("n")));
    assert_eq!(
        (put, scope, cwd.as_str(), name.as_str()),
        (
            Put::Create {
                scope: AgentScope::User,
                name: "n".into()
            },
            AgentScope::User,
            "/u",
            "n"
        )
    );
}

/// GF187, GF373: a save's answer is about the agent and the text it sent.
#[test]
fn a_late_save_leaves_what_was_typed_since_unsaved() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.select(AgentScope::Project, "p1");
    p.edit("one");
    let first = put_out(&p.save()).0;
    p.edit("one, and more");
    p.put_settled(first, Reply::Ok);
    assert!(p.dirty && p.draft == "one, and more");
    let second = put_out(&p.save()).0;
    p.select(AgentScope::Project, "p2");
    p.answer_confirm(true);
    p.edit("two");
    p.put_settled(second, Reply::Ok);
    assert!(p.dirty && p.draft == "two");
}

/// GF375: another agent, and one just created, don't replace unsaved text.
#[test]
fn another_agent_asks_before_it_replaces_unsaved_text() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.select(AgentScope::Project, "p1");
    p.edit("mine");
    assert_eq!(p.unsaved(), Some("p1"));
    p.select(AgentScope::Project, "p2");
    let Some(Dialog::Discard { message, .. }) = &p.dialog else {
        panic!("{:?}", p.dialog)
    };
    assert_eq!(message, "Discard unsaved changes to p1?");
    p.answer_confirm(false);
    let after = After::Created {
        scope: AgentScope::Project,
        name: "p2".into(),
    };
    p.list_settled(CWD, Ok(scopes(&[], &["p1", "p2"])), after);
    assert_eq!(p.draft, "mine");
    p.select(AgentScope::Project, "p2");
    p.answer_confirm(true);
    assert_eq!(p.active.as_ref().unwrap().name, "p2");
    assert_eq!(p.unsaved(), None);
}

/// GF375: the text stays over a file that changed meanwhile, which is told.
#[test]
fn a_file_changed_under_unsaved_text_is_told() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.select(AgentScope::Project, "p1");
    p.edit("mine");
    p.list_settled(CWD, Ok(scopes(&[], &["p1"])), After::Nothing);
    assert_eq!(p.error, None);
    let mut s = scopes(&[], &["p1"]);
    s[1].files[0].raw = "theirs".into();
    p.list_settled(CWD, Ok(s), After::Nothing);
    assert!(p.error.as_ref().unwrap().starts_with("p1 has changed"));
    assert_eq!(p.draft, "mine");
}
