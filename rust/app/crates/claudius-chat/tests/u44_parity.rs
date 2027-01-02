//! U44 parity tests (CC 2.1.327–2.1.348): markdown & text rendering, chat file
//! links, tool rows & workflow cards, transcript search in Edit/Write, spinner
//! verbs & usage-limit wait, rate-limit usage-credits copy, and rewind files.

use std::sync::Arc;

use claudius_chat::cards::{CallMain, Card, FileLink, schedule_action_label};
use claudius_chat::message_actions::{
    REWIND_CLIENT_TIMEOUT_MS, RewindPhase, RewindResult, SkillBgPhase, background_task_reply,
    background_task_request, done_note, done_phase, failed_backup_done_warning,
    failed_backup_preview_note, rewind_timeout_message, skipped_warning,
};
use claudius_chat::prepass::{
    escape_single_tildes, is_markdown_too_costly, is_markdown_too_deep, keep_literal_underscores,
};
use claudius_chat::rate_limit::{
    CtaKind, ExtraUsage, HitTitle, Levers, details, extra_usage_state, hit_panel,
    overage_disabled_copy,
};
use claudius_chat::rows::{AssistantBlock, Row, UserSegment, ViewOptions, rows as chat_rows};
use claudius_chat::spinner::{
    describe_api_retry_at, describe_usage_limit_wait_in, normalize_spinner_verbs, pick_spinner_verb,
};
use claudius_chat::text::{Segment, bash_segments};
use claudius_chat::tool_text::{
    PathWithLine, can_resume_workflow, files_href_at, is_local_file_ref,
    link_href_workspace_target, parse_line_suffix, parse_workflow_launch, resume_workflow_draft,
    to_workspace_relative_in, tool_input_matches, tool_input_text_fields,
};
use claudius_chat::view::TOO_COSTLY_NOTE;
use claudius_client::api_retry::{ApiRetryState, ApiRetryUsageLimit};
use claudius_client::effect::FetchOutcome;
use claudius_client::link_cwd::CwdMarker;
use claudius_client::shared::WebFetchOutcomeKind;
use claudius_client::state::ChatState;
use claudius_client::task_status::TaskInfo;
use claudius_client::{
    DisplayBlock, DisplayMessage, RateLimitHit, RateLimitInfo, Role, ToolProgressInfo, ToolResult,
    WebFetchStatus,
};
use serde_json::json;

fn make_msg(uuid: &str, role: Role, blocks: Vec<DisplayBlock>) -> Arc<DisplayMessage> {
    let mut m: DisplayMessage = serde_json::from_value(json!({
        "uuid": uuid,
        "role": match role { Role::User => "user", Role::Assistant => "assistant" },
        "blocks": []
    }))
    .unwrap();
    m.blocks = blocks;
    Arc::new(m)
}

fn assistant_with_blocks(blocks: Vec<DisplayBlock>) -> ChatState {
    let mut s = ChatState::new("tab-1");
    s.messages.push(make_msg("a1", Role::Assistant, blocks));
    s
}

fn tool_block(
    id: &str,
    name: &str,
    input: serde_json::Value,
    result: Option<ToolResult>,
) -> DisplayBlock {
    DisplayBlock::ToolUse {
        id: id.into(),
        name: name.into(),
        input,
        result,
        started_at: Some(1_000.0),
    }
}

fn ok_result(content: &str) -> ToolResult {
    ToolResult {
        content: content.into(),
        is_error: Some(false),
        staged: None,
        detached: None,
        not_run: None,
        rejected: None,
        fetch_status: None,
        found: None,
    }
}

// ── Area 1: Markdown & text rendering ───────────────────────────────────────

