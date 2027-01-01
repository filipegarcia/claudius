//! `tests/unit/permission-rule-lint.test.ts`, ported case for case, plus
//! the edges of the hand-spelled patterns (JS `\s`, `.` and line
//! terminators, `\d`, the escapes) and `RuleLints`' allow-only order.

use claudius_permissions::lint::*;
use claudius_permissions::types::RuleKind;

fn scoped(tool: &'static str, suggestion: &'static str) -> Option<UnsupportedScopedRule> {
    Some(UnsupportedScopedRule { tool, suggestion })
}

fn bash(command: &str) -> Option<BashWildcardWarning> {
    Some(BashWildcardWarning {
        command: command.into(),
    })
}

fn env_cmd(rule: &str) -> Option<String> {
    lint_bash_env_wildcard_rule(rule).map(|w| w.command)
}

#[test]
fn windows_path_paren() {
    assert_eq!(
        lint_windows_path_paren("Edit(C:\\dir\\(name)\\**)"),
        Some(WindowsPathParenWarning { sequence: "\\(" })
    );
    assert_eq!(
        lint_windows_path_paren("Read(C:\\a\\)b)"),
        Some(WindowsPathParenWarning { sequence: "\\)" })
    );
    assert_eq!(lint_windows_path_paren("Edit(C:/dir/(name)/**)"), None);
    assert_eq!(lint_windows_path_paren("Read(./src/**)"), None);
    assert_eq!(lint_windows_path_paren("Bash(git commit *)"), None);
    // `\(` wins when both are there, and the rule isn't trimmed.
    assert_eq!(
        lint_windows_path_paren("x\\) y\\("),
        Some(WindowsPathParenWarning { sequence: "\\(" })
    );
}

/// `tests/unit/cc-parity-2.1.354-mcp-drive-path.test.ts`, case for case.
#[test]
fn mcp_drive_path_rule() {
    for (rule, drive, suggestion) in [
        (
            "mcp__fs__read_file(C:/repo/**)",
            "C",
            "mcp__fs__read_file(path:C:/repo/**)",
        ),
        (
            "mcp__fs__read_file(c:\\repo\\**)",
            "c",
            "mcp__fs__read_file(path:c:\\repo\\**)",
        ),
        (
            "  mcp__fs__write_file(D:/data/*)  ",
            "D",
            "mcp__fs__write_file(path:D:/data/*)",
        ),
    ] {
        assert_eq!(
            lint_mcp_drive_path_rule(rule),
            Some(McpDrivePathWarning {
                rule: rule.trim().into(),
                drive: drive.into(),
                suggestion: suggestion.into(),
            }),
            "{rule:?}"
        );
    }
    // A warning, not a refusal: the engine loads such a deny / ask rule.
    for kind in [RuleKind::Deny, RuleKind::Ask] {
        assert_eq!(
            validate_permission_rule("mcp__fs__read_file(C:/repo/**)", kind),
            PermissionRuleCheck::Valid
        );
    }
    for rule in [
        "mcp__fs__read_file(path:C:/repo/**)",
        "mcp__github__create_pull_request(repo:acme*)",
        "mcp__fs__read_file(C:repo)",
        "mcp__fs__read_file(CD:/x)",
        "mcp__fs__read_file",
        "mcp__fs(C:/repo/**)",
        "mcp__fs__*(C:/repo/**)",
        "Read(C:/repo/**)",
        "Edit(//c/repo/**)",
        "mcp__fs__read_file(C:/repo/**) trailing",
        // Edges of the hand-spelled pattern: an empty tool name, a
        // non-ASCII letter, `:` then neither slash, a too-short content.
        "mcp__fs__(C:/x)",
        "mcp__fs__t(\u{e9}:/x)",
        "mcp__fs__t(C:|x)",
        "mcp__fs__t(C:)",
    ] {
        assert_eq!(lint_mcp_drive_path_rule(rule), None, "{rule:?}");
    }
}

