use claudius_client::state::{ChatState, Prompt};
use claudius_client::types::{DisplayBlock, DisplayMessage, Role};
use serde_json::json;

use super::*;

fn facts() -> SendFacts {
    SendFacts {
        session_id: Some("s-1".into()),
        slash_commands: vec!["compact".into(), "deploy".into()],
        cwd: json!("/w"),
        is_electron: true,
        ..SendFacts::default()
    }
}

fn send(text: &str, f: &SendFacts) -> Vec<Action> {
    handle_send(text, false, false, f)
}

fn toasts(actions: &[Action]) -> Vec<&str> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Toast { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn sent(actions: &[Action]) -> Vec<(&str, SendOpts, bool)> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Send {
                text,
                opts,
                delivered,
                ..
            } => Some((text.as_str(), opts.clone().unwrap_or_default(), *delivered)),
            _ => None,
        })
        .collect()
}

#[test]
fn is_slash_command_head_takes_identifiers_only() {
    // CC 2.1.352: letters and digits in any script, then combining marks.
    for ok in [
        "compact",
        "a",
        "lint:fix",
        "my_cmd-2",
        "9lives",
        "A:b_c-d",
        "caf\u{e9}",
        "cafe\u{301}",
        "\u{43e}\u{431}\u{437}\u{43e}\u{440}",
        "\u{663}\u{664}",
    ] {
        assert!(is_slash_command_head(ok), "{ok}");
    }
    for no in [
        "",
        "-x",
        "_x",
        ":x",
        "usr/bin",
        "\u{301}x",
        "a\u{200b}b",
        "a.b",
        "a b",
        "/x",
    ] {
        assert!(!is_slash_command_head(no), "{no}");
    }
}

#[test]
fn first_token_stops_at_js_whitespace() {
    assert_eq!(first_token("compact now"), "compact");
    assert_eq!(first_token("compact\tnow"), "compact");
    assert_eq!(first_token("compact\u{a0}now"), "compact");
    assert_eq!(first_token(" leading"), "");
    assert_eq!(first_token("alone"), "alone");
    assert_eq!(first_token(""), "");
}

#[test]
fn find_slash_command_reads_names_and_aliases() {
    assert_eq!(find_slash_command("clear").map(|c| c.id), Some("clear"));
    assert_eq!(find_slash_command("reset").map(|c| c.id), Some("clear"));
    assert_eq!(
        find_slash_command("code-review").map(|c| c.id),
        Some("review")
    );
    assert_eq!(find_slash_command("Clear"), None);
    assert_eq!(find_slash_command("nope"), None);
    // `ALIAS_INDEX` is a Map: a later row wins a shared key.
    for c in crate::slash::SLASH_COMMANDS {
        let last = crate::slash::SLASH_COMMANDS
            .iter()
            .rev()
            .find(|d| d.name == c.name || d.aliases.contains(&c.name))
            .unwrap();
        assert_eq!(find_slash_command(c.name).unwrap().id, last.id);
    }
}

#[test]
fn user_command_shadows_builtin_needs_an_unmarked_row_alone() {
    let row = |name: &str, builtin: Value| SdkCommand {
        name: name.into(),
        builtin,
        ..SdkCommand::default()
    };
    assert!(!user_command_shadows_builtin("usage", None));
    assert!(user_command_shadows_builtin(
        "usage",
        Some(&[row("usage", Value::Null)])
    ));
    assert!(user_command_shadows_builtin(
        "cost",
        Some(&[row("cost", json!(false))])
    ));
    // A `builtin: 1` row isn't `=== true`: still unmarked.
    assert!(user_command_shadows_builtin(
        "stats",
        Some(&[row("stats", json!(1))])
    ));
    assert!(!user_command_shadows_builtin(
        "usage",
        Some(&[row("usage", json!(true)), row("usage", Value::Null)])
    ));
    assert!(!user_command_shadows_builtin(
        "usage",
        Some(&[row("usage", json!(true))])
    ));
    // Not one of the built-in dialogs.
    assert!(!user_command_shadows_builtin(
        "schedule",
        Some(&[row("schedule", Value::Null)])
    ));
    assert!(!user_command_shadows_builtin("context", Some(&[])));
}

