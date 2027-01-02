//! The Hooks page's rules without GPUI: the event table (the TS's
//! `tests/unit/hook-events.test.ts`), the `onFailure` helpers
//! (`tests/unit/hooks-onfailure-block.test.ts`), a saved handler's line,
//! the counts, the add form's checks and the group it builds, the page
//! model (`useHooks` and page.tsx), and the requests and answer readers.

use claudius_hooks::data::{self, Reply, read_list, read_reply, request};
use claudius_hooks::form::{
    AddForm, MCP_ON_FAILURE_OPTIONS, Method, Select, Stop, Texts, Toggle, is_valid_float,
    parse_args, parse_record, timeout_value,
};
use claudius_hooks::page::{Confirm, HooksPage, Out};
use claudius_hooks::types::{
    self, HOOK_EVENT_NAMES, HOOK_EVENTS, HandlerType, HookCategory, HookOnFailure, IaScope,
    MCP_TOOL_ON_FAILURE_IGNORED_EVENTS, ON_FAILURE_IGNORED_EVENTS, OnFailureIgnored, PieceKind,
    ScopedHooks, SettingsScope, entry_len, handler_blocks_on_failure, handler_continues_on_failure,
    handler_pieces, handler_supports_on_failure, handler_type_allowed, is_legacy_mcp_tool_hook,
    matcher_text, on_failure_block_ignored_reason, on_failure_ignored_events,
    prompt_handler_allowed, react_text, scopes_from_json, slice16,
};
use claudius_transport::Response;
use serde_json::{Value, json};

const CWD: &str = "/w";

// ---- the event table (hook-events.test.ts) ------------------------------------

#[test]
fn hook_events_and_the_engine_names_stay_in_sync() {
    let mut a: Vec<&str> = HOOK_EVENTS.iter().map(|s| s.name).collect();
    let mut b: Vec<&str> = HOOK_EVENT_NAMES.to_vec();
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b);
    for name in claudius_core::hooks::HOOK_EVENT_NAMES {
        assert!(a.contains(&name), "missing core event {name}");
    }
}

#[test]
fn every_category_is_ordered_and_labelled() {
    for s in HOOK_EVENTS {
        assert!(HookCategory::ORDER.contains(&s.category), "{}", s.name);
        assert!(!s.category.label().is_empty());
    }
    let labels: Vec<&str> = HookCategory::ORDER.iter().map(|c| c.label()).collect();
    assert_eq!(
        labels,
        [
            "Tool lifecycle",
            "Permissions",
            "Session lifecycle",
            "User input",
            "Subagents & tasks",
            "Compaction",
            "Model switching",
            "Context & config",
            "Elicitation",
            "Worktrees & files",
            "Other",
        ]
    );
}

#[test]
fn the_sdk_additions_have_their_rows() {
    let spec = |n: &str| types::event_spec(n).unwrap();
    assert_eq!(spec("DirectoryAdded").category, HookCategory::Fs);
    assert!(!spec("DirectoryAdded").description.is_empty());
    assert!(
        spec("PostToolUse")
            .description
            .to_lowercase()
            .contains("classifiercontext")
    );
    assert_eq!(spec("PreModelSwitch").category, HookCategory::Model);
    assert_eq!(spec("PostModelSwitch").category, HookCategory::Model);
    assert!(spec("PreModelSwitch").can_block);
    // SDK 0.3.332 — PreSkillShellCommand.
    assert_eq!(spec("PreSkillShellCommand").category, HookCategory::Tool);
    assert!(spec("PreSkillShellCommand").can_block);
    assert_eq!(
        spec("PreSkillShellCommand").matcher_hint,
        Some("Bash | PowerShell")
    );
    assert!(
        spec("PreSkillShellCommand")
            .description
            .contains("inline shell command")
    );
    // SDK 0.3.335 — Interrupt.
    assert_eq!(spec("Interrupt").category, HookCategory::Session);
    assert!(!spec("Interrupt").can_block);
    assert_eq!(spec("Interrupt").matcher_hint, None);
    assert!(spec("Interrupt").description.contains("Output is ignored."));
    let blocking: Vec<&str> = HOOK_EVENTS
        .iter()
        .filter(|s| s.can_block)
        .map(|s| s.name)
        .collect();
    assert_eq!(
        blocking,
        [
            "PreToolUse",
            "PreSkillShellCommand",
            "PermissionRequest",
            "Stop",
            "UserPromptSubmit",
            "PreCompact",
            "PreModelSwitch"
        ]
    );
    assert_eq!(
        spec("SessionStart").matcher_hint,
        Some("startup | resume | clear | compact | fork")
    );
    assert_eq!(spec("Notification").matcher_hint, None);
    assert_eq!(HOOK_EVENTS[0].name, "PreToolUse");
    assert_eq!(HOOK_EVENTS[34].name, "Notification");
}

#[test]
fn agent_and_prompt_handlers_are_refused_on_disallowed_events() {
    assert!(!types::agent_handler_allowed("PermissionRequest"));
    assert!(!types::agent_handler_allowed("PreSkillShellCommand"));
    assert!(prompt_handler_allowed("PermissionRequest"));
    assert!(!prompt_handler_allowed("PreSkillShellCommand"));
    for e in ["PreToolUse", "SessionStart", "Stop", "Interrupt"] {
        assert!(types::agent_handler_allowed(e));
        assert!(prompt_handler_allowed(e));
    }
    assert!(!handler_type_allowed(
        HandlerType::Agent,
        "PermissionRequest"
    ));
    assert!(handler_type_allowed(
        HandlerType::Prompt,
        "PermissionRequest"
    ));
    assert!(!handler_type_allowed(
        HandlerType::Agent,
        "PreSkillShellCommand"
    ));
    assert!(!handler_type_allowed(
        HandlerType::Prompt,
        "PreSkillShellCommand"
    ));
    for t in [
        HandlerType::Command,
        HandlerType::Http,
        HandlerType::McpTool,
    ] {
        assert!(handler_type_allowed(t, "PermissionRequest"));
        assert!(handler_type_allowed(t, "PreSkillShellCommand"));
    }
    let names = |e: &str| -> Vec<&str> {
        HandlerType::options(e)
            .into_iter()
            .map(HandlerType::as_str)
            .collect()
    };
    assert_eq!(
        names("PreToolUse"),
        ["command", "http", "prompt", "agent", "mcp_tool"]
    );
    assert_eq!(
        names("PermissionRequest"),
        ["command", "http", "prompt", "mcp_tool"]
    );
    assert_eq!(
        names("PreSkillShellCommand"),
        ["command", "http", "mcp_tool"]
    );
    assert_eq!(
        names("Interrupt"),
        ["command", "http", "prompt", "agent", "mcp_tool"]
    );
    for t in ["command", "http", "prompt", "agent", "mcp_tool"] {
        assert_eq!(HandlerType::parse(t).unwrap().as_str(), t);
    }
    assert_eq!(HandlerType::parse("x"), None);
}

#[test]
fn legacy_mcp_tool_hooks_are_flagged() {
    assert!(is_legacy_mcp_tool_hook(
        &json!({"type": "mcp_tool", "tool": "mcp__slack__post", "arguments": {"channel": "alerts"}})
    ));
    assert!(is_legacy_mcp_tool_hook(
        &json!({"type": "mcp_tool", "tool": "post"})
    ));
    assert!(is_legacy_mcp_tool_hook(
        &json!({"type": "mcp_tool", "server": "slack", "tool": "post", "arguments": {}})
    ));
    assert!(!is_legacy_mcp_tool_hook(
        &json!({"type": "mcp_tool", "server": "slack", "tool": "post"})
    ));
    assert!(!is_legacy_mcp_tool_hook(
        &json!({"type": "mcp_tool", "server": "slack", "tool": "post", "input": {"channel": "alerts"}})
    ));
    assert!(!is_legacy_mcp_tool_hook(
        &json!({"type": "command", "command": "x"})
    ));
    assert!(!is_legacy_mcp_tool_hook(&Value::Null));
}

#[test]
fn legacy_agent_hooks_are_flagged() {
    let legacy = json!({"type": "agent", "agent": "test-verifier"});
    assert!(types::is_legacy_agent_hook(&legacy));
    assert_eq!(
        types::legacy_agent_hook_name(&legacy),
        Some("test-verifier")
    );
    assert!(types::is_legacy_agent_hook(&json!({"type": "agent"})));
    assert_eq!(
        types::legacy_agent_hook_name(&json!({"type": "agent"})),
        None
    );
    assert!(!types::is_legacy_agent_hook(
        &json!({"type": "agent", "prompt": ""})
    ));
    assert!(!types::is_legacy_agent_hook(
        &json!({"type": "agent", "prompt": "Verify", "model": "haiku"})
    ));
    assert!(!types::is_legacy_agent_hook(
        &json!({"type": "prompt", "prompt": ""})
    ));
    assert!(!types::is_legacy_agent_hook(&Value::Null));
}

// ---- onFailure (hooks-onfailure-block.test.ts) ---------------------------------

#[test]
fn command_http_and_mcp_tool_support_on_failure() {
    assert!(handler_supports_on_failure("command"));
    assert!(handler_supports_on_failure("http"));
    assert!(handler_supports_on_failure("mcp_tool"));
    for t in ["prompt", "agent"] {
        assert!(!handler_supports_on_failure(t));
    }
}

