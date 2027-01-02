//! U46 overlays parity tests:
//! - `/diff` multi-repo tabs: first-repo auto-pick, single-repo label, stale-tab 404 recovery (`cd90f425`, `0609db59`, `e0962c06`)
//! - `/context`: trailing compact buffer segment & legend badges (`93aa62a0`), MCP tool deferral gating (`afb7a6ff`)
//! - `/status`: broken config files count + OpenTelemetry notices + `/doctor` link (`e7022bd0`, `ba46a990`, `70cc6d54`), plan-mode model note (`890c275d`)
//! - `/cost`: `utilization_precise` (`75399f52`).

use claudius_git::changes::DiffMode;
use claudius_git::types::{GitFileChange, GitStatusPayload};
use claudius_overlays::context::{
    ContextData, ContextRowKind, classify_context_category, mcp_tool_deferral_active,
    mcp_tool_label,
};
use claudius_overlays::cost::{PlanRateLimits, format_plan_utilization};
use claudius_overlays::data::{OverlayRequest, Reply};
use claudius_overlays::diff::{
    Body, DiffModel, Fetch, RepoTab, parse_git_diff_reply, parse_git_status_reply,
    parse_repos_reply, repo_source_label,
};
use claudius_overlays::status::{
    ConfigFileProblems, DOCTOR_CONFIG_FILES_HREF, MemoryProblem, ModelCatalogRow, StatusFacts,
    Value as StatusValue, memory_notices, parse_doctor_files, parse_model_catalog, plan_mode_model,
    plan_mode_note, rows_with_extras, same_dir,
};
use serde_json::json;

fn repo(id: &str, label: &str, source: &str) -> RepoTab {
    RepoTab {
        id: id.into(),
        label: label.into(),
        source: source.into(),
    }
}

fn status_files(files: Vec<GitFileChange>) -> GitStatusPayload {
    GitStatusPayload {
        is_repo: true,
        operation: None,
        more: Default::default(),
        files,
        ..Default::default()
    }
}

// ---- /diff multi-repo tabs -------------------------------------------------

#[test]
fn diff_multi_repo_first_repo_auto_pick_and_no_primary_flash() {
    let (mut m, out) = DiffModel::open(Some("w1".into()), "0:0");
    assert_eq!(
        out,
        [
            Fetch::Repos {
                ws: "w1".into(),
                generation: 1
            },
            Fetch::Status {
                ws: "w1".into(),
                repo: None,
                generation: 1
            },
        ]
    );
    // Primary folder isn't a repo, but repos hasn't settled yet -> stays Loading (no flash).
    m.status_settled(1, 5., Ok(GitStatusPayload::default()));
    assert_eq!(m.body(), Body::Loading);

    // Repos lands with two nested repos (no "primary"): auto-picks the first.
    let next = m.repos_settled(
        1,
        Ok(Some(vec![
            repo("nested:0", "api", "nested"),
            repo("nested:1", "web", "nested"),
        ])),
    );
    assert_eq!(m.first_repo_when_primary_is_not(), Some("nested:0"));
    assert_eq!(m.query_repo(), Some("nested:0"));
    assert_eq!(m.active_repo_id(), Some("nested:0"));
    assert!(m.show_repo_strip());
    assert_eq!(
        next,
        [Fetch::Status {
            ws: "w1".into(),
            repo: Some("nested:0".into()),
            generation: 2
        }]
    );

    // Picking the active tab is a no-op; picking the second switches and resets.
    assert!(m.pick_repo("nested:0").is_empty());
    let next = m.pick_repo("nested:1");
    assert_eq!(m.query_repo(), Some("nested:1"));
    assert_eq!(m.active_repo_id(), Some("nested:1"));
    assert_eq!(
        next,
        [Fetch::Status {
            ws: "w1".into(),
            repo: Some("nested:1".into()),
            generation: 3
        }]
    );
}

#[test]
fn diff_single_repo_label_vs_primary_repo() {
    let (mut m, _) = DiffModel::open(Some("w1".into()), "0:0");
    // Single primary repo: no tab strip, no ?repo= query.
    let next = m.repos_settled(1, Ok(Some(vec![repo("primary", "claudius", "primary")])));
    assert!(next.is_empty());
    assert_eq!(m.query_repo(), None);
    assert_eq!(m.active_repo_id(), Some("primary"));
    assert!(!m.show_repo_strip());

    // Single non-primary repo (folder holding one nested repo): strip is shown!
    let (mut m, _) = DiffModel::open(Some("w1".into()), "0:0");
    let next = m.repos_settled(1, Ok(Some(vec![repo("nested:0", "service", "nested")])));
    assert_eq!(m.query_repo(), Some("nested:0"));
    assert_eq!(m.active_repo_id(), Some("nested:0"));
    assert!(m.show_repo_strip());
    assert_eq!(next.len(), 1);

    // Source labels and tooltips match Files page wording.
    assert_eq!(repo_source_label("primary"), "Workspace root");
    assert_eq!(repo_source_label("nested"), "inside the workspace root");
    assert_eq!(repo_source_label("workspace"), "defaults");
    assert_eq!(repo_source_label("settings"), "settings.json");
    assert_eq!(repo_source_label("local-settings"), "settings.local.json");
    assert_eq!(repo_source_label("custom"), "custom");
    assert_eq!(
        repo("root:0", "extra", "settings").tooltip(),
        "extra \u{2014} settings.json"
    );
}