#[test]
fn fast_opens_picker_only_bare() {
    assert!(fast_opens_picker(""));
    assert!(fast_opens_picker("  "));
    assert!(!fast_opens_picker("on"));
}

#[test]
fn is_help_request_is_help_or_h() {
    for ok in ["--help", "-h", " --HELP ", "-H"] {
        assert!(is_help_request(ok), "{ok}");
    }
    for no in ["", "help", "--help me", "-hh"] {
        assert!(!is_help_request(no), "{no}");
    }
}

#[test]
fn help_topic_is_the_first_word_without_slashes() {
    assert_eq!(help_topic(""), None);
    assert_eq!(help_topic("compact"), Some("compact".into()));
    assert_eq!(help_topic(" /Clear extra"), Some("clear".into()));
    assert_eq!(help_topic("//"), None);
    assert_eq!(help_topic("a/b"), Some("a/b".into()));
}

#[test]
fn is_goal_clear_is_the_exact_word() {
    assert!(is_goal_clear(" Clear "));
    assert!(!is_goal_clear("clear it"));
    assert!(!is_goal_clear(""));
}

#[test]
fn parse_effort_args_reads_levels_ultracode_and_show() {
    assert_eq!(parse_effort_args(""), EffortCommand::Show);
    assert_eq!(
        parse_effort_args("HIGH"),
        EffortCommand::Level {
            level: "high".into(),
            session_only: false
        }
    );
    assert_eq!(
        parse_effort_args("max  session"),
        EffortCommand::Level {
            level: "max".into(),
            session_only: true
        }
    );
    assert_eq!(
        parse_effort_args("ultracode on"),
        EffortCommand::Ultracode { on: true }
    );
    assert_eq!(
        parse_effort_args("ultracode off"),
        EffortCommand::Ultracode { on: false }
    );
    assert!(
        matches!(parse_effort_args("ultracode"), EffortCommand::Invalid { message } if message == "Usage: /effort ultracode on|off")
    );
    assert!(
        matches!(parse_effort_args("high extra"), EffortCommand::Invalid { message } if message.starts_with("Usage: /effort <low|"))
    );
    assert!(matches!(
        parse_effort_args("bogus"),
        EffortCommand::Invalid { .. }
    ));
}

#[test]
fn effort_toast_text_adds_the_wait_note() {
    assert_eq!(
        effort_toast_text("Effort set to high", false),
        "Effort set to high"
    );
    assert_eq!(
        effort_toast_text("Effort set to high", true),
        "Effort set to high \u{b7} may wait for your next message"
    );
}

#[test]
fn rename_toast_text_lowercases_the_warnings_first_letter() {
    assert_eq!(rename_toast_text(None), "Renamed");
    assert_eq!(rename_toast_text(Some(&json!(""))), "Renamed");
    assert_eq!(
        rename_toast_text(Some(&json!("The name may not last"))),
        "Renamed \u{2014} the name may not last"
    );
}

#[test]
fn fork_slug_keeps_eight_alphanumerics() {
    assert_eq!(fork_slug("ABCD-1234-ef56"), "abcd1234");
    assert_eq!(fork_slug("--"), "session");
    assert_eq!(fork_slug("x\u{e9}y"), "xy");
}

#[test]
fn fork_confirmation_names_the_worktree_and_its_caveats() {
    let wt = json!({"branch": "b", "dirty": false});
    assert_eq!(
        fork_confirmation(Some(" T "), "abc", Some(&wt), None),
        "Forked as \"T\" (abc) \u{2014} in its own worktree b."
    );
    let dirty = json!({"branch": "b", "dirty": true});
    assert!(
        fork_confirmation(None, "abc", Some(&dirty), None)
            .ends_with("uncommitted changes not included.")
    );
    let unknown = json!({"branch": "b", "dirty": null});
    assert!(fork_confirmation(None, "abc", Some(&unknown), None).contains("couldn't check"));
    assert_eq!(
        fork_confirmation(None, "abc", None, Some(&json!(" boom "))),
        "Forked as untitled (abc) \u{2014} couldn't create a worktree (boom); it shares your checkout."
    );
    assert_eq!(
        fork_confirmation(None, "abc", None, None),
        "Forked as untitled (abc) \u{2014} shares your checkout."
    );
}