#[test]
fn handler_blocks_on_failure_reads_the_flag_on_supported_types() {
    assert!(handler_blocks_on_failure(
        &json!({"type": "command", "command": "x", "onFailure": "block"})
    ));
    assert!(handler_blocks_on_failure(
        &json!({"type": "http", "url": "https://h", "onFailure": "block"})
    ));
    assert!(handler_blocks_on_failure(
        &json!({"type": "mcp_tool", "server": "s", "tool": "t", "onFailure": "block"})
    ));
    assert!(!handler_blocks_on_failure(
        &json!({"type": "command", "command": "x"})
    ));
    assert!(!handler_blocks_on_failure(
        &json!({"type": "command", "command": "x", "onFailure": "allow"})
    ));
    // A stray flag on another type isn't honoured by the engine.
    assert!(!handler_blocks_on_failure(
        &json!({"type": "prompt", "prompt": "p", "onFailure": "block"})
    ));
}

/// CC 2.1.353 (`handlerContinuesOnFailure`, hook-events.ts:301): only an
/// explicit `"continue"` on a type that takes `onFailure`.
#[test]
fn handler_continues_on_failure_reads_an_explicit_continue() {
    for h in [
        json!({"type": "mcp_tool", "server": "s", "tool": "t", "onFailure": "continue"}),
        json!({"type": "command", "command": "x", "onFailure": "continue"}),
        json!({"type": "http", "url": "u", "onFailure": "continue"}),
    ] {
        assert!(handler_continues_on_failure(&h), "{h}");
        assert!(!handler_blocks_on_failure(&h), "{h}");
    }
    for h in [
        // Unset: the engine's default, no chip.
        json!({"type": "mcp_tool", "server": "s", "tool": "t"}),
        json!({"type": "mcp_tool", "server": "s", "tool": "t", "onFailure": "block"}),
        json!({"type": "command", "command": "x", "onFailure": "Continue"}),
        // Not a type that takes it.
        json!({"type": "prompt", "prompt": "p", "onFailure": "continue"}),
        json!({"type": "agent", "prompt": "p", "onFailure": "continue"}),
        json!("continue"),
        Value::Null,
    ] {
        assert!(!handler_continues_on_failure(&h), "{h}");
    }
    assert_eq!(HookOnFailure::Continue.as_str(), "continue");
    assert_eq!(HookOnFailure::Block.as_str(), "block");
}

#[test]
fn the_ignored_reason_follows_the_engine() {
    let r = on_failure_block_ignored_reason;
    assert_eq!(
        r("command", None, true, true, false),
        Some(OnFailureIgnored::Async)
    );
    assert_eq!(
        r("command", None, true, false, true),
        Some(OnFailureIgnored::AsyncRewake)
    );
    assert_eq!(r("command", None, true, false, false), None);
    assert_eq!(r("command", None, false, true, false), None);
    // An http or mcp_tool hook's block holds even when async flags are set.
    assert_eq!(r("http", None, true, true, false), None);
    assert_eq!(r("http", None, true, false, true), None);
    assert_eq!(r("mcp_tool", None, true, true, false), None);
    assert_eq!(r("mcp_tool", None, true, false, true), None);
    assert_eq!(
        ON_FAILURE_IGNORED_EVENTS,
        ["Stop", "SubagentStop", "TaskCompleted", "TeammateIdle"]
    );
    assert_eq!(
        MCP_TOOL_ON_FAILURE_IGNORED_EVENTS,
        [
            "Setup",
            "SessionStart",
            "Stop",
            "SubagentStop",
            "TaskCompleted",
            "TeammateIdle"
        ]
    );
    assert_eq!(
        on_failure_ignored_events("command"),
        &ON_FAILURE_IGNORED_EVENTS
    );
    assert_eq!(
        on_failure_ignored_events("mcp_tool"),
        &MCP_TOOL_ON_FAILURE_IGNORED_EVENTS
    );
    for e in ON_FAILURE_IGNORED_EVENTS {
        assert_eq!(
            r("command", Some(e), true, false, false),
            Some(OnFailureIgnored::Event)
        );
        assert_eq!(
            r("http", Some(e), true, false, false),
            Some(OnFailureIgnored::Event)
        );
        assert_eq!(
            r("mcp_tool", Some(e), true, false, false),
            Some(OnFailureIgnored::Event)
        );
        assert_eq!(r("command", Some(e), false, false, false), None);
    }
    // CC 2.1.328 — mcp_tool also ignores onFailure on Setup and SessionStart.
    for e in ["Setup", "SessionStart"] {
        assert_eq!(r("command", Some(e), true, false, false), None);
        assert_eq!(r("http", Some(e), true, false, false), None);
        assert_eq!(
            r("mcp_tool", Some(e), true, false, false),
            Some(OnFailureIgnored::Event)
        );
    }
    assert_eq!(r("command", Some("PreToolUse"), true, false, false), None);
    assert_eq!(r("mcp_tool", Some("PreToolUse"), true, false, false), None);
    // A background command hook reports its async reason first.
    assert_eq!(
        r("command", Some("Stop"), true, true, false),
        Some(OnFailureIgnored::Async)
    );
    assert_eq!(r("prompt", Some("Stop"), true, false, false), None);
    assert_eq!(OnFailureIgnored::AsyncRewake.as_str(), "asyncRewake");
}

// ---- a handler's line -------------------------------------------------------

fn texts(pieces: &[types::Piece]) -> Vec<(PieceKind, &str)> {
    pieces.iter().map(|p| (p.kind, p.text.as_str())).collect()
}

#[test]
fn a_command_line_lists_its_flags_in_the_ts_order() {
    let h = json!({"type": "command", "command": "./guard.sh", "timeout": 10, "async": true,
        "asyncRewake": true, "once": true, "onFailure": "block", "continueOnBlock": true, "if": "Bash(git *)"});
    let p = handler_pieces("PreToolUse", &h);
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[command]"),
            (PieceKind::Text, "./guard.sh"),
            (PieceKind::Muted, "timeout=10s"),
            (PieceKind::Muted, "async"),
            (PieceKind::Muted, "once"),
            (PieceKind::Warn, "onFailure ignored (async)"),
            (PieceKind::Muted, "continueOnBlock"),
            (PieceKind::Muted, "if=Bash(git *)"),
        ]
    );
    assert_eq!(p[5].test_id, Some("hook-onfailure-ignored"));
    assert_eq!(p[5].title.as_deref(), Some(types::ON_FAILURE_ASYNC_TITLE));
}

#[test]
fn on_failure_reads_as_a_flag_or_an_ignored_badge() {
    let block = |extra: Value| {
        let mut h = json!({"type": "command", "command": "x", "onFailure": "block"});
        for (k, v) in extra.as_object().unwrap() {
            h[k] = v.clone();
        }
        h
    };
    let p = handler_pieces("PreToolUse", &block(json!({})));
    let last = p.last().unwrap();
    assert_eq!(
        (last.kind, last.text.as_str()),
        (PieceKind::Muted, "onFailure=block")
    );
    assert_eq!(last.test_id, Some("hook-onfailure-badge"));
    assert_eq!(last.title.as_deref(), Some(types::ON_FAILURE_TITLE));
    let p = handler_pieces("Stop", &block(json!({})));
    let last = p.last().unwrap();
    assert_eq!(last.text, "onFailure ignored on Stop");
    assert_eq!(
        last.title.as_deref(),
        Some(
            "Claude Code ignores onFailure: \"block\" on Stop \u{2014} a failure here never blocks"
        )
    );
    let p = handler_pieces("PreToolUse", &block(json!({"asyncRewake": 1})));
    assert_eq!(p.last().unwrap().text, "onFailure ignored (asyncRewake)");
    // `async: 0` is falsy: no `async` flag, and the block holds.
    let p = handler_pieces("PreToolUse", &block(json!({"async": 0})));
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[command]"),
            (PieceKind::Text, "x"),
            (PieceKind::Muted, "onFailure=block")
        ]
    );
    // An http hook's block holds when async.
    let h = json!({"type": "http", "url": "u", "async": true, "onFailure": "block"});
    assert_eq!(
        handler_pieces("PreToolUse", &h).last().unwrap().text,
        "onFailure=block"
    );
}

/// CC 2.1.353: the `onFailure=continue` chip (page.tsx:396-410), muted,
/// after where the block chip goes and before `continueOnBlock` / `if`,
/// its tooltip by type (5d62fa1d's command/http wording).
#[test]
fn on_failure_continue_reads_as_its_own_chip() {
    let h = json!({"type": "mcp_tool", "server": "audit", "tool": "log_edit", "once": true,
        "onFailure": "continue", "if": "Edit(*)"});
    let p = handler_pieces("PreToolUse", &h);
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[mcp_tool]"),
            (PieceKind::Text, "audit \u{b7} log_edit"),
            (PieceKind::Muted, "once"),
            (PieceKind::Muted, "onFailure=continue"),
            (PieceKind::Muted, "if=Edit(*)"),
        ]
    );
    assert_eq!(p[3].test_id, Some("hook-onfailure-continue-badge"));
    assert_eq!(
        p[3].title.as_deref(),
        Some(
            "If the call fails \u{2014} including when the server's connection or session is lost \u{2014} the failure is reported and the action goes ahead"
        )
    );
    // On an event that ignores `block`, `continue` is still just the chip.
    let p = handler_pieces("SessionStart", &h);
    assert_eq!(p[3].test_id, Some("hook-onfailure-continue-badge"));
    for h in [
        json!({"type": "command", "command": "x", "onFailure": "continue"}),
        json!({"type": "http", "url": "u", "async": true, "onFailure": "continue"}),
    ] {
        let p = handler_pieces("Stop", &h);
        let last = p.last().unwrap();
        assert_eq!(
            (last.kind, last.text.as_str(), last.test_id),
            (
                PieceKind::Muted,
                "onFailure=continue",
                Some("hook-onfailure-continue-badge")
            ),
            "{h}"
        );
        assert_eq!(
            last.title.as_deref(),
            Some(
                "Set explicitly to fail-open: if this hook fails, the failure is reported and the action goes ahead (also what happens when it's unset)"
            )
        );
    }
    // Unset, `block`, or on a prompt hook: no chip.
    for h in [
        json!({"type": "mcp_tool", "server": "s", "tool": "t"}),
        json!({"type": "mcp_tool", "server": "s", "tool": "t", "onFailure": "block"}),
        json!({"type": "prompt", "prompt": "p", "onFailure": "continue"}),
    ] {
        assert!(
            handler_pieces("PreToolUse", &h)
                .iter()
                .all(|p| p.test_id != Some("hook-onfailure-continue-badge")),
            "{h}"
        );
    }
}