#[test]
fn permission_rule() {
    assert_eq!(
        lint_permission_rule("Write(./src/**)"),
        scoped("Write", "Edit(path)")
    );
    assert_eq!(
        lint_permission_rule("NotebookEdit(./notebooks/**/*.ipynb)"),
        scoped("NotebookEdit", "Edit(path)")
    );
    assert_eq!(
        lint_permission_rule("Glob(./src/**)"),
        scoped("Glob", "Read(path)")
    );
    for ok in [
        "Write",
        "Glob",
        "NotebookEdit",
        "Edit(./src/**/*.ts)",
        "Read(./src/**)",
        "Bash(npm run *)",
        "",
        "mcp__server__tool",
        "Write(unterminated",
        "write(./x)",
        // The tool starts the rule.
        "Edit(./Write(x))",
    ] {
        assert_eq!(lint_permission_rule(ok), None, "{ok}");
    }
    assert_eq!(
        lint_permission_rule("  Write(./src/**)  "),
        scoped("Write", "Edit(path)")
    );
    // JS trim: a no-break space and a BOM go too.
    assert_eq!(
        lint_permission_rule("\u{a0}\u{feff}Glob(x)\u{3000}"),
        scoped("Glob", "Read(path)")
    );
}

#[test]
fn bash_wildcard() {
    assert_eq!(
        lint_bash_wildcard_rule("Bash(git * main)"),
        bash("git * main")
    );
    assert_eq!(
        lint_bash_wildcard_rule("Bash(git * origin main)"),
        bash("git * origin main")
    );
    for ok in [
        "Bash(npm run *)",
        "Bash(git commit *)",
        "Bash(*)",
        "Bash(git status)",
        "Bash",
        "Read(./src/**)",
        "mcp__server__tool",
        "",
        "Bash(unterminated",
        "Bash()",
        "Bash(   )",
        // `*` glued to a word isn't the `*` token.
        "Bash(git *x main)",
        // JS `.` stops at a line terminator.
        "Bash(git *\nmain)",
        "Bash(git * main\u{2028})",
    ] {
        assert_eq!(lint_bash_wildcard_rule(ok), None, "{ok:?}");
    }
    assert_eq!(
        lint_bash_wildcard_rule("  Bash(git * main)  "),
        bash("git * main")
    );
    // The inner text is trimmed; `\s+` splits on any JS whitespace.
    assert_eq!(
        lint_bash_wildcard_rule("Bash( git\t*\u{a0}main )"),
        bash("git\t*\u{a0}main")
    );
}

#[test]
fn trailing_garbage() {
    let t = |s: &str| Some(TrailingGarbageWarning { trailing: s.into() });
    assert_eq!(lint_trailing_garbage_rule("Bash(ls) x"), t("x"));
    assert_eq!(lint_trailing_garbage_rule("Bash(ls)x"), t("x"));
    assert_eq!(lint_trailing_garbage_rule("Bash(ls) a b "), t("a b"));
    for ok in [
        "Bash(ls)",
        "Write(./src/**)",
        "Bash",
        "",
        "Bash(ls)   ",
        "Edit(C:\\dir\\(name)\\**)",
        "Bash(unterminated",
        // A `)` with no `(` at all isn't a scoped rule.
        "Bash) x",
    ] {
        assert_eq!(lint_trailing_garbage_rule(ok), None, "{ok:?}");
    }
}

