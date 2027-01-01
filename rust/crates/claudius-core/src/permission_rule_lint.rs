//! Port of `lib/shared/permission-rule-lint.ts` (`validatePermissionRule` and
//! `permissionRuleRefusalMessage`, CC 2.1.332 + CC 2.1.352 MCP parameter rules).
//!
//! Refuses rules the Claude Code engine would skip at the next start (e.g.
//! `rm -rf`, `Bash()`, `Bash(:*)`, `mcp__srv__tool(x)` in allow, `Bash(ls) x`)
//! and formats the engine's refusal message (`error. suggestion. Examples: …`).

use claudius_agent::js;

/// Which permission rule list a rule is being added to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionRuleKind {
    Allow,
    Ask,
    Deny,
}

impl PermissionRuleKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "allow" => Some(Self::Allow),
            "ask" => Some(Self::Ask),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// Outcome of [`validate_permission_rule`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionRuleCheck {
    Valid,
    Invalid {
        error: String,
        suggestion: Option<String>,
        examples: Option<Vec<String>>,
    },
}

/// The engine's `Ls`: whether `bytes[i]` is preceded by an odd run of
/// backslashes.
fn is_escaped_at(bytes: &[u8], i: usize) -> bool {
    let mut n = 0usize;
    let mut j = i;
    while j > 0 && bytes[j - 1] == b'\\' {
        n += 1;
        j -= 1;
    }
    n % 2 != 0
}

fn first_unescaped(bytes: &[u8], ch: u8) -> Option<usize> {
    (0..bytes.len()).find(|&i| bytes[i] == ch && !is_escaped_at(bytes, i))
}

fn last_unescaped(bytes: &[u8], ch: u8) -> Option<usize> {
    (0..bytes.len())
        .rev()
        .find(|&i| bytes[i] == ch && !is_escaped_at(bytes, i))
}

fn count_unescaped(bytes: &[u8], ch: u8) -> usize {
    (0..bytes.len())
        .filter(|&i| bytes[i] == ch && !is_escaped_at(bytes, i))
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RuleShape<'a> {
    Bare,
    Malformed,
    Call {
        tool_name: &'a str,
        raw_content: &'a str,
    },
}

/// The engine's `kH`: `Tool`, `Tool(content)` ending at the last unescaped
/// `)`, or malformed.
fn parse_rule_shape(rule: &str) -> RuleShape<'_> {
    if !rule.contains('(') && !rule.contains(')') {
        return RuleShape::Bare;
    }
    let bytes = rule.as_bytes();
    let open = first_unescaped(bytes, b'(');
    let close = last_unescaped(bytes, b')');
    if open.is_none() && close.is_none() {
        return RuleShape::Bare;
    }
    let (Some(open), Some(close)) = (open, close) else {
        return RuleShape::Malformed;
    };
    let tool_name = &rule[..open];
    if close <= open || close != rule.len() - 1 || tool_name.contains(['(', ')']) {
        return RuleShape::Malformed;
    }
    RuleShape::Call {
        tool_name,
        raw_content: &rule[open + 1..close],
    }
}

struct ParsedRuleValue {
    tool_name: String,
    rule_content: Option<String>,
}

/// The engine's `rr`: the tool name and unescaped content (`Tool(*)` has none).
fn parse_rule_value(rule: &str, shape: RuleShape<'_>) -> ParsedRuleValue {
    let RuleShape::Call {
        tool_name,
        raw_content,
    } = shape
    else {
        return ParsedRuleValue {
            tool_name: rule.to_owned(),
            rule_content: None,
        };
    };
    if tool_name.is_empty() {
        return ParsedRuleValue {
            tool_name: rule.to_owned(),
            rule_content: None,
        };
    }
    if raw_content.is_empty() || raw_content == "*" {
        return ParsedRuleValue {
            tool_name: tool_name.to_owned(),
            rule_content: None,
        };
    }
    let rule_content = raw_content
        .replace("\\(", "(")
        .replace("\\)", ")")
        .replace("\\\\", "\\");
    ParsedRuleValue {
        tool_name: tool_name.to_owned(),
        rule_content: Some(rule_content),
    }
}

struct McpToolName<'a> {
    server_name: &'a str,
    tool_name: Option<&'a str>,
}