#[test]
fn http_prompt_agent_and_mcp_tool_lines() {
    let p = handler_pieces("PreToolUse", &json!({"type": "http", "url": "https://h"}));
    assert_eq!(p[1].text, "POST https://h");
    let p = handler_pieces(
        "PreToolUse",
        &json!({"type": "http", "url": "https://h", "method": "GET"}),
    );
    assert_eq!(p[1].text, "GET https://h");
    let p = handler_pieces(
        "PreToolUse",
        &json!({"type": "http", "url": "https://h", "method": null}),
    );
    assert_eq!(p[1].text, "POST https://h");

    let long = "x".repeat(100);
    let p = handler_pieces(
        "PostToolUse",
        &json!({"type": "prompt", "prompt": long, "model": "haiku", "timeout": 30, "continueOnBlock": true}),
    );
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[prompt]"),
            (PieceKind::Text, "x".repeat(80).as_str()),
            (PieceKind::Muted, "model=haiku"),
            (PieceKind::Muted, "timeout=30s"),
            (PieceKind::Muted, "continueOnBlock"),
        ]
    );
    assert_eq!(p[2].test_id, Some("hook-model-badge"));
    // An empty or non-string model shows nothing.
    for m in [json!(""), json!(3)] {
        let p = handler_pieces("Stop", &json!({"type": "agent", "prompt": "v", "model": m}));
        assert_eq!(
            texts(&p),
            [(PieceKind::Type, "[agent]"), (PieceKind::Text, "v")]
        );
    }
    // A command never shows a model.
    let p = handler_pieces(
        "Stop",
        &json!({"type": "command", "command": "c", "model": "haiku"}),
    );
    assert_eq!(p.len(), 2);

    let p = handler_pieces(
        "PermissionRequest",
        &json!({"type": "agent", "prompt": "Check", "model": "haiku"}),
    );
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[agent]"),
            (PieceKind::Text, "Check"),
            (PieceKind::Muted, "model=haiku"),
            (PieceKind::Warn, "won't run on PermissionRequest"),
        ]
    );
    assert_eq!(p[3].test_id, Some("hook-handler-disallowed"));
    assert_eq!(
        p[3].title.as_deref(),
        Some(types::handler_disallowed_title("agent").as_str())
    );
    // SDK 0.3.332 — prompt and agent handlers on PreSkillShellCommand are flagged.
    let p = handler_pieces(
        "PreSkillShellCommand",
        &json!({"type": "prompt", "prompt": "Check"}),
    );
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[prompt]"),
            (PieceKind::Text, "Check"),
            (PieceKind::Warn, "won't run on PreSkillShellCommand"),
        ]
    );
    assert_eq!(p[2].test_id, Some("hook-handler-disallowed"));
    assert_eq!(
        p[2].title.as_deref(),
        Some(types::handler_disallowed_title("prompt").as_str())
    );
    assert!(handler_pieces("Stop", &json!({"type": "agent", "prompt": "Check"})).len() == 2);

    // CC 2.1.328 — SDK shape mcp_tool with server, tool, timeout, onFailure=block.
    let p = handler_pieces(
        "PreToolUse",
        &json!({"type": "mcp_tool", "server": "slack", "tool": "post", "timeout": 15, "once": true, "onFailure": "block"}),
    );
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[mcp_tool]"),
            (PieceKind::Text, "slack \u{b7} post"),
            (PieceKind::Muted, "timeout=15s"),
            (PieceKind::Muted, "once"),
            (PieceKind::Muted, "onFailure=block"),
        ]
    );
    assert_eq!(p[4].test_id, Some("hook-onfailure-badge"));
    assert_eq!(
        p[4].title.as_deref(),
        Some(types::ON_FAILURE_MCP_TOOL_TITLE)
    );

    // mcp_tool onFailure ignored on SessionStart / Setup.
    let p = handler_pieces(
        "SessionStart",
        &json!({"type": "mcp_tool", "server": "slack", "tool": "post", "onFailure": "block"}),
    );
    assert_eq!(p.last().unwrap().kind, PieceKind::Warn);
    assert_eq!(p.last().unwrap().text, "onFailure ignored on SessionStart");
    assert_eq!(p.last().unwrap().test_id, Some("hook-onfailure-ignored"));

    // Legacy mcp_tool shapes: no server, and old `arguments` key.
    let p = handler_pieces(
        "Notification",
        &json!({"type": "mcp_tool", "tool": "mcp__s__t", "once": true}),
    );
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[mcp_tool]"),
            (PieceKind::Text, "mcp__s__t"),
            (PieceKind::Warn, "won't run \u{2014} no server"),
            (PieceKind::Muted, "once"),
        ]
    );
    assert_eq!(p[2].test_id, Some("hook-mcp-tool-legacy"));
    assert_eq!(
        p[2].title.as_deref(),
        Some(types::LEGACY_MCP_NO_SERVER_TITLE)
    );

    let p = handler_pieces(
        "Notification",
        &json!({"type": "mcp_tool", "server": "slack", "tool": "post", "arguments": {"a": 1}}),
    );
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[mcp_tool]"),
            (PieceKind::Text, "slack \u{b7} post"),
            (PieceKind::Warn, "arguments ignored"),
        ]
    );
    assert_eq!(p[2].test_id, Some("hook-mcp-tool-legacy"));
    assert_eq!(
        p[2].title.as_deref(),
        Some(types::LEGACY_MCP_ARGUMENTS_TITLE)
    );
}

#[test]
fn a_legacy_agent_hook_shows_its_name_and_the_badge() {
    let p = handler_pieces(
        "PermissionRequest",
        &json!({"type": "agent", "agent": "test-verifier", "model": "haiku"}),
    );
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[agent]"),
            (PieceKind::Text, "test-verifier"),
            (PieceKind::Warn, "won't run \u{2014} no prompt"),
            (PieceKind::Muted, "model=haiku"),
        ]
    );
    assert_eq!(p[2].test_id, Some("hook-agent-legacy"));
    assert_eq!(p[2].title.as_deref(), Some(types::LEGACY_AGENT_TITLE));
    let p = handler_pieces("Stop", &json!({"type": "agent", "agent": "  "}));
    assert_eq!(
        texts(&p),
        [
            (PieceKind::Type, "[agent]"),
            (PieceKind::Warn, "won't run \u{2014} no prompt"),
        ]
    );
}

#[test]
fn odd_values_print_as_react_prints_them() {
    // `timeout != null`: null hides it, `false` prints an empty value.
    let p = handler_pieces(
        "Stop",
        &json!({"type": "command", "command": "c", "timeout": null}),
    );
    assert_eq!(p.len(), 2);
    let p = handler_pieces(
        "Stop",
        &json!({"type": "command", "command": "c", "timeout": false}),
    );
    assert_eq!(p[2].text, "timeout=s");
    let p = handler_pieces(
        "Stop",
        &json!({"type": "command", "command": "c", "timeout": 1.5}),
    );
    assert_eq!(p[2].text, "timeout=1.5s");
    let p = handler_pieces("Stop", &json!({"type": "command", "command": 7}));
    assert_eq!(p[1].text, "7");
    let p = handler_pieces("Stop", &json!({"type": 5}));
    assert_eq!(texts(&p), [(PieceKind::Type, "[5]")]);
    assert_eq!(
        texts(&handler_pieces("Stop", &json!("x"))),
        [(PieceKind::Type, "[]")]
    );
    // `if` and `once` are truthiness checks.
    let p = handler_pieces(
        "Stop",
        &json!({"type": "command", "command": "c", "if": "", "once": 0}),
    );
    assert_eq!(p.len(), 2);
    assert_eq!(react_text(Some(&json!(["a", 1, null, true]))), "a1");
    assert_eq!(react_text(Some(&json!({"a": 1}))), "");
    assert_eq!(react_text(None), "");
    assert_eq!(react_text(Some(&json!(1e21))), "1e+21");
    // JS's `String(n)`, not serde's float text.
    assert_eq!(react_text(Some(&json!(1.0))), "1");
    assert_eq!(react_text(Some(&json!(-0.0))), "0");
}

#[test]
fn slice16_cuts_at_utf16_units() {
    assert_eq!(slice16("abc", 2), "ab");
    assert_eq!(slice16("abc", 3), "abc");
    assert_eq!(slice16("abc", 80), "abc");
    // 😀 is two units: cutting it in half leaves a replacement character.
    assert_eq!(slice16("a\u{1F600}b", 2), "a\u{FFFD}");
    assert_eq!(slice16("a\u{1F600}b", 3), "a\u{1F600}");
    assert_eq!(slice16("\u{e9}\u{e9}", 1), "\u{e9}");
    assert_eq!(slice16("", 0), "");
}