#[test]
fn diff_stale_tab_404_recovery_relists_and_drops_missing_pick() {
    let (mut m, _) = DiffModel::open(Some("w1".into()), "0:0");
    m.repos_settled(
        1,
        Ok(Some(vec![
            repo("primary", "main", "primary"),
            repo("root:0", "added", "settings"),
        ])),
    );
    let next = m.pick_repo("root:0");
    assert_eq!(
        next,
        [Fetch::Status {
            ws: "w1".into(),
            repo: Some("root:0".into()),
            generation: 2
        }]
    );

    // 404 on ?repo= status triggers re-list of git/repos.
    let (relist, _) = m.status_settled_with_http(2, 5., Err("repo not found".into()), Some(404));
    assert_eq!(
        relist,
        [Fetch::Repos {
            ws: "w1".into(),
            generation: 2
        }]
    );

    // Re-list no longer contains "root:0" -> drops pick and re-fetches primary (repo: None).
    let refetch = m.repos_settled(2, Ok(Some(vec![repo("primary", "main", "primary")])));
    assert_eq!(m.picked_repo, None);
    assert_eq!(m.query_repo(), None);
    assert_eq!(
        refetch,
        [Fetch::Status {
            ws: "w1".into(),
            repo: None,
            generation: 3
        }]
    );

    // 404 on ?repo= diff also triggers re-list.
    let (mut m, _) = DiffModel::open(Some("w1".into()), "0:0");
    m.repos_settled(
        1,
        Ok(Some(vec![
            repo("primary", "main", "primary"),
            repo("root:0", "added", "settings"),
        ])),
    );
    m.pick_repo("root:0");
    let (diff_fetches, _) = m.status_settled(
        2,
        5.,
        Ok(status_files(vec![GitFileChange::untracked("a.rs")])),
    );
    let Fetch::Diff { generation, .. } = diff_fetches[0] else {
        panic!("expected diff fetch");
    };
    let (relist, _) =
        m.diff_settled_with_http(generation, 5., Err("repo not found".into()), Some(404));
    assert_eq!(
        relist,
        [Fetch::Repos {
            ws: "w1".into(),
            generation: 2
        }]
    );
}

#[test]
fn diff_request_urls_and_reply_parsers() {
    assert_eq!(
        OverlayRequest::GitRepos { ws: "w1".into() }.url(),
        "/api/workspaces/w1/git/repos"
    );
    assert_eq!(
        OverlayRequest::GitStatus {
            ws: "w1".into(),
            repo: None
        }
        .url(),
        "/api/workspaces/w1/git/status"
    );
    assert_eq!(
        OverlayRequest::GitStatus {
            ws: "w1".into(),
            repo: Some("root:0".into())
        }
        .url(),
        "/api/workspaces/w1/git/status?repo=root%3A0"
    );
    assert_eq!(
        OverlayRequest::GitDiff {
            ws: "w1".into(),
            path: "a/b.rs".into(),
            mode: DiffMode::Worktree,
            repo: Some("nested:1".into())
        }
        .url(),
        "/api/workspaces/w1/git/diff?path=a%2Fb.rs&mode=worktree&repo=nested%3A1"
    );

    let r = Reply::json_ok(&json!({
        "repos": [{ "id": "primary", "label": "app", "source": "primary" }]
    }));
    assert_eq!(
        parse_repos_reply(&r),
        Ok(Some(vec![repo("primary", "app", "primary")]))
    );

    let not_found = Reply {
        status: 404,
        body: r#"{"error":"repo not found"}"#.into(),
    };
    let (res, code) = parse_git_status_reply(&not_found);
    assert_eq!(res, Err("repo not found".into()));
    assert_eq!(code, Some(404));
    let (res, code) = parse_git_diff_reply(&not_found);
    assert_eq!(res, Err("repo not found".into()));
    assert_eq!(code, Some(404));
}

// ---- /context compact buffer & MCP deferral --------------------------------