#[test]
fn bash_env_wildcard() {
    assert_eq!(
        lint_bash_env_wildcard_rule("Bash(PORT=* npm run dev)"),
        Some(BashEnvWildcardWarning {
            rule: "Bash(PORT=* npm run dev)".into(),
            command: "npm".into(),
        })
    );
    assert_eq!(
        env_cmd("  Bash(A=1 B=x* make build)  ").as_deref(),
        Some("make")
    );
    assert_eq!(
        lint_bash_env_wildcard_rule("  Bash(A=1 B=x* make build)  ").map(|w| w.rule),
        Some("Bash(A=1 B=x* make build)".into())
    );
    assert_eq!(
        env_cmd("Bash(PATH+=* node app.js)").as_deref(),
        Some("node")
    );
    assert_eq!(env_cmd("Bash(ENV=* npm*)").as_deref(), Some("npm"));
    assert_eq!(env_cmd("Bash(_X1=* go)").as_deref(), Some("go"));
    assert_eq!(env_cmd("Bash(MY_VAR_2=* npm)").as_deref(), Some("npm"));
    // A run of whitespace is one separator.
    assert_eq!(
        env_cmd("Bash(PORT=*  \t npm run dev)").as_deref(),
        Some("npm")
    );
    for ok in [
        "Bash(npm run dev --port=*)",
        "Bash(NODE_ENV=production npm run *)",
        "Bash(NODE_ENV*)",
        "Bash(PORT=*)",
        "Bash(PORT=* *)",
        "Bash(PORT=* | tee x)",
        "Bash(PORT=* ; ls)",
        "Bash(PORT=* 2>x)",
        "Bash(PORT=* 12<x)",
        "Bash(PORT=\\* npm run dev)",
        "Bash(PORT=*:*)",
        // The legacy `:*` suffix opts out, whatever comes before it.
        "Bash(PORT=* npm:*)",
        "Bash(PORT=* &x)",
        "Bash(PORT=* <x)",
        "Bash(PORT=* >x)",
        "Bash",
        "Read(PORT=* npm)",
        // Not assignments: a leading digit, a `-`, a bare `+=` / `=`.
        "Bash(1A=* npm)",
        "Bash(A-B=* npm)",
        "Bash(=* npm)",
        "Bash(PORT=* \n npm)",
    ] {
        assert_eq!(lint_bash_env_wildcard_rule(ok), None, "{ok:?}");
    }
    // `2x` isn't an fd redirect: the command is `2x`.
    assert_eq!(env_cmd("Bash(A=* 2x)").as_deref(), Some("2x"));
    // `\\` unescapes to one backslash first, which then escapes the `*`;
    // four leave two, which escape each other, and the `*` counts.
    assert_eq!(env_cmd("Bash(A=\\\\* go)"), None);
    assert_eq!(env_cmd("Bash(A=\\\\\\\\* go)").as_deref(), Some("go"));
    // Unescaped as the engine reads it.
    assert_eq!(
        env_cmd("Bash(PORT=* run\\(x\\))").as_deref(),
        Some("run(x)")
    );
    assert_eq!(env_cmd("Bash(A=* x\\\\y)").as_deref(), Some("x\\y"));
}

#[test]
fn rule_lints_are_allow_only_for_the_bash_wildcards() {
    let rule = "Bash(PORT=* git * main)";
    let allow = RuleLints::of(rule, true);
    assert!(allow.env.is_some());
    // The env lint wins over the subcommand one.
    assert_eq!(allow.bash, None);
    let deny = RuleLints::of(rule, false);
    assert_eq!(deny.env, None);
    assert_eq!(deny.bash, None);
    assert!(deny.is_empty());
    let sub = RuleLints::of("Bash(git * main)", true);
    assert_eq!(sub.bash, bash("git * main"));
    assert_eq!(RuleLints::of("Bash(git * main)", false).bash, None);
    // The others apply to every kind.
    let all = RuleLints::of("Write(C:\\a\\(b)) x", false);
    assert!(all.scoped.is_none());
    assert!(all.trailing.is_some());
    assert!(all.windows.is_some());
    assert!(RuleLints::of("Write(./x)", false).scoped.is_some());
    // CC 2.1.354: the MCP drive-path lint for ask and deny only (page.tsx:603,
    // :619); an allow rule with parentheses is refused outright.
    let rule = "mcp__fs__read_file(C:/repo/**)";
    assert_eq!(RuleLints::of(rule, true).mcp_drive, None);
    assert!(RuleLints::of(rule, true).is_empty());
    let deny = RuleLints::of(rule, false);
    assert_eq!(
        deny.mcp_drive.as_ref().map(|l| l.suggestion.as_str()),
        Some("mcp__fs__read_file(path:C:/repo/**)")
    );
    assert!(!deny.is_empty());
}