#[test]
fn describe_reload_plugins_result_summarizes_a_held_reload() {
    assert_eq!(
        describe_reload_plugins_result(&json!({})),
        "Plugins reloaded"
    );
    assert_eq!(
        describe_reload_plugins_result(&Value::Null),
        "Plugins reloaded"
    );
    assert_eq!(
        describe_reload_plugins_result(&json!({"held": true, "cache_impact": {
            "mcp_servers_added": ["a"], "mcp_servers_removed": ["b", "c"], "lsp_tool_change": "may-add"}})),
        "Reload held (would invalidate the prompt cache) \u{2014} +1 MCP server, -2 MCP servers, adds LSP tool. Run /reload-plugins force to apply."
    );
    assert_eq!(
        describe_reload_plugins_result(&json!({"held": true})),
        "Reload held (would invalidate the prompt cache). Run /reload-plugins force to apply."
    );
}

#[test]
fn resolve_advisor_command_arg_maps_families() {
    assert_eq!(resolve_advisor_command_arg(" "), AdvisorCommand::OpenPicker);
    assert_eq!(
        resolve_advisor_command_arg("OFF"),
        AdvisorCommand::Set(None)
    );
    assert_eq!(
        resolve_advisor_command_arg("opus"),
        AdvisorCommand::Set(Some("claude-opus-5-5"))
    );
    assert_eq!(
        resolve_advisor_command_arg("claude-opus-4-7"),
        AdvisorCommand::Set(Some("claude-opus-4-8"))
    );
    assert_eq!(
        resolve_advisor_command_arg("opus-x"),
        AdvisorCommand::Set(Some("claude-opus-5-5"))
    );
    assert_eq!(
        resolve_advisor_command_arg("Sonnet"),
        AdvisorCommand::Set(Some("claude-sonnet-5"))
    );
    assert_eq!(
        resolve_advisor_command_arg("fable.5"),
        AdvisorCommand::Set(Some("claude-fable-5"))
    );
    assert_eq!(
        resolve_advisor_command_arg("haiku"),
        AdvisorCommand::Invalid("haiku".into())
    );
    assert_eq!(
        resolve_advisor_command_arg("(active)"),
        AdvisorCommand::Invalid("(active)".into())
    );
}

#[test]
fn badge_advisor_label_shortens_ids() {
    assert_eq!(badge_advisor_label(""), None);
    assert_eq!(
        badge_advisor_label("claude-opus-5-5").as_deref(),
        Some("opus 5.5")
    );
    assert_eq!(
        badge_advisor_label("claude-haiku-4-20250514").as_deref(),
        Some("haiku-4")
    );
    assert_eq!(
        badge_advisor_label("claude-a-very-long-custom-model").as_deref(),
        Some("a-very-long-cu\u{2026}")
    );
}

#[test]
fn handle_send_declines_a_pending_ask_first() {
    let f = SendFacts {
        pending_ask: Some("ask-1".into()),
        ..facts()
    };
    let a = send("hello", &f);
    assert_eq!(
        a[0],
        Action::DeclineAsk {
            request_id: "ask-1".into()
        }
    );
    assert_eq!(sent(&a)[0].0, "hello");
    // Before a slash command too.
    let a = send("/foo", &f);
    assert!(matches!(a[0], Action::DeclineAsk { .. }));
}

#[test]
fn handle_send_announces_a_message_sent_mid_turn() {
    let f = SendFacts {
        pending: true,
        ..facts()
    };
    let a = send("hello", &f);
    assert_eq!(a[0], Action::Announce("Message queued.".into()));
    // A slash command doesn't announce.
    assert!(
        !send("/compact", &f)
            .iter()
            .any(|a| matches!(a, Action::Announce(_)))
    );
    assert!(
        !send("hello", &facts())
            .iter()
            .any(|a| matches!(a, Action::Announce(_)))
    );
}