#[test]
fn u44_area1_markdown_single_tilde_underscores_costly_and_bash_ansi() {
    // e7c860bd: single tilde is not strikethrough; double tilde stays strikethrough.
    let single = escape_single_tildes("3~5 days … 7~10 days", false);
    assert_eq!(single, r"3\~5 days … 7\~10 days");
    let md = claudius_chat::markdown_a11y::parse("3~5 days … 7~10 days").unwrap();
    let dbg = format!("{md:?}");
    assert!(
        !dbg.contains("Delete"),
        "single tilde must not strike through: {dbg}"
    );
    let struck = claudius_chat::markdown_a11y::parse("~~gone~~").unwrap();
    let struck_dbg = format!("{struck:?}");
    assert!(
        struck_dbg.contains("Delete"),
        "double tilde must strike through: {struck_dbg}"
    );

    // 2e2ebc8b / 16c3991d: literal underscores in filenames & URL link labels.
    assert_eq!(
        keep_literal_underscores("See [__init__.py](https://example.com/__init__.py)", false),
        r"See [\_\_init\_\_.py](https://example.com/__init__.py)"
    );
    let s = assistant_with_blocks(vec![DisplayBlock::Text {
        text: "Check src/__tests__/a.ts and 3~5 days".into(),
    }]);
    let t = chat_rows(&s, &ViewOptions::default());
    let Row::Assistant(a) = &t.rows[0] else {
        panic!("expected assistant row");
    };
    let AssistantBlock::Text { text, too_deep, .. } = &a.blocks[0] else {
        panic!("expected text block");
    };
    assert!(!too_deep);
    assert!(text.contains(r"src/\_\_tests\_\_/a.ts"));
    assert!(text.contains(r"3\~5 days"));

    // 6f97dbb9: costly markdown falls back to plain text without nesting.
    let dense = "*_".repeat(800);
    assert!(!is_markdown_too_deep(&dense));
    assert!(is_markdown_too_costly(&dense));
    let s = assistant_with_blocks(vec![DisplayBlock::Text {
        text: dense.clone(),
    }]);
    let t = chat_rows(&s, &ViewOptions::default());
    let Row::Assistant(a) = &t.rows[0] else {
        panic!("expected assistant row");
    };
    let AssistantBlock::Text { text, too_deep, .. } = &a.blocks[0] else {
        panic!("expected text block");
    };
    assert!(*too_deep);
    assert_eq!(text.as_ref(), dense);
    assert_eq!(
        TOO_COSTLY_NOTE,
        "Shown as plain text: this message is too long and irregular to format quickly."
    );

    // 2589f33e: strip ANSI from ! bash output.
    let segs = bash_segments(
        "<bash-input>git status</bash-input>\n<bash-stdout>\u{1b}[32mclean\u{1b}[0m</bash-stdout><bash-stderr>\u{1b}[31mwarn\u{1b}[m</bash-stderr>",
    );
    assert_eq!(
        segs,
        vec![Segment::Bash {
            command: "git status".into(),
            stdout: "clean".into(),
            stderr: "warn".into(),
        }]
    );
}

// ── Area 2: Chat file links ─────────────────────────────────────────────────