#[test]
fn icon_titles_and_warning_texts() {
    let l = RuleLints::of("Write(./a) x\\(", true);
    let icons = l.icons();
    let ids: Vec<_> = icons.iter().map(|i| i.0).collect();
    assert_eq!(
        ids,
        [
            "permission-rule-trailing-garbage-warning-icon",
            "permission-rule-windows-paren-warning-icon"
        ]
    );
    assert_eq!(
        icons[0].1,
        "\"x\\(\" after the closing parenthesis never matches anything \u{2014} this rule is invalid"
    );
    let l = RuleLints::of("Glob(./src/**)", true);
    assert_eq!(
        l.icons(),
        [(
            "permission-rule-warning-icon",
            "Glob(path) isn't a supported path-scoped rule \u{2014} use Read(path) instead".into()
        )]
    );
    let w = l.warnings(false);
    let text: String = w[0].1.iter().map(|p| p.0.as_str()).collect();
    assert_eq!(
        text,
        "Glob(path) isn't a supported path-scoped rule \u{2014} use Read(path) instead. The rule will still save as typed."
    );
    let codes: Vec<_> = w[0]
        .1
        .iter()
        .filter(|p| p.1)
        .map(|p| p.0.as_str())
        .collect();
    assert_eq!(codes, ["Glob(path)", "Read(path)"]);
    let env = RuleLints::of("Bash(PORT=* npm run dev)", true);
    assert_eq!(
        env.icons()[0].1,
        "The * in a variable's value also matches spaces \u{2014} this rule can approve a different command that has \"npm\" later in the line. Use an exact value."
    );
    let text: String = env.warnings(false)[0]
        .1
        .iter()
        .map(|p| p.0.as_str())
        .collect();
    assert_eq!(
        text,
        "Bash(PORT=* npm run dev) has a * in a variable's value. A * also matches spaces, so this rule can also approve a different command that has npm later in the line, without a prompt. Give the variable an exact value instead. The rule will still save as typed."
    );
    let sub = RuleLints::of("Bash(git * main)", true);
    assert_eq!(
        sub.icons()[0].1,
        "The wildcard in \"git * main\" sits before a fixed word \u{2014} it also matches options inserted in between, not just the subcommand you intended"
    );
    let text: String = sub.warnings(false)[0]
        .1
        .iter()
        .map(|p| p.0.as_str())
        .collect();
    assert_eq!(
        text,
        "The wildcard in git * main sits before a fixed word \u{2014} it also matches options inserted in between (e.g. a flag), not just the subcommand you intended. The rule will still save as typed."
    );
    let win = RuleLints::of("Edit(C:\\d\\)", false);
    assert_eq!(
        win.icons()[0].1,
        "\"\\)\" is ambiguous against the rule's scope parenthesis \u{2014} use forward slashes (C:/dir/...) in Windows paths"
    );
    let text: String = win.warnings(false)[0]
        .1
        .iter()
        .map(|p| p.0.as_str())
        .collect();
    assert_eq!(
        text,
        "\\) is ambiguous against the rule's scope parenthesis \u{2014} in a Windows path use forward slashes (C:/dir/(name)/**). The rule will still save as typed."
    );
    // CC 2.1.354 (page.tsx:676-683, :804-817).
    let drive = RuleLints::of("mcp__fs__write_file(D:/data/**)", false);
    assert_eq!(
        drive.icons(),
        [(
            "permission-rule-mcp-drive-path-warning-icon",
            "This looks like a Windows path, not a parameter name \u{2014} an MCP rule's parentheses take param:value, e.g. mcp__fs__write_file(path:D:/data/**)".into()
        )]
    );
    let w = drive.warnings(false);
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].0, "permission-rule-mcp-drive-path-warning");
    assert_eq!(
        w[0].1,
        [
            ("This looks like a Windows path, not a parameter name \u{2014} an MCP rule's parentheses take ".into(), false),
            ("param:value".into(), true),
            (", e.g. ".into(), false),
            ("mcp__fs__write_file(path:D:/data/**)".into(), true),
            (". As typed, the parameter name is ".into(), false),
            ("D".into(), true),
            (". The rule will still save as typed.".into(), false),
        ]
    );
    let text: String = drive.warnings(true)[0]
        .1
        .iter()
        .map(|p| p.0.as_str())
        .collect();
    assert!(text.ends_with(
        "the parameter name is D. Claude Code would skip it at the next start, so it can't be added."
    ));
    // Last in the page's order, after the Windows-path lint.
    let both = RuleLints::of("mcp__fs__t(C:\\a\\(b))", false);
    let ids: Vec<_> = both.icons().iter().map(|i| i.0).collect();
    assert_eq!(
        ids,
        [
            "permission-rule-windows-paren-warning-icon",
            "permission-rule-mcp-drive-path-warning-icon"
        ]
    );
    let ids: Vec<_> = both.warnings(false).iter().map(|w| w.0).collect();
    assert_eq!(
        ids,
        [
            "permission-rule-windows-paren-warning",
            "permission-rule-mcp-drive-path-warning"
        ]
    );
    let trailing = RuleLints::of("Bash(ls) x", false);
    let text: String = trailing.warnings(true)[0]
        .1
        .iter()
        .map(|p| p.0.as_str())
        .collect();
    assert_eq!(
        text,
        "x after the closing parenthesis never matches anything \u{2014} this rule is invalid. Claude Code would skip it at the next start, so it can't be added."
    );
}