#[test]
fn handle_send_flags_sdk_and_init_commands_as_slash_sends() {
    for text in ["/compact", "/compact focus", "/deploy x", "/compact --help"] {
        let a = send(text, &facts());
        let s = sent(&a);
        assert_eq!(s.len(), 1, "{text}");
        assert_eq!(s[0].0, text);
        assert!(
            s[0].1.as_slash_command && s[0].1.reports_failure_inline && s[0].2,
            "{text}"
        );
    }
}

#[test]
fn handle_send_sends_prose_that_isnt_a_command_head() {
    for text in [
        "/usr/bin/x",
        "/ leading space",
        "//double",
        "/--flag",
        "hello",
    ] {
        let a = send(text, &facts());
        let s = sent(&a);
        assert_eq!(s.len(), 1, "{text}");
        assert!(
            !s[0].1.as_slash_command && s[0].1.reports_failure_inline,
            "{text}"
        );
    }
    // An image makes a slash command text.
    let a = handle_send("/compact", true, false, &facts());
    assert!(
        matches!(&a[0], Action::Send { images: true, opts: Some(o), .. } if !o.as_slash_command)
    );
}

#[test]
fn handle_send_toasts_an_unknown_command() {
    let a = send("/foo bar", &facts());
    assert_eq!(
        toasts(&a),
        ["Unknown command: /foo \u{2014} type / to see what's available"]
    );
    assert!(sent(&a).is_empty());
}

#[test]
fn handle_send_opens_help_for_help_and_dash_dash_help() {
    let help = |t: &str| {
        send(t, &facts()).into_iter().find_map(|a| match a {
            Action::Host(Host::Help { topic }) => Some(topic),
            _ => None,
        })
    };
    assert_eq!(help("/help"), Some(None));
    assert_eq!(help("/help compact"), Some(Some("compact".into())));
    assert_eq!(help("/clear --help"), Some(Some("clear".into())));
    assert_eq!(help("/reset -h"), Some(Some("clear".into())));
    // The engine answers an SDK command's `--help`, and `/fast`'s.
    assert_eq!(help("/compact --help"), None);
    assert_eq!(help("/fast --help"), None);
}

#[test]
fn handle_send_opens_the_fast_picker_only_when_claimed() {
    let claimed = SendFacts {
        picker: PickerClaim {
            open: true,
            fast: true,
        },
        ..facts()
    };
    assert_eq!(
        send("/fast", &claimed),
        [Action::Host(Host::ModelPicker { fast: true })]
    );
    assert!(sent(&send("/fast", &facts()))[0].1.as_slash_command);
    assert!(sent(&send("/fast on", &claimed))[0].1.as_slash_command);
}

#[test]
fn handle_send_runs_the_users_command_over_a_builtin_dialog() {
    let f = SendFacts {
        sdk_commands: Some(vec![SdkCommand {
            name: "usage".into(),
            ..SdkCommand::default()
        }]),
        ..facts()
    };
    assert!(sent(&send("/usage", &f))[0].1.as_slash_command);
    assert_eq!(
        send("/usage", &facts()),
        [Action::Host(Host::Navigate("/usage".into()))]
    );
}

#[test]
fn handle_send_toasts_an_external_command() {
    assert_eq!(
        toasts(&send("/voice", &facts())),
        ["/voice is the terminal CLI's voice dictation mode"]
    );
}

#[test]
fn run_native_reports_an_unknown_id() {
    let mut out = Vec::new();
    assert!(!run_native("nope", "", &facts(), &mut out));
    assert!(out.is_empty());
}