/// The engine's `_o`: `mcp__server` / `mcp__server__tool`.
fn parse_mcp_tool_name(name: &str) -> Option<McpToolName<'_>> {
    const PREFIX: &str = "mcp__";
    let rest = name.strip_prefix(PREFIX)?;
    match rest.find("__") {
        None => (!rest.is_empty()).then_some(McpToolName {
            server_name: rest,
            tool_name: None,
        }),
        Some(0) => None,
        Some(sep) => Some(McpToolName {
            server_name: &rest[..sep],
            tool_name: Some(&rest[sep + 2..]),
        }),
    }
}

/// Whether the parentheses of a rule on an MCP tool hold a parameter and a
/// value, as `repo:acme*`, and not a URL or a Windows path.
pub fn names_a_parameter(content: &str) -> bool {
    let content = js::trim(content);
    let lower = content.to_ascii_lowercase();
    let drive = matches!(lower.as_bytes(), [b'a'..=b'z', b':', b'\\', ..]);
    if drive || lower.starts_with("http://") || lower.starts_with("https://") {
        return false;
    }
    content.split_once(':').is_some_and(|(name, value)| {
        let name = js::trim(name);
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
            && !js::trim(value).is_empty()
    })
}

/// The engine's `GZn`: an allow rule must name the scope it widens.
fn wildcard_tool_name_refusal(tool_name: &str) -> Option<PermissionRuleCheck> {
    if !tool_name.contains('*') {
        return None;
    }
    if let Some(mcp) = parse_mcp_tool_name(tool_name)
        && !mcp.server_name.contains('*')
    {
        return None;
    }
    Some(PermissionRuleCheck::Invalid {
        error: format!("Wildcard tool name \"{tool_name}\" is not supported in allow rules"),
        suggestion: Some(
            "An allow pattern must name the scope it widens \u{2014} globs are permitted only in the tool position after a literal mcp__<server>__ prefix. Deny and ask rules accept wildcards anywhere"
                .into(),
        ),
        examples: Some(vec![
            "mcp__puppeteer__*".into(),
            "mcp__github__get_*".into(),
        ]),
    })
}

/// The engine's `zd`: a `\(` / `\)` beside an unescaped parenthesis that leaves
/// them unbalanced.
fn has_ambiguous_escaped_paren(content: &str) -> bool {
    let bytes = content.as_bytes();
    let has_escaped = (0..bytes.len()).any(|i| {
        bytes[i] == b'\\'
            && matches!(bytes.get(i + 1), Some(b'(' | b')'))
            && (i == 0 || bytes[i - 1] != b'\\')
    });
    has_escaped && count_unescaped(bytes, b'(') != count_unescaped(bytes, b')')
}

const FILE_PATTERN_TOOLS: [&str; 7] = [
    "Read",
    "Write",
    "Edit",
    "Glob",
    "NotebookRead",
    "NotebookEdit",
    "Cd",
];

/// The engine's per-tool content checks (`WebSearch`, `WebFetch`).
fn custom_content_refusal(tool_name: &str, content: &str) -> Option<PermissionRuleCheck> {
    if tool_name == "WebSearch" && (content.contains('*') || content.contains('?')) {
        return Some(PermissionRuleCheck::Invalid {
            error: "WebSearch does not support wildcards".into(),
            suggestion: Some("Use exact search terms without * or ?".into()),
            examples: Some(vec![
                "WebSearch(claude ai)".into(),
                "WebSearch(typescript tutorial)".into(),
            ]),
        });
    }
    if tool_name == "WebFetch" {
        if content.contains("://") || content.starts_with("http") {
            return Some(PermissionRuleCheck::Invalid {
                error: "WebFetch permissions use domain format, not URLs".into(),
                suggestion: Some("Use \"domain:hostname\" format".into()),
                examples: Some(vec![
                    "WebFetch(domain:example.com)".into(),
                    "WebFetch(domain:github.com)".into(),
                ]),
            });
        }
        if !content.starts_with("domain:") {
            return Some(PermissionRuleCheck::Invalid {
                error: "WebFetch permissions must use \"domain:\" prefix".into(),
                suggestion: Some("Use \"domain:hostname\" format".into()),
                examples: Some(vec![
                    "WebFetch(domain:example.com)".into(),
                    "WebFetch(domain:*.google.com)".into(),
                ]),
            });
        }
    }
    None
}