#[test]
fn validate_permission_rule_refusals() {
    const MCP_PARAM_ERR: &str = "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)";
    let refused: [(&str, RuleKind, &str); 20] = [
        ("   ", RuleKind::Deny, "Permission rule cannot be empty"),
        (
            "Bash(foo) bar",
            RuleKind::Deny,
            "Malformed Tool(content) rule",
        ),
        (
            "Bash(npm test",
            RuleKind::Allow,
            "Malformed Tool(content) rule",
        ),
        ("Bash)", RuleKind::Ask, "Malformed Tool(content) rule"),
        ("()", RuleKind::Deny, "Empty parentheses with no tool name"),
        ("Bash()", RuleKind::Deny, "Empty parentheses"),
        // CC 2.1.352 — allow rules, server-level rules, and wildcard-tool MCP
        // rules with parentheses all get the engine's single refusal reason.
        ("mcp__srv__tool(x)", RuleKind::Allow, MCP_PARAM_ERR),
        ("mcp__srv(x)", RuleKind::Deny, MCP_PARAM_ERR),
        ("mcp__srv(x)", RuleKind::Allow, MCP_PARAM_ERR),
        ("mcp__srv__*(x)", RuleKind::Ask, MCP_PARAM_ERR),
        (
            "rm -rf",
            RuleKind::Deny,
            "Tool names must start with uppercase",
        ),
        (
            "bash",
            RuleKind::Ask,
            "Tool names must start with uppercase",
        ),
        (
            "Edit(C:\\dir\\(name)\\**)",
            RuleKind::Allow,
            "Ambiguous \"\\(\" or \"\\)\" beside an unescaped parenthesis",
        ),
        (
            "Bash(:*)",
            RuleKind::Deny,
            "Prefix cannot be empty before :*",
        ),
        (
            "Read(src:*)",
            RuleKind::Deny,
            "The \":*\" syntax is only for Bash prefix rules",
        ),
        (
            "WebSearch(claude*)",
            RuleKind::Allow,
            "WebSearch does not support wildcards",
        ),
        (
            "WebFetch(https://example.com)",
            RuleKind::Allow,
            "WebFetch permissions use domain format, not URLs",
        ),
        (
            "WebFetch(example.com)",
            RuleKind::Deny,
            "WebFetch permissions must use \"domain:\" prefix",
        ),
        (
            "Bash*",
            RuleKind::Allow,
            "Wildcard tool name \"Bash*\" is not supported in allow rules",
        ),
        (
            "mcp__*",
            RuleKind::Allow,
            "Wildcard tool name \"mcp__*\" is not supported in allow rules",
        ),
    ];

    for (rule, kind, expected_error) in refused {
        match validate_permission_rule(rule, kind) {
            PermissionRuleCheck::Invalid { error, .. } => {
                assert_eq!(error, expected_error, "{rule} ({kind:?})");
            }
            PermissionRuleCheck::Valid => panic!("expected refusal for {rule} ({kind:?})"),
        }
    }

    assert_eq!(
        validate_permission_rule("rm -rf", RuleKind::Deny),
        PermissionRuleCheck::Invalid {
            error: "Tool names must start with uppercase".into(),
            suggestion: Some("Use \"Rm -rf\"".into()),
            examples: Vec::new(),
        }
    );

    assert_eq!(
        permission_rule_refusal_message(&validate_permission_rule("Bash()", RuleKind::Deny)),
        Some(
            "Empty parentheses. Either specify a pattern or use just \"Bash\" without parentheses. Examples: Bash, Bash(some-pattern)".into()
        )
    );
    assert_eq!(
        permission_rule_refusal_message(&validate_permission_rule(
            "Bash(npm test)",
            RuleKind::Allow
        )),
        None
    );

    // MCP nested server suggestion (on an allow rule) and non-file-tool ambiguous paren.
    let mcp = validate_permission_rule("mcp__srv__tool(x)", RuleKind::Allow);
    let msg = permission_rule_refusal_message(&mcp).unwrap();
    assert!(msg.contains("mcp__srv__tool__*"), "{msg}");
    let bash_paren = validate_permission_rule("Bash(C:\\tools\\(x86) *)", RuleKind::Allow);
    let msg = permission_rule_refusal_message(&bash_paren).unwrap();
    assert!(msg.contains("Double a backslash"), "{msg}");
}