#[test]
fn run_native_color_sets_saves_and_toasts() {
    let a = send("/color red", &facts());
    assert_eq!(
        a[0],
        Action::PromptColor {
            session_id: "s-1".into(),
            color: Some(PromptColor::Red)
        }
    );
    assert!(
        matches!(&a[1], Action::Fetch { method: "POST", url, body: Some(b), .. }
        if url == "/api/sessions/s-1/prompt-color" && b == "{\"color\":\"red\"}")
    );
    assert_eq!(toasts(&a), ["Session color set to: red"]);
    // A bare `/color` never repeats the current one.
    let f = SendFacts {
        prompt_color: Some(PromptColor::Red),
        random: 0.0,
        ..facts()
    };
    assert!(matches!(
        send("/color", &f)[0],
        Action::PromptColor {
            color: Some(PromptColor::Orange),
            ..
        }
    ));
}

#[test]
fn run_native_clear_makes_a_session_and_remembers_the_old_one() {
    let a = send("/clear", &facts());
    assert_eq!(
        a[0],
        Action::Call {
            call: SessionCall::CreateNewSession,
            then: Some(Then::Cleared {
                old: Some("s-1".into())
            })
        }
    );
    assert_eq!(toasts(&a), ["New session \u{2014} /rewind to return"]);
    let then = Then::Cleared {
        old: Some("s-1".into()),
    };
    assert_eq!(
        settle(&then, Settled::Call(Some(&json!("s-2")))),
        [Action::ClearedFrom {
            session: "s-2".into(),
            from: "s-1".into()
        }]
    );
    assert!(settle(&then, Settled::Call(Some(&Value::Null))).is_empty());
    assert!(settle(&then, Settled::Call(None)).is_empty());
}

#[test]
fn run_native_rewind_goes_back_after_a_clear() {
    let f = SendFacts {
        cleared_from: Some("old 1".into()),
        ..facts()
    };
    let a = send("/rewind", &f);
    assert_eq!(
        a[..2],
        [
            Action::ForgetClearedFrom {
                session: Some("s-1".into())
            },
            Action::Host(Host::Navigate("/?session=old%201".into()))
        ]
    );
    let typed = SendFacts {
        has_user_messages: true,
        ..f
    };
    assert_eq!(
        toasts(&send("/rewind", &typed)),
        ["Hover any user message and click \u{21ba} Rewind here"]
    );
}

#[test]
fn run_native_model_and_effort_use_the_picker_when_claimed() {
    let claimed = SendFacts {
        picker: PickerClaim {
            open: true,
            fast: false,
        },
        ..facts()
    };
    assert_eq!(
        send("/model", &claimed),
        [Action::Host(Host::ModelPicker { fast: false })]
    );
    assert_eq!(
        send("/effort", &claimed),
        [Action::Host(Host::ModelPicker { fast: false })]
    );
    assert_eq!(
        toasts(&send("/model", &facts())),
        ["Pass a model id, e.g. /model claude-sonnet-4-6"]
    );
    let a = send("/model claude-x", &facts());
    assert_eq!(
        a[0],
        Action::Call {
            call: SessionCall::SetModel {
                model: "claude-x".into(),
                source: "chat_command".into()
            },
            then: None
        }
    );
}

#[test]
fn run_native_effort_notes_a_wait() {
    let f = SendFacts {
        effort_waits: vec![("max".into(), true)],
        ..facts()
    };
    let a = send("/effort max s", &f);
    assert_eq!(
        toasts(&a),
        ["Effort set to max (this session only) \u{b7} may wait for your next message"]
    );
}

#[test]
fn run_native_plan_sends_the_rest_once_the_mode_is_on() {
    let a = send("/plan", &facts());
    assert!(
        matches!(&a[0], Action::Call { call: SessionCall::SetPermissionMode { mode }, .. } if mode == "plan")
    );
    let a = send("/plan do it", &facts());
    let [
        Action::Call {
            call: SessionCall::EnterPlan,
            then: Some(then),
        },
    ] = a.as_slice()
    else {
        panic!("{a:?}");
    };
    let on = settle(then, Settled::Call(Some(&json!({ "ok": true }))));
    assert_eq!(sent(&on), [("do it", SendOpts::default(), true)]);
    for lost in [Some(json!({ "ok": false, "error": "offline" })), None] {
        let off = settle(then, Settled::Call(lost.as_ref()));
        assert!(sent(&off).is_empty(), "{off:?}");
        assert!(matches!(off.last(), Some(Action::Undelivered { .. })));
    }
}