#[test]
fn u44_area2_file_links_lines_extensionless_and_agent_cwd() {
    // 9e8c2cdd / 40a12760: parseLineSuffix handles :N, :N:C, :N-M, #LN, #LNCM, #LN-LM.
    assert_eq!(
        parse_line_suffix("src/a.ts:42"),
        PathWithLine {
            path: "src/a.ts".into(),
            line: Some(42),
            col: None,
        }
    );
    assert_eq!(
        parse_line_suffix("src/a.ts:42:7"),
        PathWithLine {
            path: "src/a.ts".into(),
            line: Some(42),
            col: Some(7),
        }
    );
    assert_eq!(
        parse_line_suffix("src/a.ts:42-50"),
        PathWithLine {
            path: "src/a.ts".into(),
            line: Some(42),
            col: None,
        }
    );
    assert_eq!(
        parse_line_suffix("src/a.ts#L10-L20"),
        PathWithLine {
            path: "src/a.ts".into(),
            line: Some(10),
            col: None,
        }
    );
    assert_eq!(
        parse_line_suffix("src/a.ts:0"),
        PathWithLine {
            path: "src/a.ts".into(),
            line: None,
            col: None,
        }
    );

    // 26e99ee3: extensionless files and folders resolve without 404.
    assert_eq!(
        link_href_workspace_target("Makefile", "/repo", None),
        Some(PathWithLine {
            path: "Makefile".into(),
            line: None,
            col: None,
        })
    );
    assert_eq!(
        link_href_workspace_target("./LICENSE:3", "/repo", None),
        Some(PathWithLine {
            path: "LICENSE".into(),
            line: Some(3),
            col: None,
        })
    );
    assert_eq!(
        link_href_workspace_target("src/lib/", "/repo", None),
        Some(PathWithLine {
            path: "src/lib".into(),
            line: None,
            col: None,
        })
    );
    assert_eq!(
        link_href_workspace_target("https://example.com", "/repo", None),
        None
    );
    assert_eq!(
        link_href_workspace_target("README#install", "/repo", None),
        None
    );
    assert!(is_local_file_ref("file:///etc/passwd"));

    // 3025f521: resolve relative paths against agent_cwd.
    assert_eq!(
        to_workspace_relative_in("index.ts", "/repo", Some("/repo/packages/web")),
        Some("packages/web/index.ts".into())
    );
    assert_eq!(
        to_workspace_relative_in("../shared/x.ts", "/repo", Some("/repo/packages/web")),
        Some("packages/shared/x.ts".into())
    );
    assert_eq!(
        to_workspace_relative_in("../../../etc/passwd", "/repo", Some("/repo/packages/web")),
        None
    );

    // 40a12760: Read carries &line=N; Grep skips offset.
    assert_eq!(
        files_href_at("ws1", "packages/web/index.ts", Some(42)),
        "/ws1/files?path=packages%2Fweb%2Findex.ts&line=42"
    );
    let mut s = assistant_with_blocks(vec![
        tool_block(
            "t1",
            "Read",
            json!({"file_path": "index.ts", "offset": 42}),
            None,
        ),
        tool_block(
            "t2",
            "Grep",
            json!({"path": "index.ts", "offset": 42}),
            None,
        ),
    ]);
    // U21p11a: Claude's own `cd` (a marker; anchored on no message, it
    // applies from the start) moves the folder a row's paths resolve
    // against, as `MessageList` hands each row's `FileLinkProvider` its
    // `agentCwd`; the live `agentCwd` (a worktree switch) moves none.
    s.agent_cwd = Some(json!("/repo/elsewhere"));
    s.cwd_markers.push(CwdMarker {
        after_uuid: None,
        cwd: Some(json!("/repo/packages/web")),
    });
    let opts = ViewOptions {
        file_link: Some(FileLink {
            workspace_id: "ws1".into(),
            cwd: "/repo".into(),
        }),
        ..Default::default()
    };
    let t = chat_rows(&s, &opts);
    let Row::Assistant(a) = &t.rows[0] else {
        panic!("expected assistant row");
    };
    let AssistantBlock::Tool(read_row) = &a.blocks[0] else {
        panic!("expected Read tool");
    };
    let Card::Call(read_card) = &read_row.card else {
        panic!("expected Call");
    };
    assert_eq!(
        read_card
            .path
            .as_ref()
            .unwrap()
            .files
            .as_ref()
            .unwrap()
            .href,
        "/ws1/files?path=packages%2Fweb%2Findex.ts&line=42"
    );
    let AssistantBlock::Tool(grep_row) = &a.blocks[1] else {
        panic!("expected Grep tool");
    };
    let Card::Call(grep_card) = &grep_row.card else {
        panic!("expected Call");
    };
    assert_eq!(
        grep_card
            .path
            .as_ref()
            .unwrap()
            .files
            .as_ref()
            .unwrap()
            .href,
        "/ws1/files?path=packages%2Fweb%2Findex.ts"
    );
}

// ── Area 3: Tool rows & workflow cards ──────────────────────────────────────