#[test]
fn context_compact_buffer_trailing_reserved_segment() {
    let payload = json!({
        "categories": [
            { "id": "system_prompt", "name": "System prompt", "tokens": 10_000, "color": "promptBorder", "kind": "used" },
            { "id": "messages", "name": "Messages", "tokens": 50_000, "color": "claude", "kind": "used" },
            { "id": "mcp_tools_deferred", "name": "Deferred MCP tools", "tokens": 12_000, "color": "inactive", "kind": "deferred" },
            { "id": "compact_buffer", "name": "Compact buffer", "tokens": 33_000, "color": "inactive", "kind": "buffer" },
            { "id": "free_space", "name": "Free space", "tokens": 107_000, "color": "promptBorder", "kind": "free" }
        ],
        "totalTokens": 60_000,
        "maxTokens": 200_000,
        "rawMaxTokens": 200_000,
        "percentage": 30,
        "model": "claude-opus-5-5"
    });
    let d = ContextData::from_json(&payload);
    assert_eq!(
        classify_context_category(&d.categories[0]),
        ContextRowKind::Used
    );
    assert_eq!(
        classify_context_category(&d.categories[2]),
        ContextRowKind::Deferred
    );
    assert_eq!(
        classify_context_category(&d.categories[3]),
        ContextRowKind::Buffer
    );
    assert_eq!(
        classify_context_category(&d.categories[4]),
        ContextRowKind::Free
    );
    assert_eq!(ContextRowKind::Used.badge_label(), None);
    assert_eq!(ContextRowKind::Buffer.badge_label(), Some("reserved"));
    assert_eq!(ContextRowKind::Free.badge_label(), Some("free"));
    assert_eq!(ContextRowKind::Deferred.badge_label(), Some("deferred"));

    let bar = d.bar();
    // Only `used` rows appear as colored segments (buffer and deferred are excluded).
    let keys: Vec<&str> = bar.segments.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(keys, ["messages", "system_prompt"]);
    assert!((bar.buffer_share - 33_000. / 200_000.).abs() < 1e-9);
    assert_eq!(bar.buffer_tokens, 33_000.);
    assert_eq!(
        bar.buffer_title.as_deref(),
        Some("Compact buffer \u{b7} 33,000 tok (reserved)")
    );
    assert_eq!(bar.buffer_line.as_deref(), Some("33.0K reserved \u{b7} "));
    assert_eq!(bar.free_line, "107.0K free");
    assert_eq!(
        bar.aria,
        "30 percent of context used, 33,000 tokens reserved"
    );

    // Without a free row, free space nets out the buffer (`max - total - buffer`).
    let no_free = json!({
        "categories": [
            { "name": "Messages", "tokens": 50_000 },
            { "name": "Autocompact buffer", "tokens": 45_000 }
        ],
        "totalTokens": 50_000,
        "maxTokens": 200_000,
        "rawMaxTokens": 200_000,
        "percentage": 25,
        "model": "claude-opus-5-5"
    });
    let bar = ContextData::from_json(&no_free).bar();
    assert_eq!(bar.segments.len(), 1);
    assert_eq!(bar.buffer_tokens, 45_000.);
    assert_eq!(bar.free_line, "105.0K free");
}

#[test]
fn context_mcp_tools_deferred_only_when_deferral_active() {
    // With ids present, `system_tools_deferred` alone does NOT activate MCP deferral.
    let no_mcp_deferral = ContextData::from_json(&json!({
        "categories": [
            { "id": "system_tools_deferred", "name": "Deferred built-in tools", "tokens": 500, "kind": "deferred" },
            { "id": "mcp_tools", "name": "MCP tools", "tokens": 2000, "kind": "used" }
        ],
        "mcpTools": [
            { "name": "search", "serverName": "linear", "tokens": 1000, "isLoaded": false },
            { "name": "read", "serverName": "linear", "tokens": 1000 }
        ]
    }));
    assert!(!mcp_tool_deferral_active(&no_mcp_deferral.categories));
    assert_eq!(
        mcp_tool_label(&no_mcp_deferral.mcp_tools[0], &no_mcp_deferral.categories),
        "loaded"
    );
    assert_eq!(
        mcp_tool_label(&no_mcp_deferral.mcp_tools[1], &no_mcp_deferral.categories),
        "loaded"
    );

    // With `mcp_tools_deferred`, explicit `isLoaded: false` reads "deferred",
    // while `isLoaded: true` and omitted `isLoaded` read "loaded".
    let with_mcp_deferral = ContextData::from_json(&json!({
        "categories": [
            { "id": "mcp_tools_deferred", "name": "Deferred MCP tools", "tokens": 2000, "kind": "deferred" }
        ],
        "mcpTools": [
            { "name": "search", "serverName": "linear", "tokens": 1000, "isLoaded": false },
            { "name": "create", "serverName": "linear", "tokens": 500, "isLoaded": true },
            { "name": "unknown", "serverName": "linear", "tokens": 500 }
        ]
    }));
    assert!(mcp_tool_deferral_active(&with_mcp_deferral.categories));
    assert_eq!(
        mcp_tool_label(
            &with_mcp_deferral.mcp_tools[0],
            &with_mcp_deferral.categories
        ),
        "deferred"
    );
    assert_eq!(
        mcp_tool_label(
            &with_mcp_deferral.mcp_tools[1],
            &with_mcp_deferral.categories
        ),
        "loaded"
    );
    assert_eq!(
        mcp_tool_label(
            &with_mcp_deferral.mcp_tools[2],
            &with_mcp_deferral.categories
        ),
        "loaded"
    );

    // Legacy CLI without category ids falls back to any `deferred` row.
    let legacy = ContextData::from_json(&json!({
        "categories": [{ "name": "Deferred tools", "tokens": 1000, "isDeferred": true }],
        "mcpTools": [{ "name": "search", "serverName": "linear", "tokens": 1000, "isLoaded": false }]
    }));
    assert!(mcp_tool_deferral_active(&legacy.categories));
    assert_eq!(
        mcp_tool_label(&legacy.mcp_tools[0], &legacy.categories),
        "deferred"
    );
}

// ---- /status broken files, OTEL notice, plan-mode model --------------------