#[test]
fn validate_permission_rule_mcp_param_rules() {
    const MCP_PARAM_ERR: &str = "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)";
    // CC 2.1.352: deny and ask rules on one named MCP tool's parameter load.
    for kind in [RuleKind::Deny, RuleKind::Ask] {
        assert_eq!(
            validate_permission_rule("mcp__github__create_pull_request(repo:acme*)", kind),
            PermissionRuleCheck::Valid,
            "{kind:?}"
        );
    }

    // Allow rule on one MCP tool's parameter is still refused with the 2.1.352 reason.
    match validate_permission_rule(
        "mcp__github__create_pull_request(repo:acme*)",
        RuleKind::Allow,
    ) {
        PermissionRuleCheck::Invalid {
            error,
            suggestion,
            examples,
        } => {
            assert_eq!(error, MCP_PARAM_ERR);
            let s = suggestion.unwrap();
            assert!(s.contains("without parentheses"), "{s}");
            assert!(s.contains("mcp__github__create_pull_request__*"), "{s}");
            assert!(examples.contains(&"mcp__github__create_pull_request".to_owned()));
        }
        PermissionRuleCheck::Valid => panic!("allow MCP parameter rule must be refused"),
    }

    // Server-level, wildcard-tool, and empty-tool MCP rules with parentheses
    // are refused in every kind with the same single 2.1.352 reason.
    for (rule, kind) in [
        ("mcp__github(repo:acme*)", RuleKind::Deny),
        ("mcp__github(repo:acme*)", RuleKind::Ask),
        ("mcp__github__*(repo:acme*)", RuleKind::Ask),
        ("mcp__github__create_*(repo:acme*)", RuleKind::Deny),
        ("mcp__github__(repo:acme*)", RuleKind::Deny),
    ] {
        match validate_permission_rule(rule, kind) {
            PermissionRuleCheck::Invalid {
                error, suggestion, ..
            } => {
                assert_eq!(error, MCP_PARAM_ERR, "{rule} ({kind:?})");
                assert!(
                    suggestion
                        .as_deref()
                        .is_some_and(|s| s.contains("without parentheses")),
                    "{rule} ({kind:?}): {suggestion:?}"
                );
            }
            PermissionRuleCheck::Valid => panic!("expected refusal for {rule} ({kind:?})"),
        }
    }

    // Empty parentheses still hit the empty-parentheses check first.
    match validate_permission_rule("mcp__github__create_pull_request()", RuleKind::Deny) {
        PermissionRuleCheck::Invalid { error, .. } => assert_eq!(error, "Empty parentheses"),
        PermissionRuleCheck::Valid => panic!("empty parens must be refused"),
    }

    // Plain MCP rules are unchanged.
    assert_eq!(
        validate_permission_rule("mcp__github__create_pull_request", RuleKind::Allow),
        PermissionRuleCheck::Valid
    );
    assert_eq!(
        validate_permission_rule("mcp__github", RuleKind::Deny),
        PermissionRuleCheck::Valid
    );
}