#[test]
fn a_matcher_reads_as_the_row_shows_it() {
    assert_eq!(matcher_text(&json!({"matcher": "Bash"})), "Bash");
    assert_eq!(matcher_text(&json!({"matcher": ""})), "\"\"");
    assert_eq!(matcher_text(&json!({})), "*");
    assert_eq!(matcher_text(&json!({"matcher": null})), "*");
    assert_eq!(matcher_text(&json!({"matcher": 3})), "3");
    assert_eq!(
        types::group_handlers(&json!({"hooks": "x"})),
        &[] as &[Value]
    );
    assert_eq!(types::group_handlers(&json!({"hooks": [1]})).len(), 1);
}

// ---- the listing and its counts ------------------------------------------------

#[test]
fn scopes_read_from_the_reply() {
    let d = json!({"cwd": "/w", "scopes": [
        {"scope": "user", "path": "/h/.claude/settings.json", "disableAllHooks": true, "hooks": {"Stop": [{"hooks": []}]}},
        {"scope": "nope", "path": "x", "disableAllHooks": false, "hooks": {}},
        {"scope": "local", "path": null, "disableAllHooks": 0, "hooks": {}}
    ]});
    let s = scopes_from_json(&d).unwrap();
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].scope, SettingsScope::User);
    assert_eq!(s[0].path.as_deref(), Some("/h/.claude/settings.json"));
    assert!(s[0].disable_all_hooks);
    assert_eq!(s[1].scope, SettingsScope::Local);
    assert_eq!(s[1].path, None);
    assert!(!s[1].disable_all_hooks);
    assert_eq!(
        scopes_from_json(&Value::Null),
        Err("Cannot read properties of null (reading 'scopes')".into())
    );
    assert_eq!(
        scopes_from_json(&json!({})),
        Err("Cannot read properties of undefined (reading 'find')".into())
    );
    assert_eq!(
        scopes_from_json(&json!({"scopes": 3})),
        Err("hooks.scopes.find is not a function".into())
    );
    for s in SettingsScope::ALL {
        assert_eq!(SettingsScope::parse(s.as_str()), Some(s));
    }
    assert_eq!(
        SettingsScope::ALL.map(SettingsScope::label),
        ["User", "Project", "Local"]
    );
}

#[test]
fn counts_take_every_key_and_mirror_js_length() {
    let s = ScopedHooks {
        scope: SettingsScope::Project,
        path: None,
        disable_all_hooks: false,
        hooks: json!({"PreToolUse": [{}, {}], "NotAnEvent": [{}], "Stop": "ab\u{1F600}", "X": {"length": 4}, "Y": null}),
    };
    assert_eq!(s.count("PreToolUse"), 2);
    assert_eq!(s.count("Stop"), 4);
    assert_eq!(s.groups("Stop"), &[] as &[Value]);
    assert_eq!(s.count("Missing"), 0);
    assert_eq!(s.total(), 2 + 1 + 4);
    let arr = ScopedHooks {
        hooks: json!([[1, 2], "abc", 5]),
        ..s.clone()
    };
    assert_eq!(arr.total(), 5);
    assert_eq!(arr.count("PreToolUse"), 0);
    let none = ScopedHooks {
        hooks: Value::Null,
        ..s
    };
    assert_eq!(none.total(), 0);
    assert_eq!(entry_len(Some(&json!(true))), 0);
}

// ---- the add form -----------------------------------------------------------------

fn t(f: impl FnOnce(&mut Texts)) -> Texts {
    let mut t = Texts::default();
    f(&mut t);
    t
}

fn ok(form: &AddForm, texts: &Texts) -> (&'static str, String) {
    let (e, g) = form.validate(texts).unwrap();
    (e, claudius_agent::js::stringify(&g))
}

#[test]
fn the_form_starts_as_the_ts_does() {
    let f = AddForm::new(1);
    assert_eq!(f.event, "PostToolUse");
    assert_eq!(f.handler, HandlerType::Command);
    assert_eq!(f.method, Method::Post);
    assert!(!f.async_ && !f.async_rewake && !f.once && !f.block_on_failure);
    assert_eq!(f.mcp_on_failure, None);
    assert_eq!(f.effective_on_failure(), None);
    assert!(!f.continue_on_block && !f.submitting);
    assert_eq!(f.matcher_placeholder(), "tool name or regex");
    assert_eq!(f.timeout_placeholder(), "(default)");
    assert!(f.shows_on_failure_row());
    assert!(f.shows_timeout());
}

#[test]
fn a_command_hook_builds_in_the_ts_key_order() {
    let mut f = AddForm::new(1);
    assert_eq!(
        f.validate(&Texts::default()),
        Err(Stop::Error("command required".into()))
    );
    assert_eq!(
        f.validate(&t(|t| t.command = " \n ".into())),
        Err(Stop::Error("command required".into()))
    );
    for x in [
        Toggle::Async,
        Toggle::AsyncRewake,
        Toggle::Once,
        Toggle::BlockOnFailure,
        Toggle::ContinueOnBlock,
    ] {
        f.toggle(x);
    }
    let (e, g) = ok(
        &f,
        &t(|t| {
            t.command = "  ./guard.sh ".into();
            t.timeout = "1e1".into();
            t.if_rule = " Bash(rm *) ".into();
            t.matcher = " Bash ".into();
            t.prompt = "ignored".into();
        }),
    );
    assert_eq!(e, "PostToolUse");
    assert_eq!(
        g,
        r#"{"matcher":" Bash ","hooks":[{"type":"command","command":"./guard.sh","timeout":10,"async":true,"asyncRewake":true,"once":true,"onFailure":"block","if":"Bash(rm *)"}]}"#
    );
    // No matcher key for an empty matcher; no flags when off.
    let f = AddForm::new(1);
    assert_eq!(
        ok(&f, &t(|t| t.command = "x".into())).1,
        r#"{"hooks":[{"type":"command","command":"x"}]}"#
    );
}

#[test]
fn an_http_hook_needs_a_url_and_object_headers() {
    let mut f = AddForm::new(1);
    f.set_handler(HandlerType::Http);
    assert_eq!(
        f.validate(&Texts::default()),
        Err(Stop::Error("url required".into()))
    );
    assert_eq!(
        f.validate(&t(|t| {
            t.url = "u".into();
            t.headers = "[1]".into();
        })),
        Err(Stop::Error("headers: must be a JSON object".into()))
    );
    assert_eq!(
        f.validate(&t(|t| {
            t.url = "u".into();
            t.headers = "{".into();
        })),
        Err(Stop::Error(
            "headers: Expected property name or '}' in JSON at position 1 (line 1 column 2)".into()
        ))
    );
    f.set_method(Method::Get);
    f.toggle(Toggle::Async);
    f.toggle(Toggle::ContinueOnBlock);
    assert_eq!(
        ok(
            &f,
            &t(|t| {
                t.url = " https://h ".into();
                t.headers = r#"{"b": 1, "2": true, "a": null, "__proto__": "x"}"#.into();
                t.timeout = "5".into();
            })
        )
        .1,
        r#"{"hooks":[{"type":"http","url":"https://h","method":"GET","headers":{"2":"true","b":"1","a":"null"},"timeout":5,"async":true}]}"#
    );
    assert_eq!(
        ok(&f, &t(|t| t.url = "https://u".into())).1,
        r#"{"hooks":[{"type":"http","url":"https://u","method":"GET","async":true}]}"#
    );
}

#[test]
fn prompt_and_agent_hooks_keep_the_prompt_as_typed() {
    let mut f = AddForm::new(1);
    f.set_handler(HandlerType::Prompt);
    assert!(!f.shows_on_failure_row());
    assert_eq!(
        f.validate(&t(|t| t.prompt = "  ".into())),
        Err(Stop::Error("prompt required".into()))
    );
    for x in [
        Toggle::ContinueOnBlock,
        Toggle::Once,
        Toggle::Async,
        Toggle::BlockOnFailure,
    ] {
        f.toggle(x);
    }
    assert_eq!(
        ok(
            &f,
            &t(|t| {
                t.prompt = " Be brief ".into();
                t.model = " haiku ".into();
                t.timeout = "30".into();
                t.if_rule = "Edit(*)".into();
            })
        )
        .1,
        r#"{"hooks":[{"type":"prompt","prompt":" Be brief ","model":"haiku","timeout":30,"continueOnBlock":true,"once":true,"if":"Edit(*)"}]}"#
    );
    f.set_handler(HandlerType::Agent);
    assert_eq!(f.timeout_placeholder(), "60 (default)");
    assert_eq!(
        ok(&f, &t(|t| t.prompt = "Verify".into())).1,
        r#"{"hooks":[{"type":"agent","prompt":"Verify","once":true}]}"#
    );
    // The event change falls back to command; forced back to agent, the
    // submit refuses it.
    f.set_event("PermissionRequest");
    assert_eq!(f.handler, HandlerType::Command);
    f.handler = HandlerType::Agent;
    assert_eq!(
        f.validate(&t(|t| t.prompt = "Verify".into())),
        Err(Stop::Error(
            "agent hooks don't run on PermissionRequest \u{2014} use command or http".into()
        ))
    );
    // The prompt check comes first.
    assert_eq!(
        f.validate(&Texts::default()),
        Err(Stop::Error("prompt required".into()))
    );
    // Other handler types survive the event change.
    let mut f = AddForm::new(1);
    f.set_handler(HandlerType::Prompt);
    f.set_event("PermissionRequest");
    assert_eq!(f.handler, HandlerType::Prompt);
    // SDK 0.3.332 — PreSkillShellCommand coerces both prompt and agent back to command.
    f.set_event("PreSkillShellCommand");
    assert_eq!(f.handler, HandlerType::Command);
    f.handler = HandlerType::Prompt;
    assert_eq!(
        f.validate(&t(|t| t.prompt = "Verify".into())),
        Err(Stop::Error(
            "prompt hooks don't run on PreSkillShellCommand \u{2014} use command or http".into()
        ))
    );
    f.handler = HandlerType::Agent;
    assert_eq!(
        f.validate(&t(|t| t.prompt = "Verify".into())),
        Err(Stop::Error(
            "agent hooks don't run on PreSkillShellCommand \u{2014} use command or http".into()
        ))
    );
    let mut f = AddForm::new(1);
    f.set_handler(HandlerType::Agent);
    f.set_event("Stop");
    assert_eq!(f.handler, HandlerType::Agent);
    assert_eq!(f.event, "Stop");
}