#[test]
fn status_plan_mode_model_and_note() {
    assert!(plan_mode_model(Some("opusplan")).is_some());
    assert!(plan_mode_model(Some("opusplan[1m]")).is_some());
    assert!(plan_mode_model(Some("haiku")).is_some());
    assert!(plan_mode_model(Some("sonnet")).is_none());
    assert!(plan_mode_model(Some("claude-haiku-4-5")).is_none());
    assert!(plan_mode_model(None).is_none());

    // Family fallback when catalog hasn't landed.
    assert_eq!(
        plan_mode_note(Some("opusplan"), None).as_deref(),
        Some("Opus in plan mode, up to 200k tokens")
    );
    assert_eq!(
        plan_mode_note(Some("haiku"), None).as_deref(),
        Some("Sonnet in plan mode")
    );

    let catalog = vec![
        ModelCatalogRow {
            value: "opus".into(),
            resolved_model: Some("claude-opus-5-5".into()),
        },
        ModelCatalogRow {
            value: "opus[1m]".into(),
            resolved_model: Some("claude-opus-4-8".into()),
        },
        ModelCatalogRow {
            value: "sonnet".into(),
            resolved_model: Some("claude-sonnet-5-5".into()),
        },
    ];
    assert_eq!(
        plan_mode_note(Some("opusplan"), Some(&catalog)).as_deref(),
        Some("Opus 5.5 in plan mode, up to 200k tokens")
    );
    assert_eq!(
        plan_mode_note(Some("opusplan[1m]"), Some(&catalog)).as_deref(),
        Some("Opus 4.8 in plan mode, up to 200k tokens")
    );
    assert_eq!(
        plan_mode_note(Some("haiku"), Some(&catalog)).as_deref(),
        Some("Sonnet 5.5 in plan mode")
    );

    let facts = StatusFacts {
        model: Some("opusplan".into()),
        permission_mode: "plan".into(),
        ..StatusFacts::default()
    };
    let rows = rows_with_extras(&facts, None, Some(&catalog));
    assert_eq!(
        rows[4].value,
        StatusValue::Model {
            model: "opusplan".into(),
            plan_note: "Opus 5.5 in plan mode, up to 200k tokens".into(),
            plan_active: true,
        }
    );
}

#[test]
fn status_doctor_files_problems_and_telemetry_notices() {
    let reply = Reply::json_ok(&json!({
        "problems": [
            { "kind": "agent", "path": ".claude/agents/bad.md", "reason": "invalid frontmatter" },
            { "kind": "keybindings", "path": "~/.claude/keybindings.json", "reason": "invalid JSON" },
            { "kind": "telemetry", "reason": "OTEL_METRICS_EXPORTER is set to otlp without an endpoint" }
        ]
    }));
    let parsed = parse_doctor_files(&reply).expect("ok reply");
    assert_eq!(
        parsed,
        ConfigFileProblems {
            count: 3,
            notices: vec!["OTEL_METRICS_EXPORTER is set to otlp without an endpoint".into()],
            memory: Vec::new(),
        }
    );

    let rows = rows_with_extras(&StatusFacts::default(), Some(&parsed), None);
    assert_eq!(rows.last().unwrap().label, "Problems");
    assert_eq!(
        rows.last().unwrap().value,
        StatusValue::Problems {
            count: 3,
            notices: vec!["OTEL_METRICS_EXPORTER is set to otlp without an endpoint".into()],
            memory: Vec::new(),
        }
    );

    // Non-OK reply returns None -> Problems row omitted.
    assert_eq!(
        parse_doctor_files(&Reply {
            status: 500,
            body: "{}".into()
        }),
        None
    );

    // Catalog parser.
    let cat_reply = Reply::json_ok(&json!({
        "models": [{ "value": "opus", "resolvedModel": "claude-opus-5-5" }]
    }));
    assert_eq!(
        parse_model_catalog(&cat_reply),
        Some(vec![ModelCatalogRow {
            value: "opus".into(),
            resolved_model: Some("claude-opus-5-5".into()),
        }])
    );
    assert_eq!(OverlayRequest::DoctorFiles.url(), "/api/doctor/files");
    assert_eq!(
        OverlayRequest::SessionModels {
            session_id: "s 1".into()
        }
        .url(),
        "/api/sessions/s%201/model"
    );
}

// ---- /status MEMORY.md load limit (CC 2.1.354) -----------------------------

/// The memory-limit spec's two problems (cc-parity-2.1.355-memory-limit
/// .spec.ts): this project's, and another workspace's.
const MEMORY_OWN_REASON: &str = "MEMORY.md is 240 lines \u{2014} only the first 200 load. Move detail into topic files and keep MEMORY.md a short index.";
const MEMORY_OTHER_REASON: &str = "MEMORY.md is 31.2KB \u{2014} only the first 25KB load. Move detail into topic files and keep MEMORY.md a short index.";
const MEMORY_CWD: &str = "/Users/me/Projects/claudius";

fn memory_limit_problems() -> serde_json::Value {
    json!({
        "problems": [
            {
                "kind": "memory",
                "scope": "project",
                "name": "MEMORY.md",
                "path": "/Users/me/.claude/projects/-this-project/memory/MEMORY.md",
                "reason": MEMORY_OWN_REASON,
                "workspace": { "id": "ws-this", "name": "claudius" },
                "projectRoot": MEMORY_CWD
            },
            {
                "kind": "memory",
                "scope": "project",
                "name": "MEMORY.md",
                "path": "/Users/me/.claude/projects/-Users-me-other-project/memory/MEMORY.md",
                "reason": MEMORY_OTHER_REASON,
                "workspace": { "id": "ws-other", "name": "other-project" },
                "projectRoot": "/Users/me/other-project"
            }
        ]
    })
}