#[test]
fn u44_area3_skill_bg_workflow_resume_progress_webfetch_and_cloud_schedule() {
    // cea8b22d: cloud scheduled task wording.
    assert_eq!(schedule_action_label("list"), "List cloud scheduled tasks");
    assert_eq!(schedule_action_label("get"), "Get cloud scheduled task");
    assert_eq!(
        schedule_action_label("create"),
        "Create cloud scheduled task"
    );
    assert_eq!(
        schedule_action_label("update"),
        "Update cloud scheduled task"
    );

    // 44730521 / 1008c911 / 7576eb38: running Skill row + tool_progress description + ack.
    let mut s = assistant_with_blocks(vec![
        tool_block("skill-1", "Skill", json!({"skill": "deploy"}), None),
        tool_block(
            "skill-2",
            "Skill",
            json!({"skill": "lint"}),
            Some(ok_result(
                "Skill \"lint\" launched (forked execution, running in the background).",
            )),
        ),
        tool_block(
            "wf-1",
            "WebFetch",
            json!({"url": "https://example.com"}),
            Some(ToolResult {
                fetch_status: Some(WebFetchStatus {
                    code: 404.0,
                    code_text: "Not Found".into(),
                }),
                ..ok_result("Failed with HTTP 404")
            }),
        ),
        tool_block(
            "wf-2",
            "WebFetch",
            json!({"url": "https://example.com"}),
            Some(ToolResult {
                fetch_status: Some(WebFetchStatus {
                    code: 301.0,
                    code_text: "Moved Permanently".into(),
                }),
                ..ok_result("Redirected to another host")
            }),
        ),
        tool_block(
            "wf-ok",
            "WebFetch",
            json!({"url": "https://example.com"}),
            Some(ok_result("Hello world")),
        ),
    ]);
    s.pending = true;
    s.tool_progress.insert(
        "skill-1".into(),
        ToolProgressInfo {
            tool_use_id: "skill-1".into(),
            tool_name: "Skill".into(),
            elapsed_seconds: Some(3.0),
            parent_tool_use_id: None,
            description: Some("Deploying release".into()),
            subagent_type: None,
            subagent_retry: None,
        },
    );
    let t = chat_rows(&s, &ViewOptions::default());
    let Row::Assistant(a) = &t.rows[0] else {
        panic!("expected assistant");
    };
    let card_at = |i: usize| match &a.blocks[i] {
        AssistantBlock::Tool(r) => match &r.card {
            Card::Call(c) => c,
            _ => panic!("expected Call"),
        },
        _ => panic!("expected Tool"),
    };
    assert!(card_at(0).can_run_in_background);
    assert_eq!(card_at(0).tool_use_id.as_deref(), Some("skill-1"));
    assert_eq!(
        card_at(0).progress_description.as_deref(),
        Some("Deploying release")
    );
    assert!(
        card_at(1).skill_backgrounded,
        "forked skill ack sets the badge"
    );
    assert_eq!(
        card_at(2).fetch_outcome.as_ref().unwrap().kind,
        WebFetchOutcomeKind::HttpError
    );
    assert_eq!(
        card_at(3).fetch_outcome.as_ref().unwrap().kind,
        WebFetchOutcomeKind::Redirect
    );
    assert!(card_at(4).fetch_outcome.is_none());

    // background_task_request & reply
    let req = background_task_request("sess-1", "skill-1");
    assert_eq!(req.url, "/api/sessions/sess-1/background-task");
    assert_eq!(
        background_task_reply(&FetchOutcome::Response {
            status: 200,
            body: r#"{"backgrounded":true}"#.into(),
        }),
        SkillBgPhase::Moved
    );
    assert_eq!(
        background_task_reply(&FetchOutcome::Response {
            status: 200,
            body: r#"{"backgrounded":false}"#.into(),
        }),
        SkillBgPhase::Refused
    );
    assert_eq!(
        background_task_reply(&FetchOutcome::Response {
            status: 500,
            body: "err".into(),
        }),
        SkillBgPhase::Failed
    );

    // 3592f17a / 47f7ecb9: Workflow launch parsing & Resume draft.
    let ack = "Workflow launched in background. Task ID: w1\nTranscript dir: /tmp/t\nScript file: /tmp/s.js\nRun ID: wf_abc123\n";
    let launch = parse_workflow_launch(Some(ack));
    assert_eq!(launch.run_id.as_deref(), Some("wf_abc123"));
    assert_eq!(launch.script_path.as_deref(), Some("/tmp/s.js"));
    assert_eq!(launch.transcript_dir.as_deref(), Some("/tmp/t"));
    assert!(can_resume_workflow(
        "failed",
        Some("wf_abc123"),
        Some("local_workflow")
    ));
    assert!(!can_resume_workflow(
        "completed",
        Some("wf_abc123"),
        Some("local_workflow")
    ));
    assert!(!can_resume_workflow(
        "failed",
        Some("wf_abc123"),
        Some("remote_agent")
    ));
    assert_eq!(
        resume_workflow_draft("wf_abc123", Some("/tmp/s.js")),
        r#"Resume workflow run wf_abc123 with the Workflow tool (resumeFromRunId: "wf_abc123", scriptPath: "/tmp/s.js"); agents that already finished replay from cache."#
    );

    let mut ws = assistant_with_blocks(vec![tool_block(
        "w-tool",
        "Workflow",
        json!({"name": "audit"}),
        Some(ok_result(ack)),
    )]);
    let mut task = TaskInfo::new("w1", "audit", "failed");
    task.tool_use_id = Some("w-tool".into());
    ws.tasks.insert("w1".into(), task);
    let wt = chat_rows(&ws, &ViewOptions::default());
    let Row::Assistant(wa) = &wt.rows[0] else {
        panic!("expected assistant");
    };
    let AssistantBlock::Tool(wrow) = &wa.blocks[0] else {
        panic!("expected tool");
    };
    let Card::Workflow(wcard) = &wrow.card else {
        panic!("expected WorkflowCard");
    };
    assert_eq!(wcard.run_id.as_deref(), Some("wf_abc123"));
    assert!(wcard.resume_draft.as_deref().unwrap().contains("wf_abc123"));
}