#[test]
fn an_mcp_tool_hook_saves_in_the_sdk_shape_with_its_on_failure() {
    let mut f = AddForm::new(1);
    f.set_handler(HandlerType::McpTool);
    assert!(f.shows_timeout());
    assert!(!f.shows_on_failure_row());
    assert_eq!(
        f.validate(&Texts::default()),
        Err(Stop::Error("server required".into()))
    );
    assert_eq!(
        f.validate(&t(|t| t.server = "myserver".into())),
        Err(Stop::Error("tool required".into()))
    );
    assert_eq!(
        f.validate(&t(|t| {
            t.server = "myserver".into();
            t.tool = "mcp__myserver__notify".into();
        })),
        Err(Stop::Error(
            "tool is the tool's own name on the server (e.g. notify), not mcp__server__tool".into()
        ))
    );
    assert_eq!(
        f.validate(&t(|t| {
            t.server = "myserver".into();
            t.tool = "notify".into();
            t.input = "null".into();
        })),
        Err(Stop::Error("input: must be a JSON object".into()))
    );
    assert_eq!(
        f.validate(&t(|t| {
            t.server = "myserver".into();
            t.tool = "notify".into();
            t.timeout = "-1".into();
        })),
        Err(Stop::Validity(
            "Value must be greater than or equal to 0.".into()
        ))
    );
    f.toggle(Toggle::Once);
    f.toggle(Toggle::Async);
    // CC 2.1.353: the command / http toggle isn't the mcp_tool choice.
    f.toggle(Toggle::BlockOnFailure);
    assert_eq!(
        ok(
            &f,
            &t(|t| {
                t.server = "slack".into();
                t.tool = "notify".into();
            })
        )
        .1,
        r#"{"hooks":[{"type":"mcp_tool","server":"slack","tool":"notify","once":true}]}"#
    );
    f.toggle(Toggle::BlockOnFailure);
    f.set_mcp_on_failure(Some(HookOnFailure::Block));
    assert_eq!(
        ok(
            &f,
            &t(|t| {
                t.server = " slack ".into();
                t.tool = " notify ".into();
                t.input = r#"{"b": {"z": 1, "1": 2.0}, "__proto__": 1}"#.into();
                t.timeout = "15".into();
                t.if_rule = "Bash(*)".into();
            })
        )
        .1,
        r#"{"hooks":[{"type":"mcp_tool","server":"slack","tool":"notify","input":{"b":{"1":2,"z":1},"__proto__":1},"timeout":15,"once":true,"onFailure":"block","if":"Bash(*)"}]}"#
    );
    // `continue` saves as is (the 2.1.353 spec's body), between `once` and `if`.
    f.set_mcp_on_failure(Some(HookOnFailure::Continue));
    assert_eq!(
        ok(
            &f,
            &t(|t| {
                t.server = "audit".into();
                t.tool = "log_edit".into();
                t.if_rule = "Edit(*)".into();
                t.matcher = "Edit|Write".into();
            })
        )
        .1,
        r#"{"matcher":"Edit|Write","hooks":[{"type":"mcp_tool","server":"audit","tool":"log_edit","once":true,"onFailure":"continue","if":"Edit(*)"}]}"#
    );
    // Unset: no key.
    f.set_mcp_on_failure(None);
    assert_eq!(
        ok(
            &f,
            &t(|t| {
                t.server = "slack".into();
                t.tool = "notify".into();
                t.input = " {} ".into();
            })
        )
        .1,
        r#"{"hooks":[{"type":"mcp_tool","server":"slack","tool":"notify","once":true}]}"#
    );
}

/// CC 2.1.353-2.1.354: the `mcp_tool` "On failure" select (page.tsx:458-470,
/// :856-901): its options, its own state beside the command / http toggle,
/// `effectiveOnFailure` feeding the ignored-event hint, and which note shows.
#[test]
fn the_mcp_tool_on_failure_select_is_its_own_choice() {
    assert_eq!(
        MCP_ON_FAILURE_OPTIONS,
        [
            ("default", None, "default (unset)"),
            (
                "continue",
                Some(HookOnFailure::Continue),
                "continue \u{2014} let the action go ahead"
            ),
            (
                "block",
                Some(HookOnFailure::Block),
                "block \u{2014} stop the action"
            ),
        ]
    );
    assert_eq!(Select::McpOnFailure.trigger(), "hook-mcp-onfailure-select");
    assert_eq!(Select::Event.trigger(), "hook-form-event");
    let mut f = AddForm::new(1);
    // The command form has the toggle, not the select's notes.
    assert!(!f.shows_mcp_default_note() && !f.shows_mcp_block_note());
    f.set_handler(HandlerType::McpTool);
    assert!(f.shows_mcp_default_note());
    assert!(!f.shows_mcp_block_note());
    assert_eq!(f.effective_on_failure(), None);
    // `continue`: neither note.
    f.toggle_select(Select::McpOnFailure);
    assert_eq!(f.open_select, Some(Select::McpOnFailure));
    f.set_mcp_on_failure(Some(HookOnFailure::Continue));
    assert_eq!(f.open_select, None);
    assert!(!f.shows_mcp_default_note() && !f.shows_mcp_block_note());
    assert_eq!(f.effective_on_failure(), Some(HookOnFailure::Continue));
    f.set_event("SessionStart");
    assert_eq!(f.on_failure_ignored(), None);
    // `block` on SessionStart: the engine ignores it (the event hint).
    f.set_mcp_on_failure(Some(HookOnFailure::Block));
    assert!(f.shows_mcp_block_note() && !f.shows_mcp_default_note());
    assert_eq!(f.on_failure_ignored(), Some(OnFailureIgnored::Event));
    f.set_event("PreToolUse");
    assert_eq!(f.on_failure_ignored(), None);
    // The toggle doesn't stand in for the select on mcp_tool ...
    f.set_mcp_on_failure(None);
    f.toggle(Toggle::BlockOnFailure);
    f.set_event("SessionStart");
    assert_eq!(f.effective_on_failure(), None);
    assert_eq!(f.on_failure_ignored(), None);
    // ... and the select's `block` doesn't carry over to command (the
    // 2.1.328 spec: switching to command drops the event hint).
    f.toggle(Toggle::BlockOnFailure);
    f.set_mcp_on_failure(Some(HookOnFailure::Block));
    assert_eq!(f.on_failure_ignored(), Some(OnFailureIgnored::Event));
    f.set_handler(HandlerType::Command);
    assert_eq!(f.effective_on_failure(), None);
    assert_eq!(f.on_failure_ignored(), None);
    assert!(!f.shows_mcp_block_note());
    assert_eq!(
        ok(&f, &t(|t| t.command = "x".into())).1,
        r#"{"hooks":[{"type":"command","command":"x"}]}"#
    );
    // Back on mcp_tool the select kept its value.
    f.set_handler(HandlerType::McpTool);
    assert_eq!(f.mcp_on_failure, Some(HookOnFailure::Block));
}

#[test]
fn a_hook_claude_code_does_not_read_stops_the_form() {
    let stop = |handler, f: fn(&mut Texts)| {
        let mut form = AddForm::new(1);
        form.set_handler(handler);
        form.validate(&t(f)).unwrap_err()
    };
    assert_eq!(
        stop(HandlerType::Command, |t| {
            t.command = "x".into();
            t.timeout = "0".into();
        }),
        Stop::Error("this hook (command) needs a timeout above 0 seconds".into())
    );
    assert_eq!(
        stop(HandlerType::Http, |t| t.url = "example.com/x".into()),
        Stop::Error("this hook (http) needs a full URL, such as https://example.com/hook".into())
    );
}