fn goal_start(delivered: bool, send_if_goal_fails: bool) -> GoalStart {
    GoalStart {
        send_text: "ship [Image #1]".into(),
        images: true,
        announce: true,
        send_if_goal_fails,
        reports_failure_inline: delivered,
        inline_pastes: Vec::new(),
        started_on: "s-1".into(),
        delivered,
    }
}

#[test]
fn settle_goal_start_announces_then_starts_claude() {
    let then = Then::GoalStart(goal_start(false, false));
    let a = settle(&then, Settled::Call(Some(&json!({"ok": true}))));
    // CC 2.1.354: the toast first, then the send, for the session it began on.
    assert_eq!(toasts(&a), ["Goal set \u{2014} starting Claude"]);
    assert!(matches!(
        &a[1],
        Action::Send { text, images: true, opts: Some(o), expect_session: Some(s), delivered: false }
            if text == "ship [Image #1]" && o.from_goal && s == "s-1"
    ));
    let failed = settle(
        &then,
        Settled::Call(Some(&json!({"ok": false, "error": "x"}))),
    );
    assert_eq!(toasts(&failed), ["Goal failed: x"]);
    assert_eq!(failed.len(), 1);
}

#[test]
fn a_failed_goal_start_is_undelivered_unless_it_sends_anyway() {
    let fail = json!({"ok": false, "error": "x"});
    let a = settle(
        &Then::GoalStart(goal_start(true, false)),
        Settled::Call(Some(&fail)),
    );
    assert_eq!(a.last(), Some(&Action::Undelivered { error: "unknown" }));
    // The banner's editor (`sendIfGoalFails`) sends with no announce.
    let a = settle(
        &Then::GoalStart(goal_start(false, true)),
        Settled::Call(Some(&fail)),
    );
    assert_eq!(toasts(&a), ["Goal failed: x"]);
    assert!(matches!(a.last(), Some(Action::Send { .. })));
    // A rejected `setGoal` throws out of `startGoal`: no toast.
    let a = settle(
        &Then::GoalStart(goal_start(true, true)),
        Settled::Call(None),
    );
    assert_eq!(a, [Action::Undelivered { error: "unknown" }]);
}

#[test]
fn goal_text_of_drops_tokens_and_their_space() {
    assert_eq!(goal_text_of("fix it [Image #1]"), "fix it");
    assert_eq!(goal_text_of("[Image #1] fix [Image #22] it"), "fix it");
    assert_eq!(goal_text_of("a  [Image #3]b"), "a b");
    assert_eq!(
        goal_text_of("[Image #] [Image #x] [image #1]"),
        "[Image #] [Image #x] [image #1]"
    );
    assert_eq!(goal_text_of("  a\n    b [Image #1]"), "a\n    b");
    assert_eq!(goal_text_of("caf\u{e9}[Image #4]\u{e9}"), "caf\u{e9}\u{e9}");
}

#[test]
fn goal_command_with_images_needs_images_and_an_objective() {
    let none = |_: &str| false;
    let g = goal_command_with_images("  /goal match [Image #1] ", 1, none).unwrap();
    assert_eq!(
        (g.goal_text.as_str(), g.send_text.as_str()),
        ("match", "match [Image #1]")
    );
    let g = goal_command_with_images("[Image #1]\t/objective it", 1, none).unwrap();
    assert_eq!(
        (g.goal_text.as_str(), g.send_text.as_str()),
        ("it", "[Image #1]\tit")
    );
    // No image: the ordinary `/goal` dispatch.
    assert_eq!(goal_command_with_images("/goal x", 0, none), None);
    for no in [
        "/goal",
        "/goal clear",
        "/goal -H",
        "/goal [Image #1]",
        "/goals x",
        "x /goal y",
        "/ goal x",
    ] {
        assert_eq!(goal_command_with_images(no, 2, none), None, "{no}");
    }
    assert_eq!(
        goal_command_with_images("/goal x", 1, |h| h == "goal"),
        None
    );
}