// ── Area 4: Transcript search in Edit/Write ─────────────────────────────────

#[test]
fn u44_area4_transcript_search_opens_matching_edit_and_write_cards() {
    let edit_input = json!({
        "file_path": "/repo/a.rs",
        "old_string": "let foo = 1;",
        "new_string": "let needle_value = 2;"
    });
    assert_eq!(tool_input_text_fields("Edit", &edit_input).len(), 2);
    assert!(tool_input_matches(
        "Edit",
        &edit_input,
        "NEEDLE_VALUE",
        false
    ));
    assert!(!tool_input_matches(
        "Edit",
        &edit_input,
        "NEEDLE_VALUE",
        true
    ));

    let s = assistant_with_blocks(vec![tool_block("e1", "Edit", edit_input, None)]);
    // Default: collapsed.
    let closed = chat_rows(&s, &ViewOptions::default());
    let get_card = |t: &claudius_chat::rows::Transcript| match &t.rows[0] {
        Row::Assistant(a) => match &a.blocks[0] {
            AssistantBlock::Tool(r) => match &r.card {
                Card::Call(c) => c.clone(),
                _ => panic!(),
            },
            _ => panic!(),
        },
        _ => panic!(),
    };
    assert!(!get_card(&closed).open);

    // Active find query matching new_string: opens and surfaces plain-text fields.
    let mut opts = ViewOptions {
        find_query: Some(("needle_value".into(), false)),
        ..Default::default()
    };
    let opened = chat_rows(&s, &opts);
    let c = get_card(&opened);
    assert!(c.open);
    let CallMain::Input {
        text_fields,
        has_rest_json,
        ..
    } = &c.body.unwrap().main
    else {
        panic!("expected CallMain::Input");
    };
    assert_eq!(text_fields.len(), 2);
    assert_eq!(text_fields[1].text, "let needle_value = 2;");
    assert!(*has_rest_json);

    // Clearing find query closes it again.
    opts.find_query = None;
    let reclosed = chat_rows(&s, &opts);
    assert!(!get_card(&reclosed).open);
}

// ── Area 5: Spinner, retry, notices & panels ────────────────────────────────

#[test]
fn u44_area5_spinner_verbs_retry_usage_limit_and_credits_panels() {
    // f150d78b: spinnerVerbs replace & append.
    let replace =
        normalize_spinner_verbs(&json!({"mode": "replace", "verbs": [" Brewing ", ""]})).unwrap();
    assert!(!replace.include_default);
    assert_eq!(pick_spinner_verb(Some(&replace), 0.9), Some("Brewing"));
    let append = normalize_spinner_verbs(&json!({"mode": "append", "verbs": ["Brewing"]})).unwrap();
    assert!(append.include_default);
    assert_eq!(pick_spinner_verb(Some(&append), 0.0), Some("Brewing"));
    assert_eq!(pick_spinner_verb(Some(&append), 0.9), None);
    let two = normalize_spinner_verbs(
        &json!({"mode": "append", "verbs": [" Pondering ", "", "Brewing"]}),
    )
    .unwrap();
    assert_eq!(pick_spinner_verb(Some(&two), 0.0), Some("Pondering"));
    assert_eq!(pick_spinner_verb(Some(&two), 0.5), Some("Brewing"));
    assert_eq!(pick_spinner_verb(Some(&two), 0.9), None);

    // cbd2609c: api_retry usage_limit wait.
    let ul = ApiRetryUsageLimit {
        rate_limit_type: Some("five_hour".into()),
        resets_at: 1_700_003_600.0,
    };
    let msg = describe_usage_limit_wait_in(&ul, 1_700_000_000_000.0, &chrono::Utc);
    assert!(msg.contains("5-hour usage limit"), "got: {msg}");
    assert!(msg.contains("~1h 0m"), "got: {msg}");
    assert!(msg.contains("Claude will retry automatically."));
    let retry = ApiRetryState {
        attempt: 1.0,
        max_retries: 5.0,
        retry_delay_ms: 60_000.0,
        error_status: Some(429.0),
        error: "rate_limit".into(),
        no_response: None,
        usage_limit: Some(ul),
    };
    let desc = describe_api_retry_at(&retry, 1_700_000_000_000.0);
    assert!(!desc.show_status_link);
    assert!(desc.message.contains("5-hour usage limit"));

    // bdbca4b2: credits_exhausted panel copy.
    let mut hit = RateLimitHit {
        rate_limit_type: None,
        resets_at: None,
        fallback_model: None,
        subscription_type: None,
        error_code: None,
        can_user_purchase_credits: None,
        has_chargeable_saved_payment_method: None,
        limit_scope: None,
        model_needs_credits: None,
        credits_exhausted: Some(true),
    };
    let panel = hit_panel(&hit, 1_700_000_000_000.0, false, |_| None);
    assert_eq!(panel.title, HitTitle::CreditsExhausted);
    assert_eq!(panel.next.cta, Some(CtaKind::CreditsExhausted));
    hit.can_user_purchase_credits = Some(false);
    let admin_panel = hit_panel(&hit, 1_700_000_000_000.0, false, |_| None);
    assert_eq!(admin_panel.next.cta, Some(CtaKind::ContactAdminCredits));

    // 7a4e6cfb: used_up + org_level_disabled_until + on_usage_credits.
    assert_eq!(
        overage_disabled_copy("org_level_disabled_until"),
        Some("Your org's monthly usage-credit limit is reached for this period.")
    );
    let mut info = RateLimitInfo {
        status: Some("allowed_warning".into()),
        overage_disabled_reason: Some("org_level_disabled_until".into()),
        ..Default::default()
    };
    assert_eq!(extra_usage_state(&info), Some(ExtraUsage::UsedUp));
    info.status = Some("rejected".into());
    info.overage_disabled_reason = None;
    info.is_using_overage = Some(true);
    info.overage_status = Some("allowed".into());
    let d = details(&info, None, 1_700_000_000_000.0, &Levers::default());
    assert!(d.overage.unwrap().on_usage_credits);
    assert_eq!(d.next_steps, None);
}