/// Whether the engine loads `rule` in the `kind` list. Mirrors `pme` in the
/// bundled CLI (CC 2.1.332 + CC 2.1.352 MCP parameter rules).
pub fn validate_permission_rule(rule: &str, kind: PermissionRuleKind) -> PermissionRuleCheck {
    if rule.is_empty() || js::trim(rule).is_empty() {
        return PermissionRuleCheck::Invalid {
            error: "Permission rule cannot be empty".into(),
            suggestion: None,
            examples: None,
        };
    }
    let shape = parse_rule_shape(rule);
    if shape == RuleShape::Malformed {
        return PermissionRuleCheck::Invalid {
            error: "Malformed Tool(content) rule".into(),
            suggestion: Some(
                "Rules take the form Tool or Tool(content) and must end at the closing \")\"; parentheses inside the content are literal"
                    .into(),
            ),
            examples: None,
        };
    }
    if let RuleShape::Call {
        tool_name,
        raw_content: "",
    } = shape
    {
        if tool_name.is_empty() {
            return PermissionRuleCheck::Invalid {
                error: "Empty parentheses with no tool name".into(),
                suggestion: Some("Specify a tool name before the parentheses".into()),
                examples: None,
            };
        }
        return PermissionRuleCheck::Invalid {
            error: "Empty parentheses".into(),
            suggestion: Some(format!(
                "Either specify a pattern or use just \"{tool_name}\" without parentheses"
            )),
            examples: Some(vec![
                tool_name.to_owned(),
                format!("{tool_name}(some-pattern)"),
            ]),
        };
    }

    let value = parse_rule_value(rule, shape);
    if let Some(mcp) = parse_mcp_tool_name(&value.tool_name) {
        if matches!(shape, RuleShape::Call { .. }) {
            // CC 2.1.352 — deny and ask rules on one named MCP tool's
            // parameter load; allow rules and server-level/wildcard rules with
            // parentheses are still skipped.
            let non_empty_tool = mcp.tool_name.filter(|t| !t.is_empty());
            if kind != PermissionRuleKind::Allow
                && non_empty_tool.is_some()
                && !value.tool_name.contains('*')
            {
                if names_a_parameter(value.rule_content.as_deref().unwrap_or_default()) {
                    return PermissionRuleCheck::Valid;
                }
                return PermissionRuleCheck::Invalid {
                    error: "The parentheses need a parameter and a value, as in mcp__server__tool(param:value)".into(),
                    suggestion: Some("To match every call, remove the parentheses".into()),
                    examples: None,
                };
            }
            let for_nested_server = non_empty_tool
                .filter(|t| !t.contains('*'))
                .map(|_| format!("{}__*", value.tool_name));
            let suggestion = match &for_nested_server {
                None => format!(
                    "Use \"{}\" without parentheses, or use \"mcp__{}__*\" for all tools",
                    value.tool_name, mcp.server_name
                ),
                Some(nested) => format!(
                    "Use \"{}\" without parentheses. For all tools of a server, use \"mcp__{}__*\" for the server \"{}\", or \"{nested}\" for a server named \"{}__{}\"",
                    value.tool_name,
                    mcp.server_name,
                    mcp.server_name,
                    mcp.server_name,
                    non_empty_tool.unwrap_or_default()
                ),
            };
            let mut examples = vec![
                format!("mcp__{}", mcp.server_name),
                format!("mcp__{}__*", mcp.server_name),
            ];
            if let Some(t) = non_empty_tool.filter(|t| *t != "*") {
                examples.push(format!("mcp__{}__{t}", mcp.server_name));
            }
            if let Some(nested) = for_nested_server {
                examples.push(nested);
            }
            return PermissionRuleCheck::Invalid {
                error: "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)".into(),
                suggestion: Some(suggestion),
                examples: Some(examples),
            };
        }
        if kind == PermissionRuleKind::Allow
            && let Some(wildcard) = wildcard_tool_name_refusal(&value.tool_name)
        {
            return wildcard;
        }
        return PermissionRuleCheck::Valid;
    }

    if value.tool_name.is_empty() {
        return PermissionRuleCheck::Invalid {
            error: "Tool name cannot be empty".into(),
            suggestion: None,
            examples: None,
        };
    }
    if kind == PermissionRuleKind::Allow
        && let Some(wildcard) = wildcard_tool_name_refusal(&value.tool_name)
    {
        return wildcard;
    }
    if !value.tool_name.contains('_')
        && let Some(first) = value.tool_name.chars().next()
    {
        let upper: String = first.to_uppercase().collect();
        if upper != first.to_string() {
            let rest = &value.tool_name[first.len_utf8()..];
            return PermissionRuleCheck::Invalid {
                error: "Tool names must start with uppercase".into(),
                suggestion: Some(format!("Use \"{upper}{rest}\"")),
                examples: None,
            };
        }
    }
    if let RuleShape::Call { raw_content, .. } = shape
        && has_ambiguous_escaped_paren(raw_content)
    {
        let is_file_tool = FILE_PATTERN_TOOLS.contains(&value.tool_name.as_str());
        let (suggestion, examples) = if is_file_tool {
            (
                "Write a Windows path with forward slashes, or spell a literal parenthesis as [(] or [)]",
                vec![
                    format!("{}(C:/Projects/(drafts)/**)", value.tool_name),
                    format!("{}(C:\\Projects\\[(]drafts)\\**)", value.tool_name),
                ],
            )
        } else {
            (
                "Double a backslash that is a path separator (\"\\\\(\"), and escape literal parentheses in pairs",
                vec![format!(
                    "{}(C:\\tools\\\\(x86)\\run.exe *)",
                    value.tool_name
                )],
            )
        };
        return PermissionRuleCheck::Invalid {
            error: "Ambiguous \"\\(\" or \"\\)\" beside an unescaped parenthesis".into(),
            suggestion: Some(suggestion.into()),
            examples: Some(examples),
        };
    }
    if let Some(ref content) = value.rule_content {
        if let Some(custom) = custom_content_refusal(&value.tool_name, content) {
            return custom;
        }
        if value.tool_name == "Bash" && content == ":*" {
            return PermissionRuleCheck::Invalid {
                error: "Prefix cannot be empty before :*".into(),
                suggestion: Some("Specify a command prefix before :*".into()),
                examples: Some(vec!["Bash(npm *)".into(), "Bash(git *)".into()]),
            };
        }
        if FILE_PATTERN_TOOLS.contains(&value.tool_name.as_str()) && content.contains(":*") {
            return PermissionRuleCheck::Invalid {
                error: "The \":*\" syntax is only for Bash prefix rules".into(),
                suggestion: Some("Use glob patterns like \"*\" or \"**\" for file matching".into()),
                examples: Some(vec![
                    format!("{}(*.ts) - matches .ts files", value.tool_name),
                    format!("{}(src/**) - matches all files in src", value.tool_name),
                    format!("{}(**/*.test.ts) - matches test files", value.tool_name),
                ]),
            };
        }
    }
    PermissionRuleCheck::Valid
}