#[test]
fn the_timeout_field_is_checked_as_the_browser_does() {
    assert_eq!(timeout_value(""), Ok(None));
    assert_eq!(timeout_value("0"), Ok(Some(0.0)));
    assert_eq!(timeout_value("007"), Ok(Some(7.0)));
    assert_eq!(timeout_value("1e3"), Ok(Some(1000.0)));
    assert_eq!(timeout_value("2.0"), Ok(Some(2.0)));
    assert_eq!(timeout_value("-0"), Ok(Some(-0.0)));
    for bad in ["abc", "1e", "5.", "+5", " 5", "1e400", "-", "."] {
        assert_eq!(
            timeout_value(bad),
            Err("Please enter a number.".into()),
            "{bad}"
        );
    }
    assert_eq!(
        timeout_value("-1"),
        Err("Value must be greater than or equal to 0.".into())
    );
    assert_eq!(
        timeout_value("-0.5"),
        Err("Value must be greater than or equal to 0.".into())
    );
    assert_eq!(
        timeout_value("1.5"),
        Err("Please enter a valid value. The two nearest valid values are 1 and 2.".into())
    );
    assert_eq!(
        timeout_value(".25"),
        Err("Please enter a valid value. The two nearest valid values are 0 and 1.".into())
    );
    for good in ["5", "-5", ".5", "5.5", "1e3", "1E+3", "1e-3", "-.5"] {
        assert!(is_valid_float(good), "{good}");
    }
    for bad in ["", "5.", "e3", "1e", "1e+", "--5", "5 ", "0x10", "1.2.3"] {
        assert!(!is_valid_float(bad), "{bad}");
    }
    // The bubble stops the submit before `submit()`'s own checks.
    let f = AddForm::new(1);
    assert_eq!(
        f.validate(&t(|t| t.timeout = "x".into())),
        Err(Stop::Validity("Please enter a number.".into()))
    );
}