// ── Area 6: Rewind files ────────────────────────────────────────────────────

#[test]
fn u44_area6_rewind_real_failure_timeout_and_skipped_for_failed_backup() {
    // 1fb203a7: real restore with canRewind: false lands in Error.
    let err_res = RewindResult {
        can_rewind: false,
        error: Some("Permission denied".into()),
        ..Default::default()
    };
    assert_eq!(
        done_phase(Ok(err_res)),
        RewindPhase::Error("Permission denied".into())
    );
    assert_eq!(
        done_phase(Ok(RewindResult::default())),
        RewindPhase::Error("None of the files could be restored.".into())
    );

    // fe5322dc: client timeout backstop & messages.
    assert_eq!(REWIND_CLIENT_TIMEOUT_MS, 45_000);
    assert!(rewind_timeout_message(true).contains("code changes couldn't be checked"));
    assert!(rewind_timeout_message(false).contains("may still be applied"));

    // 94609fb8: skippedForFailedBackup preview & done warnings without double-count.
    let r = RewindResult::from_json(&json!({
        "canRewind": true,
        "filesChanged": [],
        "skippedLinks": 3,
        "skippedForFailedBackup": 2
    }));
    assert_eq!(r.skipped_for_failed_backup, Some(2.0));
    assert!(
        failed_backup_preview_note(&r)
            .unwrap()
            .contains("2 files will be left")
    );
    assert!(
        failed_backup_done_warning(&r)
            .unwrap()
            .contains("2 files left")
    );
    assert!(skipped_warning(&r).unwrap().contains("Skipped 1 file "));
    assert_eq!(done_note(&r), None);

    // When all skippedLinks are from failed backup, skipped_warning is None.
    let only_failed = RewindResult::from_json(&json!({
        "canRewind": true,
        "filesChanged": [],
        "skippedLinks": 1,
        "skippedForFailedBackup": 1
    }));
    assert!(failed_backup_done_warning(&only_failed).is_some());
    assert_eq!(skipped_warning(&only_failed), None);
    assert_eq!(done_note(&only_failed), None);

    // User-segment costly fallback also works cleanly.
    let mut u_state = ChatState::new("tab-1");
    u_state.messages.push(make_msg(
        "u1",
        Role::User,
        vec![DisplayBlock::Text {
            text: "*_".repeat(800),
        }],
    ));
    let ut = chat_rows(&u_state, &ViewOptions::default());
    let Row::User(u) = &ut.rows[0] else {
        panic!("expected user row");
    };
    let UserSegment::Markdown { too_deep, .. } = &u.body[0] else {
        panic!("expected markdown segment");
    };
    assert!(*too_deep);
}