#[test]
fn status_memory_problems_parse_like_the_ts() {
    let parsed = parse_doctor_files(&Reply::json_ok(&memory_limit_problems())).unwrap();
    assert_eq!(parsed.count, 2);
    assert!(parsed.notices.is_empty());
    assert_eq!(
        parsed.memory,
        [
            MemoryProblem {
                project_root: MEMORY_CWD.into(),
                reason: MEMORY_OWN_REASON.into(),
                workspace_id: Some("ws-this".into()),
            },
            MemoryProblem {
                project_root: "/Users/me/other-project".into(),
                reason: MEMORY_OTHER_REASON.into(),
                workspace_id: Some("ws-other".into()),
            },
        ]
    );

    // `typeof p.reason === "string" && typeof p.projectRoot === "string"`;
    // `workspace.id` only when a string. Every problem still counts.
    let parsed = parse_doctor_files(&Reply::json_ok(&json!({
        "problems": [
            { "kind": "memory", "reason": "no root" },
            { "kind": "memory", "projectRoot": "/p" },
            { "kind": "memory", "reason": 3, "projectRoot": "/p" },
            { "kind": "memory", "reason": "numeric id", "projectRoot": "/p", "workspace": { "id": 7 } },
            { "kind": "memory", "reason": "null workspace", "projectRoot": "/q", "workspace": null },
            { "kind": "telemetry", "reason": "otel", "projectRoot": "/p" },
            null
        ]
    })))
    .unwrap();
    assert_eq!(parsed.count, 7);
    assert_eq!(parsed.notices, ["otel"]);
    assert_eq!(
        parsed.memory,
        [
            MemoryProblem {
                project_root: "/p".into(),
                reason: "numeric id".into(),
                workspace_id: None,
            },
            MemoryProblem {
                project_root: "/q".into(),
                reason: "null workspace".into(),
                workspace_id: None,
            },
        ]
    );
}

#[test]
fn status_same_dir_ignores_trailing_separators() {
    assert!(same_dir("/a/b", "/a/b"));
    assert!(same_dir("/a/b/", "/a/b"));
    assert!(same_dir("/a/b", "/a/b//"));
    assert!(same_dir("C:\\proj\\", "C:\\proj"));
    assert!(same_dir("/", "/"));
    // `p.length > 1`: a lone separator stays; a longer run of them is
    // trimmed to nothing.
    assert!(!same_dir("/", "//"));
    assert!(same_dir("//", "///"));
    assert!(!same_dir("/a/b", "/a/bc"));
    assert!(!same_dir("/a/b", "/a"));
}

#[test]
fn status_memory_notices_are_the_session_s_own_project_s() {
    let memory = parse_doctor_files(&Reply::json_ok(&memory_limit_problems()))
        .unwrap()
        .memory;
    // By workspace id when the chat has one, whatever the cwd (a /fork
    // worktree's cwd isn't the workspace root).
    assert_eq!(
        memory_notices(&memory, Some("ws-this"), Some("/elsewhere")),
        [MEMORY_OWN_REASON]
    );
    assert_eq!(
        memory_notices(&memory, Some("ws-other"), Some(MEMORY_CWD)),
        [MEMORY_OTHER_REASON]
    );
    assert!(memory_notices(&memory, Some("ws-none"), Some(MEMORY_CWD)).is_empty());
    // No workspace (`""` is falsy too): by directory, trailing separator
    // ignored.
    let own_dir = format!("{MEMORY_CWD}/");
    assert_eq!(
        memory_notices(&memory, None, Some(&own_dir)),
        [MEMORY_OWN_REASON]
    );
    assert_eq!(
        memory_notices(&memory, Some(""), Some(MEMORY_CWD)),
        [MEMORY_OWN_REASON]
    );
    // Neither: none.
    assert!(memory_notices(&memory, None, None).is_empty());
    assert!(memory_notices(&memory, None, Some("")).is_empty());

    // The row: the global count, this session's line only.
    let parsed = parse_doctor_files(&Reply::json_ok(&memory_limit_problems())).unwrap();
    let facts = StatusFacts {
        cwd: Some(MEMORY_CWD.into()),
        workspace_id: Some("ws-this".into()),
        ..StatusFacts::default()
    };
    let rows = rows_with_extras(&facts, Some(&parsed), None);
    assert_eq!(
        rows.last().unwrap().value,
        StatusValue::Problems {
            count: 2,
            notices: Vec::new(),
            memory: vec![MEMORY_OWN_REASON.into()],
        }
    );
}

// ---- /cost utilization_precise ---------------------------------------------

#[test]
fn cost_format_plan_utilization_prefers_precise_and_clamps() {
    assert_eq!(format_plan_utilization(Some(42.0), Some(42.7)), "42.7%");
    assert_eq!(format_plan_utilization(None, Some(0.0)), "0.0%");
    assert_eq!(format_plan_utilization(Some(100.0), Some(105.4)), "100.0%");
    assert_eq!(format_plan_utilization(Some(0.0), Some(-3.2)), "0.0%");
    assert_eq!(format_plan_utilization(Some(42.6), None), "43%");
    assert_eq!(format_plan_utilization(Some(42.6), Some(f64::NAN)), "43%");
    assert_eq!(format_plan_utilization(None, None), "\u{2014}");
    assert_eq!(format_plan_utilization(Some(f64::NAN), None), "\u{2014}");

    let raw = json!({
        "subscriptionType": "max",
        "rateLimitsAvailable": true,
        "rateLimits": {
            "fiveHour": { "utilization": 42.0, "utilizationPrecise": 42.7, "resetsAt": null },
            "sevenDay": { "utilization": 80.0, "utilization_precise": 79.8, "resetsAt": null }
        },
        "modelScoped": [
            { "displayName": "Opus", "utilization": 15.0, "utilizationPrecise": 14.6, "resetsAt": null }
        ]
    });
    let parsed = PlanRateLimits::from_json(&raw).expect("valid");
    let five = parsed
        .rate_limits
        .iter()
        .find(|(k, _)| k == "fiveHour")
        .unwrap();
    assert_eq!(five.1.utilization_precise, Some(42.7));
    let seven = parsed
        .rate_limits
        .iter()
        .find(|(k, _)| k == "sevenDay")
        .unwrap();
    assert_eq!(seven.1.utilization_precise, Some(79.8));
    assert_eq!(parsed.model_scoped[0].utilization_precise, Some(14.6));
}