#[test]
fn records_and_arguments_parse_as_the_ts() {
    assert_eq!(parse_record("  ").unwrap().len(), 0);
    assert_eq!(parse_args("").unwrap().len(), 0);
    assert_eq!(parse_args(" \n ").unwrap().len(), 0);
    assert_eq!(parse_record("\"s\""), Err("must be a JSON object".into()));
    assert_eq!(parse_args("[]"), Err("must be a JSON object".into()));
    let r = parse_record(r#"{"a": [1, null], "b": {"c": 1}}"#).unwrap();
    assert_eq!(r["a"], "1,");
    assert_eq!(r["b"], "[object Object]");
}

#[test]
fn toggles_and_selects() {
    let mut f = AddForm::new(1);
    for x in [
        Toggle::Async,
        Toggle::AsyncRewake,
        Toggle::Once,
        Toggle::BlockOnFailure,
        Toggle::ContinueOnBlock,
    ] {
        assert!(!f.is_on(x));
        f.toggle(x);
        assert!(f.is_on(x));
    }
    f.toggle(Toggle::Once);
    assert!(!f.is_on(Toggle::Once));
    assert!(f.is_on(Toggle::Async));
    assert_eq!(f.on_failure_ignored(), Some(OnFailureIgnored::Async));
    f.toggle_select(Select::Event);
    assert_eq!(f.open_select, Some(Select::Event));
    f.toggle_select(Select::Type);
    assert_eq!(f.open_select, Some(Select::Type));
    f.toggle_select(Select::Type);
    assert_eq!(f.open_select, None);
    f.toggle_select(Select::Method);
    f.set_method(Method::Get);
    assert_eq!((f.method, f.open_select), (Method::Get, None));
    f.toggle_select(Select::Type);
    f.set_handler(HandlerType::Http);
    assert_eq!(f.open_select, None);
    assert_eq!(f.on_failure_ignored(), None);
    f.toggle_select(Select::Event);
    f.set_event("Stop");
    assert_eq!(f.open_select, None);
    assert_eq!(f.on_failure_ignored(), Some(OnFailureIgnored::Event));
    assert_eq!(f.matcher_placeholder(), "(any)");
}

// ---- the page model ----------------------------------------------------------------

fn listing() -> Vec<ScopedHooks> {
    let s = |scope, hooks: Value, disabled| ScopedHooks {
        scope,
        path: Some(format!("/{}.json", SettingsScope::as_str(scope))),
        disable_all_hooks: disabled,
        hooks,
    };
    vec![
        s(SettingsScope::User, json!({"Stop": [{"hooks": []}]}), true),
        s(
            SettingsScope::Project,
            json!({"PreToolUse": [{"matcher": "Bash", "hooks": []}, {"hooks": []}], "PreCompact": [{"hooks": []}], "Custom": [{}]}),
            false,
        ),
        s(SettingsScope::Local, json!({}), false),
    ]
}

/// The shown scope's group of `event` at `index`.
fn group(p: &HooksPage, event: &str, index: usize) -> Option<Value> {
    let group = p.active().unwrap().groups(event)[index].clone();
    Some(group)
}

fn mounted() -> HooksPage {
    let (mut p, outs) = HooksPage::mount(CWD);
    assert_eq!(
        outs,
        [Out::List {
            cwd: CWD.into(),
            read: 1
        }]
    );
    p.list_settled(1, Ok(listing()));
    p
}

#[test]
fn mounting_reads_and_starts_on_the_project_scope() {
    let (p, _) = HooksPage::mount(CWD);
    assert!(p.loading);
    assert_eq!(p.scope, SettingsScope::Project);
    assert_eq!(p.ia_scope, IaScope::Workspace);
    assert!(p.form.is_none());
    assert_eq!(p.total_configured(), 0);
    assert!(p.active().is_none());
    let p = mounted();
    assert!(!p.loading);
    assert_eq!(p.cwd(), CWD);
    assert_eq!(p.total_configured(), 5);
    assert_eq!(p.scope_total(SettingsScope::Project), 4);
    assert_eq!(p.scope_total(SettingsScope::User), 1);
    assert_eq!(p.count("PreToolUse"), 2);
    assert_eq!(p.groups("PreToolUse").len(), 2);
    assert_eq!(p.active().unwrap().path.as_deref(), Some("/project.json"));
    assert!(p.dim("Stop"));
    assert!(!p.dim("PreToolUse"));
    assert!(!p.dim("PreCompact"));
}

#[test]
fn rows_mount_closed_before_the_data_and_keep_their_state() {
    let p = mounted();
    // Mounted with the page, before the read landed.
    assert!(!p.is_open("PreToolUse"));
    let mut p = p;
    p.toggle_row("PreToolUse");
    assert!(p.is_open("PreToolUse"));
    p.toggle_row("PreToolUse");
    assert!(!p.is_open("PreToolUse"));
    p.toggle_row("Setup");
    assert!(p.is_open("Setup"));
    // A scope switch keeps them.
    p.set_scope(SettingsScope::Local);
    assert!(p.is_open("Setup"));
    p.set_scope(SettingsScope::Project);
    // A search hides PreToolUse and Setup; they mount again on clearing,
    // open when they have groups then.
    p.set_query("compact");
    assert!(!p.is_open("Setup"));
    assert!(!p.is_open("PreCompact"));
    p.set_query("");
    assert!(p.is_open("PreToolUse"));
    assert!(!p.is_open("Setup"));
    // PreCompact stayed mounted (closed).
    assert!(!p.is_open("PreCompact"));
    // An unmounted row can't be toggled.
    p.set_query("compact");
    p.toggle_row("Stop");
    assert!(!p.is_open("Stop"));
}

#[test]
fn the_search_keeps_label_matches_whole_and_drops_empty_categories() {
    let mut p = mounted();
    let shown = |p: &HooksPage| -> Vec<(HookCategory, Vec<&str>)> {
        p.categories()
            .into_iter()
            .map(|c| (c.category, c.visible.iter().map(|s| s.name).collect()))
            .collect()
    };
    assert_eq!(p.categories().len(), 11);
    assert_eq!(
        p.categories()
            .iter()
            .map(|c| c.visible.len())
            .sum::<usize>(),
        35
    );
    p.set_query("  COMPACT ");
    assert_eq!(p.q(), "compact");
    assert_eq!(
        shown(&p),
        [(HookCategory::Compaction, vec!["PreCompact", "PostCompact"])]
    );
    // "subagents" matches the "Subagents & tasks" label: all five.
    p.set_query("subagents");
    let s = shown(&p);
    assert_eq!(s[0].0, HookCategory::Agent);
    assert_eq!(s[0].1.len(), 5);
    // A description match.
    p.set_query("worktree is removed");
    assert_eq!(shown(&p), [(HookCategory::Fs, vec!["WorktreeRemove"])]);
    assert!(!p.no_matches());
    p.set_query("kubernetes");
    assert!(p.categories().is_empty());
    assert!(p.no_matches());
    assert_eq!(
        types::no_match_message(&p.query),
        "No hooks match \u{201c}kubernetes\u{201d}."
    );
    p.set_query("   ");
    assert!(!p.no_matches());
    assert_eq!(p.categories().len(), 11);
}

#[test]
fn the_toggle_snaps_the_scope_into_its_side() {
    let mut p = mounted();
    p.set_scope(SettingsScope::Local);
    p.set_ia_scope(IaScope::Workspace);
    assert_eq!(p.scope, SettingsScope::Local);
    p.set_ia_scope(IaScope::Account);
    assert_eq!(p.scope, SettingsScope::User);
    assert_eq!(p.ia_scope.tabs(), [SettingsScope::User]);
    p.set_ia_scope(IaScope::Workspace);
    assert_eq!(p.scope, SettingsScope::Project);
    assert_eq!(
        p.ia_scope.tabs(),
        [SettingsScope::Project, SettingsScope::Local]
    );
    assert_eq!(IaScope::Account.label(), "Account");
}

#[test]
fn reads_keep_the_error_until_one_lands_and_drop_aborted_replies() {
    let mut p = mounted();
    assert_eq!(
        p.refresh(),
        [Out::List {
            cwd: CWD.into(),
            read: 2
        }]
    );
    assert!(p.loading);
    p.list_settled(2, Err("HTTP 500".into()));
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    assert!(!p.loading);
    // The old scopes stay.
    assert_eq!(p.total_configured(), 5);
    // Refresh doesn't clear the error.
    p.refresh();
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    p.refresh();
    // The aborted read's reply is dropped.
    p.list_settled(3, Ok(Vec::new()));
    assert!(p.loading);
    assert_eq!(p.total_configured(), 5);
    p.list_settled(4, Ok(Vec::new()));
    assert!(!p.loading);
    assert_eq!(p.error, None);
    assert_eq!(p.total_configured(), 0);
}

/// A new root under the page (U21p6i2) re-runs `useHooks`' effect for it
/// (useHooks.ts:19-42, `[cwd, refetchTrigger]`) and nothing else: a read
/// with no "loading…", the older read dropped, and the search, the scope,
/// the rows, the form and the confirm kept. A write goes to the root shown
/// when it is made; the `confirm()`'s to the root it was asked over (the
/// browser's dialog blocks the page, page.tsx:277). A write that answers
/// ok after the move re-reads the new root (`refresh`).
#[test]
fn a_new_root_reads_the_hooks_again_and_keeps_the_rest() {
    let mut p = mounted();
    p.set_query("tool");
    p.toggle_row("PreToolUse");
    p.set_scope(SettingsScope::Local);
    p.toggle_add();
    p.with_form(|f| f.once = true);
    p.set_scope(SettingsScope::Project);
    p.ask_remove("PreToolUse", 1);
    let kept = |p: &HooksPage| {
        (
            p.query.clone(),
            p.scope,
            p.is_open("PreToolUse"),
            p.form.clone(),
            p.confirm.clone(),
            p.total_configured(),
            p.error.clone(),
        )
    };
    let before = kept(&p);

    // The same root: nothing.
    assert!(p.set_cwd(CWD).is_empty());
    // A new one: a read for it, no "loading…".
    assert_eq!(
        p.set_cwd("/v"),
        [Out::List {
            cwd: "/v".into(),
            read: 2
        }]
    );
    assert_eq!(p.cwd(), "/v");
    assert!(!p.loading);
    assert_eq!(kept(&p), before);

    // The confirm asked over the old root removes from it.
    assert_eq!(
        p.answer_remove(true),
        [Out::Remove {
            scope: SettingsScope::Project,
            cwd: CWD.into(),
            event: "PreToolUse",
            index: 1,
            group: group(&p, "PreToolUse", 1),
        }]
    );
    // A write made now goes to the new root.
    assert_eq!(
        p.toggle_disabled(),
        [Out::SetDisabled {
            scope: SettingsScope::Project,
            cwd: "/v".into(),
            disabled: true
        }]
    );
    // The old root's read, landing late, is dropped; the new one's lands.
    p.list_settled(1, Ok(Vec::new()));
    assert_eq!(p.total_configured(), 5);
    p.list_settled(2, Ok(listing()[..1].to_vec()));
    assert_eq!(p.total_configured(), 1);
    assert!(p.is_open("PreToolUse"));
    assert_eq!(p.query, "tool");
    assert!(p.form.is_some());
    // A write answering ok re-reads the root shown.
    assert_eq!(
        p.write_settled(Reply::Ok),
        [Out::List {
            cwd: "/v".into(),
            read: 3
        }]
    );
}

#[test]
fn add_posts_for_the_shown_scope_and_closes_on_ok() {
    let mut p = mounted();
    p.toggle_add();
    assert!(p.form.is_some());
    p.toggle_add();
    assert!(p.form.is_none());
    p.toggle_add();
    let g1 = p.form.as_ref().unwrap().generation;
    // A refused submit shows the error.
    assert!(p.submit(&Texts::default()).is_empty());
    assert_eq!(
        p.form.as_ref().unwrap().error.as_deref(),
        Some("command required")
    );
    // The bubble leaves the error as it was.
    assert!(
        p.submit(&t(|t| {
            t.command = "x".into();
            t.timeout = "-2".into();
        }))
        .is_empty()
    );
    let f = p.form.as_ref().unwrap();
    assert_eq!(f.error.as_deref(), Some("command required"));
    assert_eq!(
        f.validity.as_deref(),
        Some("Value must be greater than or equal to 0.")
    );
    // A refusal after the bubble: the bubble is gone, the error shows.
    assert!(p.submit(&Texts::default()).is_empty());
    let f = p.form.as_ref().unwrap();
    assert_eq!(
        (f.error.as_deref(), f.validity.as_deref()),
        (Some("command required"), None)
    );
    p.set_scope(SettingsScope::Local);
    let outs = p.submit(&t(|t| t.command = "x".into()));
    assert_eq!(
        outs,
        [Out::Add {
            form: g1,
            scope: SettingsScope::Local,
            cwd: CWD.into(),
            event: "PostToolUse",
            group: json!({"hooks": [{"type": "command", "command": "x"}]}),
        }]
    );
    let f = p.form.as_ref().unwrap();
    assert!(f.submitting);
    assert_eq!((f.error.clone(), f.validity.clone()), (None, None));
    // Saving: another submit does nothing.
    assert!(p.submit(&t(|t| t.command = "x".into())).is_empty());
    // Not ok: enabled again, still open, nothing re-read.
    assert!(p.add_settled(g1, Reply::Failed(400)).is_empty());
    assert!(!p.form.as_ref().unwrap().submitting);
    p.submit(&t(|t| t.command = "x".into()));
    assert!(p.add_settled(g1, Reply::Rejected("x".into())).is_empty());
    assert!(!p.form.as_ref().unwrap().submitting);
    // Ok: closed, re-read with "loading…".
    p.submit(&t(|t| t.command = "x".into()));
    assert_eq!(
        p.add_settled(g1, Reply::Ok),
        [Out::List {
            cwd: CWD.into(),
            read: 2
        }]
    );
    assert!(p.form.is_none());
    assert!(p.loading);
}

#[test]
fn a_late_add_reply_closes_a_reopened_form_but_leaves_its_state() {
    let mut p = mounted();
    p.toggle_add();
    let g1 = p.form.as_ref().unwrap().generation;
    p.submit(&t(|t| t.command = "x".into()));
    // The header's Add hides the form and opens a new one.
    p.toggle_add();
    p.toggle_add();
    let g2 = p.form.as_ref().unwrap().generation;
    assert_ne!(g1, g2);
    assert!(!p.form.as_ref().unwrap().submitting);
    p.submit(&t(|t| t.command = "y".into()));
    // The first form's failure doesn't enable the second.
    p.add_settled(g1, Reply::Failed(500));
    assert!(p.form.as_ref().unwrap().submitting);
    // The first form's ok closes whatever is open.
    p.add_settled(g1, Reply::Ok);
    assert!(p.form.is_none());
    p.toggle_add();
    p.cancel_add();
    assert!(p.form.is_none());
    // No form: submit and with_form do nothing.
    assert!(p.submit(&t(|t| t.command = "y".into())).is_empty());
    p.with_form(|f| f.once = true);
}

#[test]
fn a_removal_names_the_hook_and_says_which_one_it_means() {
    let group = json!({"matcher": "Bash", "hooks": [
        {"type": "command", "command": "guard.sh", "timeout": 5},
        {"type": "http", "url": "https://x.example/h", "method": "POST"},
    ]});
    assert_eq!(
        types::remove_message("PreToolUse", Some(&group)),
        "Remove this hook for PreToolUse?\n\nMatcher: Bash\n[command] guard.sh\n[http] POST https://x.example/h"
    );
    let r = request::remove(SettingsScope::User, "/w", "Stop", 0, Some(&group));
    let body: Value = serde_json::from_slice(r.body.as_deref().unwrap()).unwrap();
    assert_eq!(body["expect"], group);
}

#[test]
fn remove_asks_first_and_re_reads_on_ok() {
    let mut p = mounted();
    p.ask_remove("PreToolUse", 1);
    assert_eq!(
        p.confirm,
        Some(Confirm {
            message: "Remove this hook for PreToolUse?\n\nMatcher: *".into(),
            scope: SettingsScope::Project,
            cwd: CWD.into(),
            event: "PreToolUse",
            index: 1,
            group: group(&p, "PreToolUse", 1),
        })
    );
    assert!(p.answer_remove(false).is_empty());
    assert!(p.confirm.is_none());
    assert!(p.answer_remove(true).is_empty());
    p.ask_remove("PreToolUse", 0);
    assert_eq!(
        p.answer_remove(true),
        [Out::Remove {
            scope: SettingsScope::Project,
            cwd: CWD.into(),
            event: "PreToolUse",
            index: 0,
            group: group(&p, "PreToolUse", 0),
        }]
    );
    assert!(p.write_settled(Reply::Failed(404)).is_empty());
    // Another hook is there by now: the list is read again.
    assert_eq!(p.clone().write_settled(Reply::Failed(409)).len(), 1);
    assert!(p.write_settled(Reply::Rejected("x".into())).is_empty());
    assert!(!p.loading);
    assert_eq!(p.write_settled(Reply::Ok).len(), 1);
    assert!(p.loading);
    // The shown scope's group.
    p.set_scope(SettingsScope::Local);
    p.ask_remove("Stop", 0);
    assert_eq!(
        p.answer_remove(true),
        [Out::Remove {
            scope: SettingsScope::Local,
            cwd: CWD.into(),
            event: "Stop",
            index: 0,
            group: None,
        }]
    );
}

#[test]
fn the_disable_box_posts_the_opposite_of_the_shown_scope() {
    let mut p = mounted();
    assert_eq!(
        p.toggle_disabled(),
        [Out::SetDisabled {
            scope: SettingsScope::Project,
            cwd: CWD.into(),
            disabled: true
        }]
    );
    p.set_ia_scope(IaScope::Account);
    assert_eq!(
        p.toggle_disabled(),
        [Out::SetDisabled {
            scope: SettingsScope::User,
            cwd: CWD.into(),
            disabled: false
        }]
    );
    // Before any data: unchecked, so it posts true.
    let (mut p, _) = HooksPage::mount(CWD);
    assert_eq!(
        p.toggle_disabled(),
        [Out::SetDisabled {
            scope: SettingsScope::Project,
            cwd: CWD.into(),
            disabled: true
        }]
    );
    assert_eq!(p.chat_link(), [Out::Navigate("/".into())]);
}

// ---- the requests and the answers -----------------------------------------------

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

fn body(r: &claudius_transport::Request) -> String {
    String::from_utf8(r.body.clone().unwrap().to_vec()).unwrap()
}

#[test]
fn the_requests_are_the_ts_ones() {
    let r = request::list("/Users/me/my repo&x");
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("GET", "/api/hooks?cwd=%2FUsers%2Fme%2Fmy%20repo%26x")
    );
    assert_eq!(request::list("").url, "/api/hooks");
    let r = request::add(
        SettingsScope::Local,
        "/w",
        "Stop",
        &json!({"matcher": "", "hooks": [{"type": "command", "command": "c", "timeout": 5.0}]}),
    );
    assert_eq!((r.method.as_str(), r.url.as_str()), ("POST", "/api/hooks"));
    assert_eq!(
        r.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        body(&r),
        r#"{"scope":"local","cwd":"/w","event":"Stop","group":{"matcher":"","hooks":[{"type":"command","command":"c","timeout":5}]}}"#
    );
    let r = request::remove(SettingsScope::User, "/w", "PreToolUse", 2, None);
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("DELETE", "/api/hooks")
    );
    assert_eq!(
        body(&r),
        r#"{"scope":"user","cwd":"/w","event":"PreToolUse","index":2}"#
    );
    let r = request::set_disabled(SettingsScope::Project, "", false);
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("POST", "/api/hooks/disabled")
    );
    assert_eq!(body(&r), r#"{"scope":"project","cwd":"","disabled":false}"#);
    assert_eq!(
        data::encode_uri_component("a-_.!~*'()b c/é"),
        "a-_.!~*'()b%20c%2F%C3%A9"
    );
}