/// `planGoalSubmit` (cc-parity-2.1.354-goal-image.test.ts, "planGoalSubmit
/// (goal-banner composer)").
#[test]
fn plan_goal_submit_never_clears_the_goal_for_an_image() {
    let set = |t: &str| GoalSubmitPlan::SetGoal {
        goal_text: t.into(),
    };
    assert_eq!(
        plan_goal_submit("fix the header [Image #1]", 1),
        set("fix the header")
    );
    assert_eq!(plan_goal_submit("  fix it  ", 0), set("fix it"));
    assert_eq!(plan_goal_submit("", 1), GoalSubmitPlan::SendOnly);
    assert_eq!(plan_goal_submit("[Image #1] ", 1), GoalSubmitPlan::SendOnly);
    assert_eq!(plan_goal_submit("   ", 0), GoalSubmitPlan::None);
    assert_eq!(
        plan_goal_submit("  step one\n    indented  detail  ", 0),
        set("step one\n    indented  detail")
    );
    assert_eq!(
        plan_goal_submit("literal [Image #1] text", 0),
        set("literal [Image #1] text")
    );
}

#[test]
fn goal_with_an_image_sets_the_goal_before_the_send() {
    let a = handle_send("/goal match it [Image #1]", true, false, &facts());
    assert_eq!(
        a,
        [Action::Call {
            call: SessionCall::SetGoal {
                text: "match it".into()
            },
            then: Some(Then::GoalStart(GoalStart {
                send_text: "match it [Image #1]".into(),
                images: true,
                announce: true,
                send_if_goal_fails: false,
                reports_failure_inline: true,
                inline_pastes: Vec::new(),
                started_on: facts().session_id.unwrap(),
                delivered: true,
            })),
        }]
    );
    let no = SendFacts {
        session_id: None,
        ..facts()
    };
    let a = handle_send("/goal match it", true, false, &no);
    assert_eq!(toasts(&a), ["No active session"]);
    assert_eq!(
        a.last(),
        Some(&Action::Undelivered {
            error: "no session"
        })
    );
}