// ---- Headless GPUI view tests (macOS CoreText) -----------------------------

#[cfg(target_os = "macos")]
mod views {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use claudius_a11y::{Role, probe};
    use claudius_gpui_theme::ThemeName;
    use claudius_overlays::cost::{CostFacts, PlanRateLimits, PlanUsageWindow};
    use claudius_overlays::data::Reply;
    use claudius_overlays::fixture::ContextReply;
    use claudius_overlays::{
        ContextOverlayView, CostOverlayView, DiffOverlayView, FixtureOverlayData, StatusEvent,
        StatusOverlayView,
    };
    use gpui::{TestAppContext, TestDispatcher, VisualTestContext, px, size};
    use gpui_apple::AppleTextSystem;

    use super::*;

    fn app() -> TestAppContext {
        let app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        app.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
            claudius_overlays::bind(cx);
        });
        app
    }

    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    }

    #[test]
    fn diff_overlay_view_renders_repo_tabs_switches_and_recovers_from_404() {
        let mut app = app();
        let fx = Arc::new(FixtureOverlayData::demo());
        fx.set_git_repos(Ok(Reply::json_ok(&json!({
            "repos": [
                { "id": "primary", "label": "main-repo", "source": "primary" },
                { "id": "root:0", "label": "extra-repo", "source": "settings" }
            ]
        }))));
        fx.set_git_status(
            None,
            Ok(Reply::json_ok(&json!({
                "isRepo": true,
                "files": [{ "path": "src/main.rs", "index": " ", "worktree": "M", "untracked": false }]
            }))),
        );
        fx.set_git_status(
            Some("root:0"),
            Ok(Reply::json_ok(&json!({
                "isRepo": true,
                "files": [{ "path": "README.md", "index": "M", "worktree": " ", "untracked": false }]
            }))),
        );
        fx.set_git_diff(
            Some("root:0"),
            "README.md",
            Ok(Reply::json_ok(
                &json!({ "diff": "+hello", "binary": false }),
            )),
        );

        let data = fx.clone();
        let (view, cx) = app.add_window_view(move |_, cx| {
            DiffOverlayView::with_data(
                Some("w1".into()),
                "0:0",
                None,
                Some(data),
                ThemeName::Dark,
                cx,
            )
        });
        cx.simulate_resize(size(px(1200.), px(800.)));
        settle(cx);

        assert!(cx.debug_bounds("diff-repo-tabs").is_some());
        assert!(cx.debug_bounds("diff-repo-tab-primary").is_some());
        assert!(cx.debug_bounds("diff-repo-tab-root:0").is_some());

        // Switch to second repo tab.
        view.update(cx, |v, cx| v.pick_repo("root:0", cx));
        settle(cx);
        cx.read(|cx| {
            let m = view.read(cx).model();
            assert_eq!(m.active_repo_id(), Some("root:0"));
            assert_eq!(m.rows().len(), 1);
            assert_eq!(m.rows()[0].path, "README.md");
        });

        // Simulate stale-tab 404: retire "root:0", trigger refresh, recover to primary.
        fx.set_git_repos(Ok(Reply::json_ok(&json!({
            "repos": [{ "id": "primary", "label": "main-repo", "source": "primary" }]
        }))));
        fx.set_git_status(
            Some("root:0"),
            Ok(Reply {
                status: 404,
                body: r#"{"error":"repo not found"}"#.into(),
            }),
        );
        view.update(cx, |v, cx| v.set_refresh_token("1:0", cx));
        settle(cx);
        cx.read(|cx| {
            let m = view.read(cx).model();
            assert_eq!(m.picked_repo, None);
            assert_eq!(m.active_repo_id(), Some("primary"));
            assert!(!m.show_repo_strip());
        });
    }

    /// GF126: many repos' tabs scroll sideways, by the wheel and by Tab.
    #[test]
    fn a_long_repo_strip_scrolls() {
        let mut app = app();
        probe::enable();
        let fx = Arc::new(FixtureOverlayData::demo());
        let repos: Vec<_> = (0..20)
            .map(|i| json!({ "id": format!("r{i}"), "label": format!("a-long-repository-{i}"), "source": "nested" }))
            .collect();
        fx.set_git_repos(Ok(Reply::json_ok(&json!({ "repos": repos }))));
        // A window as the app's, where Tab moves the focus.
        let (window, view) = app
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, |_, cx| {
                    let data = Some(fx as Arc<dyn claudius_overlays::data::OverlayData>);
                    let ws = Some("w1".into());
                    gpui::AppContext::new(cx, |cx| {
                        DiffOverlayView::with_data(ws, "0:0", None, data, ThemeName::Dark, cx)
                    })
                })
            })
            .unwrap();
        let cx = &mut VisualTestContext::from_window(window, &app);
        cx.simulate_resize(size(px(1200.), px(800.)));
        settle(cx);
        let tabs = cx.update(|window, _| probe::find(window, "diff-repo-tabs"));
        let tabs = tabs.unwrap();
        assert_eq!(
            (tabs.role(), tabs.name()),
            (Some(Role::TabList), Some("Repositories"))
        );
        let strip = cx.debug_bounds("diff-repo-strip").unwrap();
        let last = |cx: &mut VisualTestContext| cx.debug_bounds("diff-repo-tab-r19").unwrap();
        assert!(last(cx).left() > strip.right());
        let wheel = |cx: &mut VisualTestContext, x: f32| {
            cx.simulate_event(gpui::ScrollEvent {
                position: strip.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(x), px(0.))),
                ..Default::default()
            });
            settle(cx);
        };
        wheel(cx, -9000.);
        assert!(last(cx).right() <= strip.right());
        let at = last(cx).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        settle(cx);
        let active = cx.read(|cx| view.read(cx).model().active_repo_id().map(str::to_owned));
        assert_eq!(active.as_deref(), Some("r19"));

        wheel(cx, 9000.);
        assert!(last(cx).left() > strip.right());
        for _ in 0..40 {
            cx.simulate_keystrokes("tab");
            // The strip follows on the key's release.
            let keystroke = gpui::Keystroke::parse("tab").unwrap();
            cx.simulate_event(gpui::KeyUpEvent { keystroke });
            settle(cx);
            if last(cx).right() <= strip.right() {
                return;
            }
        }
        panic!("Tab never showed the last repo");
    }

    #[test]
    fn context_overlay_view_renders_buffer_segment_and_kind_badges() {
        let mut app = app();
        let fx = Arc::new(FixtureOverlayData::new(ContextReply::Json(json!({
            "categories": [
                { "id": "messages", "name": "Messages", "tokens": 40_000, "color": "claude", "kind": "used" },
                { "id": "mcp_tools_deferred", "name": "Deferred MCP tools", "tokens": 5_000, "color": "inactive", "kind": "deferred" },
                { "id": "autocompact_buffer", "name": "Autocompact buffer", "tokens": 33_000, "color": "inactive", "kind": "buffer" },
                { "id": "free_space", "name": "Free space", "tokens": 127_000, "color": "promptBorder", "kind": "free" }
            ],
            "totalTokens": 40_000,
            "maxTokens": 200_000,
            "rawMaxTokens": 200_000,
            "percentage": 20,
            "model": "claude-opus-5-5",
            "mcpTools": [
                { "name": "search", "serverName": "linear", "tokens": 1000, "isLoaded": false }
            ]
        }))));
        let (_view, cx) = app.add_window_view(move |_, cx| {
            ContextOverlayView::new(Some("s1".into()), Some(fx), ThemeName::Dark, cx)
        });
        cx.simulate_resize(size(px(1000.), px(800.)));
        settle(cx);

        assert!(cx.debug_bounds("context-bar-buffer").is_some());
        assert!(cx.debug_bounds("context-bar-buffer-label").is_some());
        assert!(cx.debug_bounds("context-category-kind").is_some());
    }

    #[test]
    fn status_overlay_view_fetches_problems_notices_and_plan_mode_model() {
        let mut app = app();
        let fx = Arc::new(FixtureOverlayData::demo());
        fx.set_doctor_files(Ok(Reply::json_ok(&json!({
            "problems": [
                { "kind": "agent", "reason": "bad frontmatter" },
                { "kind": "telemetry", "reason": "OTEL exporter has no endpoint" }
            ]
        }))));
        fx.set_session_models(Ok(Reply::json_ok(&json!({
            "models": [{ "value": "opus", "resolvedModel": "claude-opus-5-5" }]
        }))));
        let facts = StatusFacts {
            session_id: Some("s1".into()),
            model: Some("opusplan".into()),
            permission_mode: "plan".into(),
            ready: true,
            ..StatusFacts::default()
        };
        let events: Rc<RefCell<Vec<StatusEvent>>> = Rc::new(RefCell::new(Vec::new()));
        let events_sub = events.clone();
        let (view, cx) = app.add_window_view(move |window, cx| {
            StatusOverlayView::with_data(facts, Some(fx), ThemeName::Dark, window, cx)
        });
        cx.update(|_, cx| {
            cx.subscribe(&view, move |_, e: &StatusEvent, _| {
                events_sub.borrow_mut().push(e.clone());
            })
            .detach();
        });
        cx.simulate_resize(size(px(900.), px(700.)));
        settle(cx);

        assert!(cx.debug_bounds("status-plan-mode-model").is_some());
        assert!(cx.debug_bounds("status-problems").is_some());
        assert!(cx.debug_bounds("status-problems-link").is_some());
        assert!(cx.debug_bounds("status-notice").is_some());
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(
                v.plan_note().as_deref(),
                Some("Opus 5.5 in plan mode, up to 200k tokens")
            );
            assert_eq!(v.problems().unwrap().count, 2);
            assert_eq!(
                v.problems().unwrap().notices,
                ["OTEL exporter has no endpoint"]
            );
        });

        view.update(cx, |v, cx| v.open_doctor(cx));
        settle(cx);
        assert_eq!(
            *events.borrow(),
            [StatusEvent::Navigate(DOCTOR_CONFIG_FILES_HREF.to_owned())]
        );
    }

    /// cc-parity-2.1.355-memory-limit.spec.ts: the card counts both
    /// projects' MEMORY.md problems and shows this session's own line,
    /// muted, under the count; a chat in the other workspace shows the
    /// other's.
    #[test]
    fn cc_parity_2_1_355_status_shows_this_project_s_memory_limit_only() {
        let mut app = app();
        let fx = Arc::new(FixtureOverlayData::demo());
        fx.set_doctor_files(Ok(Reply::json_ok(&memory_limit_problems())));
        let facts = StatusFacts {
            session_id: Some("s1".into()),
            cwd: Some(MEMORY_CWD.into()),
            workspace_id: Some("ws-this".into()),
            ready: true,
            ..StatusFacts::default()
        };
        let (view, cx) = app.add_window_view(move |window, cx| {
            StatusOverlayView::with_data(facts, Some(fx), ThemeName::Dark, window, cx)
        });
        cx.simulate_resize(size(px(900.), px(700.)));
        settle(cx);

        assert!(cx.debug_bounds("status-problems").is_some());
        let line = cx
            .debug_bounds("status-memory-limit")
            .expect("own MEMORY.md line drawn");
        assert!(cx.debug_bounds("status-memory-limit-1").is_none());
        assert!(cx.debug_bounds("status-notice").is_none());
        // `mt-1 block`: its own line under the count and link.
        let link = cx.debug_bounds("status-problems-link").unwrap();
        assert!(line.origin.y >= link.origin.y + link.size.height + px(4.) - px(0.5));
        let rows = view.read_with(cx, |v, _| {
            claudius_overlays::status::rows_with_extras(v.facts(), v.problems(), None)
        });
        assert_eq!(
            rows.last().unwrap().value,
            StatusValue::Problems {
                count: 2,
                notices: Vec::new(),
                memory: vec![MEMORY_OWN_REASON.into()],
            }
        );

        // The other workspace's chat (same fetch): the other line.
        view.update(cx, |v, cx| {
            let mut f = v.facts().clone();
            f.workspace_id = Some("ws-other".into());
            v.set_facts(f, cx);
        });
        settle(cx);
        assert!(cx.debug_bounds("status-memory-limit").is_some());
        let rows = view.read_with(cx, |v, _| {
            claudius_overlays::status::rows_with_extras(v.facts(), v.problems(), None)
        });
        assert_eq!(
            rows.last().unwrap().value,
            StatusValue::Problems {
                count: 2,
                notices: Vec::new(),
                memory: vec![MEMORY_OTHER_REASON.into()],
            }
        );

        // A workspace with no over-limit MEMORY.md: the count only.
        view.update(cx, |v, cx| {
            let mut f = v.facts().clone();
            f.workspace_id = Some("ws-none".into());
            v.set_facts(f, cx);
        });
        settle(cx);
        assert!(cx.debug_bounds("status-problems").is_some());
        assert!(cx.debug_bounds("status-memory-limit").is_none());
    }

    #[test]
    fn cost_overlay_view_renders_precise_utilization() {
        let mut app = app();
        let facts = CostFacts {
            plan_usage: Some(PlanRateLimits {
                subscription_type: Some("max".into()),
                rate_limits_available: true,
                rate_limits: vec![(
                    "fiveHour".into(),
                    PlanUsageWindow {
                        utilization: Some(42.0),
                        utilization_precise: Some(42.7),
                        resets_at: None,
                    },
                )],
                ..Default::default()
            }),
            ..Default::default()
        };
        let (_view, cx) = app.add_window_view(move |window, cx| {
            CostOverlayView::new(facts, None, ThemeName::Dark, window, cx)
        });
        cx.simulate_resize(size(px(900.), px(700.)));
        settle(cx);
        assert!(cx.debug_bounds("plan-usage-window-fiveHour").is_some());
    }
}