/// The reason the engine logs for a refused rule: `error. suggestion. Examples: …`.
pub fn permission_rule_refusal_message(check: &PermissionRuleCheck) -> Option<String> {
    let PermissionRuleCheck::Invalid {
        error,
        suggestion,
        examples,
    } = check
    else {
        return None;
    };
    let mut msg = error.clone();
    if let Some(s) = suggestion {
        msg.push_str(". ");
        msg.push_str(s);
    }
    if let Some(ex) = examples.as_ref().filter(|e| !e.is_empty()) {
        msg.push_str(". Examples: ");
        msg.push_str(&ex.join(", "));
    }
    Some(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PermissionRuleKind::*;

    #[test]
    fn refused_rules_match_engine_errors() {
        let cases: &[(&str, PermissionRuleKind, &str)] = &[
            ("   ", Deny, "Permission rule cannot be empty"),
            ("Bash(foo) bar", Deny, "Malformed Tool(content) rule"),
            ("Bash(npm test", Allow, "Malformed Tool(content) rule"),
            ("Bash)", Ask, "Malformed Tool(content) rule"),
            ("()", Deny, "Empty parentheses with no tool name"),
            ("Bash()", Deny, "Empty parentheses"),
            (
                "mcp__srv__tool(x)",
                Allow,
                "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)",
            ),
            (
                "mcp__srv(x)",
                Deny,
                "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)",
            ),
            (
                "mcp__srv(x)",
                Allow,
                "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)",
            ),
            (
                "mcp__github__*(repo:acme*)",
                Ask,
                "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)",
            ),
            ("rm -rf", Deny, "Tool names must start with uppercase"),
            ("bash", Ask, "Tool names must start with uppercase"),
            (
                r"Edit(C:\dir\(name)\**)",
                Allow,
                r#"Ambiguous "\(" or "\)" beside an unescaped parenthesis"#,
            ),
            ("Bash(:*)", Deny, "Prefix cannot be empty before :*"),
            (
                "Read(src:*)",
                Deny,
                r#"The ":*" syntax is only for Bash prefix rules"#,
            ),
            (
                "WebSearch(claude*)",
                Allow,
                "WebSearch does not support wildcards",
            ),
            (
                "WebFetch(https://example.com)",
                Allow,
                "WebFetch permissions use domain format, not URLs",
            ),
            (
                "WebFetch(example.com)",
                Deny,
                r#"WebFetch permissions must use "domain:" prefix"#,
            ),
            (
                "Bash*",
                Allow,
                r#"Wildcard tool name "Bash*" is not supported in allow rules"#,
            ),
            (
                "mcp__*",
                Allow,
                r#"Wildcard tool name "mcp__*" is not supported in allow rules"#,
            ),
        ];

        for &(rule, kind, expected_error) in cases {
            match validate_permission_rule(rule, kind) {
                PermissionRuleCheck::Invalid { error, .. } => {
                    assert_eq!(error, expected_error, "rule={rule:?} kind={kind:?}");
                }
                PermissionRuleCheck::Valid => {
                    panic!("expected refusal for rule={rule:?} kind={kind:?}");
                }
            }
        }
    }

    #[test]
    fn refusal_messages_format_like_engine() {
        assert_eq!(
            validate_permission_rule("rm -rf", Deny),
            PermissionRuleCheck::Invalid {
                error: "Tool names must start with uppercase".into(),
                suggestion: Some(r#"Use "Rm -rf""#.into()),
                examples: None,
            }
        );
        assert_eq!(
            permission_rule_refusal_message(&validate_permission_rule("Bash()", Deny)).as_deref(),
            Some(
                r#"Empty parentheses. Either specify a pattern or use just "Bash" without parentheses. Examples: Bash, Bash(some-pattern)"#
            )
        );
        assert_eq!(
            permission_rule_refusal_message(&validate_permission_rule("Bash(npm test)", Allow)),
            None
        );
    }

    #[test]
    fn loaded_rules_pass_validation() {
        let loaded: &[(&str, PermissionRuleKind)] = &[
            ("Bash", Allow),
            ("Bash(npm test)", Allow),
            ("Bash(*)", Allow),
            ("Bash(npm run *)", Allow),
            ("Read(./src/**)", Allow),
            ("Edit(C:/dir/(name)/**)", Allow),
            ("WebFetch(domain:example.com)", Allow),
            ("mcp__srv", Allow),
            ("mcp__srv__*", Allow),
            ("mcp__srv__tool", Deny),
            // CC 2.1.352: deny/ask rules on one named MCP tool's parameter load.
            ("mcp__github__create_pull_request(repo:acme*)", Deny),
            ("mcp__github__create_pull_request(repo:acme*)", Ask),
            // Valid with an engine warning — the inline lints cover these.
            ("Write(./src/**)", Allow),
            ("Bash(git * main)", Allow),
            ("Bash(PORT=* npm run dev)", Allow),
            // Balanced escaped parentheses aren't ambiguous.
            (r"Bash(echo \(hi\))", Allow),
            // Wildcard tool names are allow-only refusals.
            ("Bash*", Deny),
            ("mcp__*", Ask),
            // A tool name containing "_" skips the uppercase check.
            ("custom_tool", Allow),
            // Engine parses "(foo)" as tool literally named "(foo)".
            ("(foo)", Deny),
        ];

        for &(rule, kind) in loaded {
            assert_eq!(
                validate_permission_rule(rule, kind),
                PermissionRuleCheck::Valid,
                "expected valid for rule={rule:?} kind={kind:?}"
            );
        }
    }
}