#[test]
fn the_answers_read_as_use_hooks_reads_them() {
    assert_eq!(read_list(&res(400, "{}")), Err("HTTP 400".into()));
    assert_eq!(
        read_list(&res(200, "nope")),
        Err("Unexpected token 'o', \"nope\" is not valid JSON".into())
    );
    assert_eq!(
        read_list(&res(200, "null")),
        Err("Cannot read properties of null (reading 'scopes')".into())
    );
    let l = read_list(&res(
        200,
        "\u{feff}{\"cwd\":\"/w\",\"scopes\":[{\"scope\":\"project\",\"path\":\"/p\",\"disableAllHooks\":false,\"hooks\":{}}]}",
    ))
    .unwrap();
    assert_eq!(l.len(), 1);
    assert_eq!(read_reply(&res(200, "")), Reply::Ok);
    assert_eq!(read_reply(&res(204, "")), Reply::Ok);
    assert_eq!(
        read_reply(&res(404, "{\"error\":\"not found\"}")),
        Reply::Failed(404)
    );
    assert_eq!(read_reply(&res(300, "")), Reply::Failed(300));
    assert_eq!(
        data::rejection_message("TypeError: Failed to fetch"),
        "Failed to fetch"
    );
    assert_eq!(data::rejection_message("boom"), "boom");
}

/// `sdk-update-0.3.251-model-switch-hooks`: the two events' descriptions
/// (hook-events.ts:88-89, the spec's "before / after the model changes
/// mid-session"), and a "ModelSwitch" search leaving only the "Model
/// switching" section with both rows.
#[test]
fn the_model_switch_events_read_as_the_ts_and_a_search_shows_their_section() {
    let spec = |n: &str| types::event_spec(n).unwrap();
    let pre = spec("PreModelSwitch");
    assert_eq!(
        pre.description,
        "Before the model changes mid-session (command, picker, or sdk). Can allow, deny, or ask for confirmation \u{2014} a headless session refuses when asked."
    );
    assert_eq!(pre.matcher_hint, Some("command | picker | sdk"));
    assert!(pre.can_block);
    let post = spec("PostModelSwitch");
    assert_eq!(
        post.description,
        "After the model changes mid-session (command, picker, sdk, automatic fallback, or resume). Can inject additionalContext for the new model's next request."
    );
    assert_eq!(
        post.matcher_hint,
        Some("command | picker | sdk | auto | resume")
    );
    assert!(!post.can_block);
    // The spec's search, as typed.
    let mut p = mounted();
    p.set_query("ModelSwitch");
    let cats = p.categories();
    assert_eq!(cats.len(), 1);
    assert_eq!(cats[0].category, HookCategory::Model);
    assert_eq!(cats[0].category.label(), "Model switching");
    let names: Vec<&str> = cats[0].visible.iter().map(|s| s.name).collect();
    assert_eq!(names, ["PreModelSwitch", "PostModelSwitch"]);
    assert!(!p.no_matches());
    // The section's label alone finds both too (a label match keeps the
    // section whole).
    p.set_query("model switching");
    let cats = p.categories();
    assert_eq!(cats.len(), 1);
    assert_eq!(cats[0].visible.len(), 2);
}

/// `if` and the matcher on the events that read them.
#[test]
fn fields_an_event_doesnt_read_arent_sent() {
    let texts = Texts {
        command: "c".into(),
        matcher: "x".into(),
        if_rule: "Bash(git *)".into(),
        ..Texts::default()
    };
    let group = |event: &'static str, t: &Texts| {
        let mut f = AddForm::new(1);
        f.set_event(event);
        f.validate(t).map(|(_, g)| g)
    };
    let plain = json!([{"type": "command", "command": "c"}]);
    assert_eq!(group("Stop", &texts).unwrap(), json!({"hooks": plain}));
    assert_eq!(
        group("SessionStart", &texts).unwrap(),
        json!({"matcher": "x", "hooks": plain})
    );
    let g = group("PreToolUse", &texts).unwrap();
    assert_eq!(g["hooks"][0]["if"], "Bash(git *)");
    // A server's name alone is no tool.
    for (matcher, ok) in [
        ("mcp__memory", false),
        ("Bash|mcp__memory", false),
        ("mcp__memory__", false),
        ("mcp__memory__.*", true),
        ("mcp__memory__search", true),
        ("mcp__.*", true),
    ] {
        let t = Texts {
            matcher: matcher.into(),
            ..texts.clone()
        };
        assert_eq!(group("PreToolUse", &t).is_ok(), ok, "{matcher}");
    }
}

#[test]
fn saved_hooks_that_never_run_say_so() {
    let h = json!({"type": "command", "command": "c", "if": "Bash(git *)"});
    let marked = |event: &str| {
        types::handler_pieces(event, &h)
            .iter()
            .any(|p| p.text == "never runs")
    };
    assert!(marked("Stop") && marked("ConfigChange"));
    assert!(!marked("PreToolUse") && !marked("PreSkillShellCommand"));
    let problem =
        |event: &str, m: &str| types::matcher_problem(event, &json!({"matcher": m})).map(|p| p.0);
    assert_eq!(problem("Stop", "Bash"), Some("ignored"));
    assert_eq!(problem("Stop", "*"), None);
    assert_eq!(
        problem("PreToolUse", "mcp__memory"),
        Some("matches no tool")
    );
    assert_eq!(problem("PreToolUse", "Bash"), None);
}

#[test]
fn another_scope_that_disables_the_hooks_is_named() {
    let mut p = mounted();
    let mut note = |scope| {
        p.set_scope(scope);
        p.disabled_elsewhere()
    };
    let user = Some("also set in User".to_owned());
    assert_eq!(note(SettingsScope::Project), user);
    assert_eq!(note(SettingsScope::Local), user);
    assert_eq!(note(SettingsScope::User), None);
}

#[test]
fn a_hook_url_is_shown_without_its_password() {
    let hook = json!({"type": "http", "url": "https://user:marker@h/x"});
    assert_eq!(handler_pieces("Stop", &hook)[1].text, "POST https://h/x");
}

/// GF774: the group a removal names is the stored one, half an emoji and all.
#[test]
fn half_an_emoji_in_a_hook_is_written_back_whole() {
    let group = r#"{"matcher":"\ud83d","hooks":[]}"#;
    let text = format!(r#"{{"group":{group}}}"#);
    let read = data::res_json(&res(200, &text)).unwrap();
    let r = request::remove(SettingsScope::User, "/w", "Stop", 0, Some(&read["group"]));
    let body = String::from_utf8(r.body.unwrap().to_vec()).unwrap();
    assert!(body.ends_with(&format!(r#""expect":{group}}}"#)), "{body}");
    let typed = claudius_hooks::form::parse_record(r#"{"A":"\ud83d"}"#).unwrap();
    let r = request::add(SettingsScope::User, "/w", "Stop", &Value::Object(typed));
    let body = String::from_utf8(r.body.unwrap().to_vec()).unwrap();
    assert!(body.ends_with(r#""group":{"A":"\ud83d"}}"#), "{body}");
}