/// GF513: a chat with a folder of its own sees the changes there first, and
/// the workspace's own on their tab.
#[test]
fn diff_of_a_chat_in_a_worktree_shows_its_folder() {
    let (mut m, _) = DiffModel::open(Some("w1".into()), "0:0");
    let next = m.of_chat("chat_s1".into());
    let status = |repo: &str, generation| Fetch::Status {
        ws: "w1".into(),
        repo: Some(repo.into()),
        generation,
    };
    assert_eq!(next, [status("chat_s1", 2)]);
    m.repos_settled(1, Ok(Some(vec![repo("primary", "w", "primary")])));
    let tabs: Vec<&str> = m.repos.iter().flatten().map(|r| &*r.id).collect();
    assert_eq!(tabs, ["chat_s1", "primary"]);
    assert_eq!(m.active_repo_id(), Some("chat_s1"));
    assert!(m.show_repo_strip());
    assert_eq!(m.pick_repo("primary"), [status("primary", 3)]);

    // The server doesn't have it: the workspace's own are shown.
    m.pick_repo("chat_s1");
    let gone = Err("repository not found".into());
    m.status_settled_with_http(4, 5., gone, Some(404));
    let next = m.repos_settled(2, Ok(Some(vec![repo("primary", "w", "primary")])));
    let own = Fetch::Status {
        ws: "w1".into(),
        repo: None,
        generation: 5,
    };
    assert_eq!(next, [own]);
}