#[test]
fn settle_fetches_read_the_reply_as_the_ts() {
    let reply = |status: u16, body: &str| FetchOutcome::Response {
        status,
        body: body.into(),
    };
    let net = FetchOutcome::Failed("x".into());
    let t = |then: &Then, o: &FetchOutcome| {
        settle(then, Settled::Fetch(o))
            .into_iter()
            .filter_map(|a| match a {
                Action::Toast { text, .. } => Some(text),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(t(&Then::Reloaded, &reply(503, "")), ["Reload failed: 503"]);
    assert_eq!(t(&Then::Reloaded, &reply(200, "nope")), ["Reload failed"]);
    assert_eq!(t(&Then::Reloaded, &net), ["Reload failed"]);
    let style = Then::OutputStyle { raw: "X".into() };
    assert_eq!(
        t(&style, &reply(400, "{\"error\":3}")),
        ["Output style change failed: 3"]
    );
    assert_eq!(t(&style, &net), ["Output style change failed"]);
    let dir = Then::AddDir { dir: "/d".into() };
    assert_eq!(t(&dir, &reply(500, "x")), ["add-dir failed: 500"]);
    let fork = Then::Forked { title: None };
    assert_eq!(t(&fork, &reply(200, "{\"sessionId\":7}")), ["Fork failed"]);
}

#[test]
fn form_encode_matches_url_search_params() {
    assert_eq!(form_encode("a b+c/\u{e9}*-._~"), "a+b%2Bc%2F%C3%A9*-._%7E");
}

#[test]
fn send_facts_of_reads_the_session() {
    let mut s = ChatState::new("tab");
    s.session_id = Some("s-9".into());
    s.pending = true;
    s.pending_asks.push(Prompt(json!({"requestId": "ask-7"})));
    s.slash_commands = vec!["compact".into()];
    s.effort = json!("high");
    s.applied_effort = Some(Value::Null);
    let mut a = DisplayMessage::new("a1", Role::Assistant, vec![DisplayBlock::text("one")]);
    a.blocks.push(DisplayBlock::text("two"));
    s.messages
        .push(DisplayMessage::new("u1", Role::User, vec![DisplayBlock::text("q")]).into());
    s.messages.push(a.into());
    let f = SendFacts::of(&s);
    assert_eq!(f.session_id.as_deref(), Some("s-9"));
    assert!(f.pending && f.has_user_messages && !f.has_goal);
    assert_eq!(f.pending_ask.as_deref(), Some("ask-7"));
    assert_eq!(f.last_assistant_text.as_deref(), Some("one\ntwo"));
    assert_eq!(f.effort.as_deref(), Some("high"));
    assert_eq!(f.applied_effort, None);
    assert_eq!(f.effort_waits.len(), helpers::effort_levels().len());
    assert!(f.is_electron);
}

#[test]
fn a_command_head_is_named_by_the_sessions_aliases_and_by_one_match_in_any_case() {
    // GF1076.
    let sdk = |name: &str, aliases: &[&str]| SdkCommand {
        name: name.into(),
        aliases: Some(aliases.iter().map(|a| (*a).to_owned()).collect()),
        ..SdkCommand::default()
    };
    let f = SendFacts {
        slash_commands: vec!["Deploy".into(), "deploy".into(), "Lint".into()],
        sdk_commands: Some(vec![sdk("agents-list", &["peers"])]),
        ..facts()
    };
    let head = |t: &str| command_head(t, false, &f);
    assert_eq!(head("/peers all"), CommandHead::AsTyped);
    assert!(matches!(&send("/peers all", &f)[..],
        [Action::Send { text, opts: Some(o), .. }] if text == "/peers all" && o.as_slash_command));
    assert_eq!(head("/PEERS all"), CommandHead::Named("/peers all".into()));
    assert_eq!(head("/lint  x"), CommandHead::Named("/Lint  x".into()));
    // Two commands differ only in case: neither is picked.
    assert!(matches!(head("/DEPLOY"), CommandHead::Unknown(_)));
    assert!(matches!(head("/nope"), CommandHead::Unknown(_)));
    for t in ["/etc/hosts is wrong", "hello /nope", "/deploy"] {
        assert_eq!(head(t), CommandHead::AsTyped, "{t}");
    }
}

#[test]
fn a_turned_off_advisor_only_says_so_or_clears() {
    let mut state = ChatState::new("tab");
    state.session_id = Some("s-1".into());
    state.advisor_available = Some(false);
    let f = SendFacts::of(&state);
    for typed in ["/advisor", "/advisor opus", "/advisor nope"] {
        let a = send(typed, &f);
        assert_eq!(toasts(&a), [claudius_core::advisor::OFF_NOTICE], "{typed}");
        assert!(
            !a.iter()
                .any(|a| matches!(a, Action::Call { .. } | Action::Host(_))),
            "{typed}: {a:?}"
        );
    }
    assert_eq!(toasts(&send("/advisor off", &f)), ["Advisor off"]);
}

/// GF682: a page that a chat's command opens acts on that chat.
#[test]
fn a_page_opened_from_a_chat_ranks_it_first() {
    for id in ["permissions", "mcp", "agents", "plugin"] {
        let chat = format!("gf682-{id}");
        let f = SendFacts {
            session_id: Some(chat.clone()),
            ..SendFacts::default()
        };
        run_native(id, "", &f, &mut Vec::new());
        assert_eq!(claudius_core::last_chat::rank(Some(&chat)), 0, "{id}");
    }
}

#[test]
fn add_dir_in_a_chat_without_a_folder_asks_for_a_message_first() {
    for cwd in [Value::Null, json!("")] {
        let f = SendFacts { cwd, ..facts() };
        let out = send("/add-dir /some/path", &f);
        assert_eq!(toasts(&out), [CHAT_NOT_RUNNING]);
        assert!(!out.iter().any(|a| matches!(a, Action::Fetch { .. })));
    }
}