#[test]
fn validate_permission_rule_loaded() {
    let loaded: [(&str, RuleKind); 18] = [
        ("Bash", RuleKind::Allow),
        ("Bash(npm test)", RuleKind::Allow),
        ("Bash(*)", RuleKind::Allow),
        ("Bash(npm run *)", RuleKind::Allow),
        ("Read(./src/**)", RuleKind::Allow),
        ("Edit(C:/dir/(name)/**)", RuleKind::Allow),
        ("WebFetch(domain:example.com)", RuleKind::Allow),
        ("mcp__srv", RuleKind::Allow),
        ("mcp__srv__*", RuleKind::Allow),
        ("mcp__srv__tool", RuleKind::Deny),
        // Valid with an engine warning — the inline lints cover these.
        ("Write(./src/**)", RuleKind::Allow),
        ("Bash(git * main)", RuleKind::Allow),
        ("Bash(PORT=* npm run dev)", RuleKind::Allow),
        // Balanced escaped parentheses aren't ambiguous.
        ("Bash(echo \\(hi\\))", RuleKind::Allow),
        // Wildcard tool names are allow-only refusals.
        ("Bash*", RuleKind::Deny),
        ("mcp__*", RuleKind::Ask),
        // A tool name containing "_" skips the uppercase check.
        ("custom_tool", RuleKind::Allow),
        // The engine's parser reads "(foo)" as a tool literally named "(foo)".
        ("(foo)", RuleKind::Deny),
    ];

    for (rule, kind) in loaded {
        assert_eq!(
            validate_permission_rule(rule, kind),
            PermissionRuleCheck::Valid,
            "{rule} ({kind:?})"
        );
    }
}

#[test]
fn a_rule_on_an_mcp_parameter_names_it_and_its_value() {
    for kind in [RuleKind::Deny, RuleKind::Ask] {
        for bad in [
            "mcp__x__y(foo)",
            "mcp__x__y(*)",
            "mcp__x__y(repo:)",
            "mcp__x__y(https://a.b)",
            "mcp__x__y(c:\\repo)",
        ] {
            let got = validate_permission_rule(bad, kind);
            let said = permission_rule_refusal_message(&got).unwrap_or_default();
            assert!(said.contains("param:value"), "{bad}: {said}");
        }
        for good in ["mcp__x__y(repo:acme*)", "mcp__x__y( a.b-c : d)"] {
            assert_eq!(
                validate_permission_rule(good, kind),
                PermissionRuleCheck::Valid,
                "{good}"
            );
        }
    }
}
