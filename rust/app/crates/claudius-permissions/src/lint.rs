//! `lib/shared/permission-rule-lint.ts`, 1:1: the five inline,
//! non-blocking warnings the Permissions page shows under a rule as it is
//! typed and beside a saved one. No regex is compiled: each of the TS's
//! fixed patterns is spelled out by hand (JS `\s` is
//! [`js::is_whitespace`], JS `.` everything but a line terminator).

use claudius_agent::js;

use crate::types::RuleKind;

/// `UNSUPPORTED_SCOPED_TOOLS` and `SUGGESTIONS` (permission-rule-lint.ts:14,
/// :21).
const UNSUPPORTED_SCOPED_TOOLS: [(&str, &str); 3] = [
    ("Write", "Edit(path)"),
    ("NotebookEdit", "Edit(path)"),
    ("Glob", "Read(path)"),
];

/// `UnsupportedScopedRule` (CC 2.1.210).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedScopedRule {
    pub tool: &'static str,
    pub suggestion: &'static str,
}

/// `lintPermissionRule(rule)` (permission-rule-lint.ts:33): a path-scoped
/// `Write(…)`, `NotebookEdit(…)` or `Glob(…)`.
pub fn lint_permission_rule(rule: &str) -> Option<UnsupportedScopedRule> {
    let trimmed = js::trim(rule);
    UNSUPPORTED_SCOPED_TOOLS
        .iter()
        .find(|(tool, _)| trimmed.starts_with(&format!("{tool}(")) && trimmed.ends_with(')'))
        .map(|(tool, suggestion)| UnsupportedScopedRule { tool, suggestion })
}

/// JS `.`: anything but a line terminator.
fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `/^Bash\((.*)\)$/.exec(trimmed)?.[1]`.
fn bash_content(trimmed: &str) -> Option<&str> {
    let inner = trimmed.strip_prefix("Bash(")?.strip_suffix(')')?;
    (!inner.contains(is_line_terminator)).then_some(inner)
}

/// `s.split(/\s+/)` on a string with no leading or trailing whitespace.
fn split_ws(s: &str) -> Vec<&str> {
    s.split(js::is_whitespace)
        .filter(|t| !t.is_empty())
        .collect()
}

/// `BashWildcardWarning` (CC 2.1.246).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BashWildcardWarning {
    pub command: String,
}

/// `lintBashWildcardRule(rule)` (permission-rule-lint.ts:61): a `*` token
/// with a literal token after it.
pub fn lint_bash_wildcard_rule(rule: &str) -> Option<BashWildcardWarning> {
    let inner = js::trim(bash_content(js::trim(rule))?);
    if inner.is_empty() {
        return None;
    }
    let tokens = split_ws(inner);
    let n = tokens.len();
    tokens[..n.saturating_sub(1)]
        .contains(&"*")
        .then(|| BashWildcardWarning {
            command: inner.to_owned(),
        })
}

/// `BashEnvWildcardWarning` (CC 2.1.323).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BashEnvWildcardWarning {
    pub rule: String,
    pub command: String,
}

/// `ENV_ASSIGNMENT_RE.test(t)`: `/^[A-Za-z_]\w*\+?=/`.
fn is_env_assignment(t: &str) -> bool {
    let b = t.as_bytes();
    if !b
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    {
        return false;
    }
    let mut i = 1;
    while b
        .get(i)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
    {
        i += 1;
    }
    if b.get(i) == Some(&b'+') {
        i += 1;
    }
    b.get(i) == Some(&b'=')
}

/// `SHELL_OPERATOR_RE.test(cmd)`: `/^(?:[|&;<>]|\d+[<>])/`.
fn is_shell_operator(cmd: &str) -> bool {
    let b = cmd.as_bytes();
    if b.first().is_some_and(|c| b"|&;<>".contains(c)) {
        return true;
    }
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && b.get(digits).is_some_and(|c| *c == b'<' || *c == b'>')
}

/// `hasUnescapedStar(token)` (permission-rule-lint.ts:99): a `*` behind an
/// even run of backslashes.
fn has_unescaped_star(token: &str) -> bool {
    let b = token.as_bytes();
    (0..b.len())
        .any(|i| b[i] == b'*' && b[..i].iter().rev().take_while(|c| **c == b'\\').count() % 2 == 0)
}

/// `content.replace(/\\([()\\])/g, "$1")`.
fn unescape(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut chars = content.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek()
            && matches!(next, '(' | ')' | '\\')
        {
            out.push(next);
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
}

/// `lintBashEnvWildcardRule(rule)` (permission-rule-lint.ts:109): a `*`
/// in a leading `NAME=` / `NAME+=` value, naming the command's text before
/// its first `*`.
pub fn lint_bash_env_wildcard_rule(rule: &str) -> Option<BashEnvWildcardWarning> {
    let trimmed = js::trim(rule);
    let content = unescape(bash_content(trimmed)?);
    if content.ends_with(":*") {
        return None;
    }
    let tokens = split_ws(js::trim(&content));
    let cmd_index = tokens.iter().position(|t| !is_env_assignment(t))?;
    if cmd_index == 0 {
        return None;
    }
    let cmd = tokens[cmd_index];
    if is_shell_operator(cmd) {
        return None;
    }
    if !tokens[..cmd_index].iter().any(|t| has_unescaped_star(t)) {
        return None;
    }
    let command = cmd.split('*').next().unwrap_or_default();
    (!command.is_empty()).then(|| BashEnvWildcardWarning {
        rule: trimmed.to_owned(),
        command: command.to_owned(),
    })
}

/// `TrailingGarbageWarning` (CC 2.1.260).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrailingGarbageWarning {
    pub trailing: String,
}

/// `lintTrailingGarbageRule(rule)` (permission-rule-lint.ts:163): text
/// after the rule's last `)`.
pub fn lint_trailing_garbage_rule(rule: &str) -> Option<TrailingGarbageWarning> {
    let trimmed = js::trim(rule);
    if !trimmed.contains('(') {
        return None;
    }
    let last_close = trimmed.rfind(')')?;
    let trailing = js::trim(&trimmed[last_close + 1..]);
    (!trailing.is_empty()).then(|| TrailingGarbageWarning {
        trailing: trailing.to_owned(),
    })
}

/// `WindowsPathParenWarning` (CC 2.1.260): the sequence found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsPathParenWarning {
    pub sequence: &'static str,
}

/// `lintWindowsPathParen(rule)` (permission-rule-lint.ts:188): `\(`
/// first, then `\)`, on the rule as typed.
pub fn lint_windows_path_paren(rule: &str) -> Option<WindowsPathParenWarning> {
    ["\\(", "\\)"]
        .into_iter()
        .find(|s| rule.contains(s))
        .map(|sequence| WindowsPathParenWarning { sequence })
}

/// `McpDrivePathWarning` (CC 2.1.354, permission-rule-lint.ts:209).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpDrivePathWarning {
    /// The rule, trimmed.
    pub rule: String,
    /// The drive letter the engine reads as the parameter name.
    pub drive: String,
    /// The rule rewritten with a `path:` parameter, as an example.
    pub suggestion: String,
}

/// `lintMcpDrivePathRule(rule)` (permission-rule-lint.ts:217, CC 2.1.354):
/// an MCP rule's parentheses take `param:value`, so
/// `mcp__fs__read_file(C:/repo/**)` loads with `C` as the parameter name.
/// Only a call-shaped rule on one named MCP tool (no `*`) whose content
/// starts with one ASCII letter, `:` and `/` or `\`.
pub fn lint_mcp_drive_path_rule(rule: &str) -> Option<McpDrivePathWarning> {
    let trimmed = js::trim(rule);
    let RuleShape::Call {
        tool_name,
        raw_content,
    } = parse_rule_shape(trimmed)
    else {
        return None;
    };
    let mcp = parse_mcp_tool_name(tool_name)?;
    // `!mcp.toolName`: an empty tool name is falsy.
    let tool = mcp.tool_name.filter(|t| !t.is_empty())?;
    if tool.contains('*') {
        return None;
    }
    // `/^[A-Za-z]:[\\/]/`.
    let b = raw_content.as_bytes();
    if !(b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\'))
    {
        return None;
    }
    Some(McpDrivePathWarning {
        rule: trimmed.to_owned(),
        drive: raw_content[..1].to_owned(),
        suggestion: format!("{tool_name}(path:{raw_content})"),
    })
}

/// The lints a rule of `kind` gets, in the page's order (page.tsx:590-603,
/// :612-619): the env-wildcard lint and the subcommand-wildcard lint only
/// for `allow`, the env one winning over the other; the MCP drive-path lint
/// (CC 2.1.354) only for `ask` and `deny` (an allow rule with parentheses on
/// an MCP tool is refused outright).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuleLints {
    pub scoped: Option<UnsupportedScopedRule>,
    pub bash: Option<BashWildcardWarning>,
    pub env: Option<BashEnvWildcardWarning>,
    pub trailing: Option<TrailingGarbageWarning>,
    pub windows: Option<WindowsPathParenWarning>,
    pub mcp_drive: Option<McpDrivePathWarning>,
}

impl RuleLints {
    pub fn of(rule: &str, allow: bool) -> RuleLints {
        let env = if allow {
            lint_bash_env_wildcard_rule(rule)
        } else {
            None
        };
        let bash = if allow && env.is_none() {
            lint_bash_wildcard_rule(rule)
        } else {
            None
        };
        RuleLints {
            scoped: lint_permission_rule(rule),
            bash,
            env,
            trailing: lint_trailing_garbage_rule(rule),
            windows: lint_windows_path_paren(rule),
            mcp_drive: if allow {
                None
            } else {
                lint_mcp_drive_path_rule(rule)
            },
        }
    }

    /// No warning at all.
    pub fn is_empty(&self) -> bool {
        *self == RuleLints::default()
    }

    /// The saved row's icons: `(selector, title)` in the page's order
    /// (page.tsx:628-683).
    pub fn icons(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        if let Some(l) = &self.scoped {
            out.push((
                "permission-rule-warning-icon",
                format!(
                    "{}(path) isn't a supported path-scoped rule \u{2014} use {} instead",
                    l.tool, l.suggestion
                ),
            ));
        }
        if let Some(l) = &self.bash {
            out.push((
                "permission-rule-bash-wildcard-warning-icon",
                format!(
                    "The wildcard in \"{}\" sits before a fixed word \u{2014} it also matches options inserted in between, not just the subcommand you intended",
                    l.command
                ),
            ));
        }
        if let Some(l) = &self.env {
            out.push((
                "permission-rule-bash-env-wildcard-warning-icon",
                format!(
                    "The * in a variable's value also matches spaces \u{2014} this rule can approve a different command that has \"{}\" later in the line. Use an exact value.",
                    l.command
                ),
            ));
        }
        if let Some(l) = &self.trailing {
            out.push((
                "permission-rule-trailing-garbage-warning-icon",
                format!(
                    "\"{}\" after the closing parenthesis never matches anything \u{2014} this rule is invalid",
                    l.trailing
                ),
            ));
        }
        if let Some(l) = &self.windows {
            out.push((
                "permission-rule-windows-paren-warning-icon",
                format!(
                    "\"{}\" is ambiguous against the rule's scope parenthesis \u{2014} use forward slashes (C:/dir/...) in Windows paths",
                    l.sequence
                ),
            ));
        }
        if let Some(l) = &self.mcp_drive {
            out.push((
                "permission-rule-mcp-drive-path-warning-icon",
                format!(
                    "This looks like a Windows path, not a parameter name \u{2014} an MCP rule's parentheses take param:value, e.g. {}",
                    l.suggestion
                ),
            ));
        }
        out
    }

    /// The draft's warnings under the form: `(selector, pieces)` in the
    /// page's order (page.tsx:738-817), each piece `(text, is_code)`.
    /// `would_be_skipped` switches the trailing note (CC 2.1.332,
    /// page.tsx:566-569): a refused draft won't save as typed.
    pub fn warnings(&self, would_be_skipped: bool) -> Vec<(&'static str, Vec<(String, bool)>)> {
        let t = |s: &str| (s.to_owned(), false);
        let code = |s: &str| (s.to_owned(), true);
        let still_saves = if would_be_skipped {
            " Claude Code would skip it at the next start, so it can't be added."
        } else {
            " The rule will still save as typed."
        };
        let mut out = Vec::new();
        if let Some(l) = &self.scoped {
            out.push((
                "permission-rule-warning",
                vec![
                    code(&format!("{}(path)", l.tool)),
                    t(" isn't a supported path-scoped rule \u{2014} use "),
                    code(l.suggestion),
                    t(&format!(" instead.{still_saves}")),
                ],
            ));
        }
        if let Some(l) = &self.bash {
            out.push((
                "permission-rule-bash-wildcard-warning",
                vec![
                    t("The wildcard in "),
                    code(&l.command),
                    t(&format!(
                        " sits before a fixed word \u{2014} it also matches options inserted in between (e.g. a flag), not just the subcommand you intended.{still_saves}"
                    )),
                ],
            ));
        }
        if let Some(l) = &self.env {
            out.push((
                "permission-rule-bash-env-wildcard-warning",
                vec![
                    code(&l.rule),
                    t(" has a * in a variable's value. A * also matches spaces, so this rule can also approve a different command that has "),
                    code(&l.command),
                    t(&format!(
                        " later in the line, without a prompt. Give the variable an exact value instead.{still_saves}"
                    )),
                ],
            ));
        }
        if let Some(l) = &self.trailing {
            out.push((
                "permission-rule-trailing-garbage-warning",
                vec![
                    code(&l.trailing),
                    t(&format!(
                        " after the closing parenthesis never matches anything \u{2014} this rule is invalid.{still_saves}"
                    )),
                ],
            ));
        }
        if let Some(l) = &self.windows {
            out.push((
                "permission-rule-windows-paren-warning",
                vec![
                    code(l.sequence),
                    t(" is ambiguous against the rule's scope parenthesis \u{2014} in a Windows path use forward slashes ("),
                    code("C:/dir/(name)/**"),
                    t(&format!(").{still_saves}")),
                ],
            ));
        }
        if let Some(l) = &self.mcp_drive {
            out.push((
                "permission-rule-mcp-drive-path-warning",
                vec![
                    t("This looks like a Windows path, not a parameter name \u{2014} an MCP rule's parentheses take "),
                    code("param:value"),
                    t(", e.g. "),
                    code(&l.suggestion),
                    t(". As typed, the parameter name is "),
                    code(&l.drive),
                    t(&format!(".{still_saves}")),
                ],
            ));
        }
        out
    }
}

// ---- CC 2.1.332: engine rule validation -------------------------------------

/// `PermissionRuleCheck` (permission-rule-lint.ts:213).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionRuleCheck {
    Valid,
    Invalid {
        error: String,
        suggestion: Option<String>,
        examples: Vec<String>,
    },
}

impl PermissionRuleCheck {
    pub fn is_valid(&self) -> bool {
        matches!(self, PermissionRuleCheck::Valid)
    }
}

/// The engine's `Ls`: whether `s[i]` is preceded by an odd run of backslashes.
fn is_escaped_at(b: &[u8], i: usize) -> bool {
    b[..i].iter().rev().take_while(|&&c| c == b'\\').count() % 2 != 0
}

fn first_unescaped(s: &str, ch: u8) -> Option<usize> {
    let b = s.as_bytes();
    (0..b.len()).find(|&i| b[i] == ch && !is_escaped_at(b, i))
}

fn last_unescaped(s: &str, ch: u8) -> Option<usize> {
    let b = s.as_bytes();
    (0..b.len())
        .rev()
        .find(|&i| b[i] == ch && !is_escaped_at(b, i))
}

fn count_unescaped(s: &str, ch: u8) -> usize {
    let b = s.as_bytes();
    (0..b.len())
        .filter(|&i| b[i] == ch && !is_escaped_at(b, i))
        .count()
}

enum RuleShape<'a> {
    Bare,
    Malformed,
    Call {
        tool_name: &'a str,
        raw_content: &'a str,
    },
}

/// The engine's `kH`: `Tool`, `Tool(content)` ending at the last unescaped `)`,
/// or malformed.
fn parse_rule_shape(rule: &str) -> RuleShape<'_> {
    if !rule.contains('(') && !rule.contains(')') {
        return RuleShape::Bare;
    }
    let open = first_unescaped(rule, b'(');
    let close = last_unescaped(rule, b')');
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

/// The engine's `rr`: the tool name and unescaped content (`Tool(*)` has none).
fn parse_rule_value(rule: &str) -> (String, Option<String>) {
    match parse_rule_shape(rule) {
        RuleShape::Call {
            tool_name,
            raw_content,
        } if !tool_name.is_empty() => {
            if raw_content.is_empty() || raw_content == "*" {
                (tool_name.to_owned(), None)
            } else {
                let rule_content = raw_content
                    .replace("\\(", "(")
                    .replace("\\)", ")")
                    .replace("\\\\", "\\");
                (tool_name.to_owned(), Some(rule_content))
            }
        }
        _ => (rule.to_owned(), None),
    }
}

struct McpToolName<'a> {
    server_name: &'a str,
    tool_name: Option<&'a str>,
}

/// The engine's `_o`: `mcp__server` / `mcp__server__tool`.
fn parse_mcp_tool_name(name: &str) -> Option<McpToolName<'_>> {
    let rest = name.strip_prefix("mcp__")?;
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

use claudius_core::permission_rule_lint::names_a_parameter;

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
        examples: vec!["mcp__puppeteer__*".into(), "mcp__github__get_*".into()],
    })
}

/// `/(?:^|[^\\])\\[()]/.test(content)`.
fn has_single_escaped_paren(content: &str) -> bool {
    let b = content.as_bytes();
    (0..b.len()).any(|i| {
        b[i] == b'\\'
            && b.get(i + 1).is_some_and(|&c| c == b'(' || c == b')')
            && (i == 0 || b[i - 1] != b'\\')
    })
}

/// The engine's `zd`: a `\(` / `\)` beside an unescaped parenthesis that
/// leaves them unbalanced.
fn has_ambiguous_escaped_paren(content: &str) -> bool {
    has_single_escaped_paren(content)
        && count_unescaped(content, b'(') != count_unescaped(content, b')')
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

/// The engine's per-tool content checks (WebSearch, WebFetch).
fn custom_content_refusal(tool_name: &str, content: &str) -> Option<PermissionRuleCheck> {
    if tool_name == "WebSearch" && (content.contains('*') || content.contains('?')) {
        return Some(PermissionRuleCheck::Invalid {
            error: "WebSearch does not support wildcards".into(),
            suggestion: Some("Use exact search terms without * or ?".into()),
            examples: vec![
                "WebSearch(claude ai)".into(),
                "WebSearch(typescript tutorial)".into(),
            ],
        });
    }
    if tool_name == "WebFetch" {
        if content.contains("://") || content.starts_with("http") {
            return Some(PermissionRuleCheck::Invalid {
                error: "WebFetch permissions use domain format, not URLs".into(),
                suggestion: Some("Use \"domain:hostname\" format".into()),
                examples: vec![
                    "WebFetch(domain:example.com)".into(),
                    "WebFetch(domain:github.com)".into(),
                ],
            });
        }
        if !content.starts_with("domain:") {
            return Some(PermissionRuleCheck::Invalid {
                error: "WebFetch permissions must use \"domain:\" prefix".into(),
                suggestion: Some("Use \"domain:hostname\" format".into()),
                examples: vec![
                    "WebFetch(domain:example.com)".into(),
                    "WebFetch(domain:*.google.com)".into(),
                ],
            });
        }
    }
    None
}

/// `validatePermissionRule(rule, kind)` (CC 2.1.332,
/// permission-rule-lint.ts:334): whether the engine loads `rule` in the `kind`
/// list. Callers pass the rule as it will be saved (the page trims it first).
pub fn validate_permission_rule(rule: &str, kind: RuleKind) -> PermissionRuleCheck {
    if rule.is_empty() || js::trim(rule).is_empty() {
        return PermissionRuleCheck::Invalid {
            error: "Permission rule cannot be empty".into(),
            suggestion: None,
            examples: Vec::new(),
        };
    }
    let shape = parse_rule_shape(rule);
    if matches!(shape, RuleShape::Malformed) {
        return PermissionRuleCheck::Invalid {
            error: "Malformed Tool(content) rule".into(),
            suggestion: Some(
                "Rules take the form Tool or Tool(content) and must end at the closing \")\"; parentheses inside the content are literal"
                    .into(),
            ),
            examples: Vec::new(),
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
                examples: Vec::new(),
            };
        }
        return PermissionRuleCheck::Invalid {
            error: "Empty parentheses".into(),
            suggestion: Some(format!(
                "Either specify a pattern or use just \"{tool_name}\" without parentheses"
            )),
            examples: vec![tool_name.to_owned(), format!("{tool_name}(some-pattern)")],
        };
    }

    let (tool_name, rule_content) = parse_rule_value(rule);
    if let Some(mcp) = parse_mcp_tool_name(&tool_name) {
        if matches!(shape, RuleShape::Call { .. }) {
            let non_empty_tool = mcp.tool_name.filter(|t| !t.is_empty());
            // CC 2.1.352 — "Added support in settings files for deny and ask
            // rules on one parameter of an MCP tool, such as
            // `mcp__github__create_pull_request(repo:acme*)`". The engine now
            // loads a parenthesised MCP rule when it is a deny or ask rule on
            // one named tool (no `*` in the tool name, not a server-level
            // rule). Every other parenthesised MCP rule (allow rules included)
            // gets the engine's one refusal.
            if kind != RuleKind::Allow && non_empty_tool.is_some() && !tool_name.contains('*') {
                if names_a_parameter(rule_content.as_deref().unwrap_or_default()) {
                    return PermissionRuleCheck::Valid;
                }
                return PermissionRuleCheck::Invalid {
                    error: "The parentheses need a parameter and a value, as in mcp__server__tool(param:value)".into(),
                    suggestion: Some("To match every call, remove the parentheses".into()),
                    examples: Vec::new(),
                };
            }
            let for_nested_server = non_empty_tool
                .filter(|t| !t.contains('*'))
                .map(|_| format!("{tool_name}__*"));
            let suggestion = match (&for_nested_server, non_empty_tool) {
                (Some(nested), Some(t)) => format!(
                    "Use \"{tool_name}\" without parentheses. For all tools of a server, use \"mcp__{}__*\" for the server \"{}\", or \"{nested}\" for a server named \"{}__{t}\"",
                    mcp.server_name, mcp.server_name, mcp.server_name
                ),
                _ => format!(
                    "Use \"{tool_name}\" without parentheses, or use \"mcp__{}__*\" for all tools",
                    mcp.server_name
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
                examples,
            };
        }
        if kind == RuleKind::Allow
            && let Some(wildcard) = wildcard_tool_name_refusal(&tool_name)
        {
            return wildcard;
        }
        return PermissionRuleCheck::Valid;
    }

    if tool_name.is_empty() {
        return PermissionRuleCheck::Invalid {
            error: "Tool name cannot be empty".into(),
            suggestion: None,
            examples: Vec::new(),
        };
    }
    if kind == RuleKind::Allow
        && let Some(wildcard) = wildcard_tool_name_refusal(&tool_name)
    {
        return wildcard;
    }
    if !tool_name.contains('_')
        && let Some(first) = tool_name.chars().next()
    {
        let upper: String = first.to_uppercase().collect();
        let mut first_buf = [0u8; 4];
        if upper.as_str() != first.encode_utf8(&mut first_buf) {
            let rest = &tool_name[first.len_utf8()..];
            return PermissionRuleCheck::Invalid {
                error: "Tool names must start with uppercase".into(),
                suggestion: Some(format!("Use \"{upper}{rest}\"")),
                examples: Vec::new(),
            };
        }
    }
    if let RuleShape::Call { raw_content, .. } = shape
        && has_ambiguous_escaped_paren(raw_content)
    {
        let is_file_tool = FILE_PATTERN_TOOLS.contains(&tool_name.as_str());
        return PermissionRuleCheck::Invalid {
            error: "Ambiguous \"\\(\" or \"\\)\" beside an unescaped parenthesis".into(),
            suggestion: Some(if is_file_tool {
                "Write a Windows path with forward slashes, or spell a literal parenthesis as [(] or [)]"
                    .into()
            } else {
                "Double a backslash that is a path separator (\"\\\\(\"), and escape literal parentheses in pairs"
                    .into()
            }),
            examples: if is_file_tool {
                vec![
                    format!("{tool_name}(C:/Projects/(drafts)/**)"),
                    format!("{tool_name}(C:\\Projects\\[(]drafts)\\**)"),
                ]
            } else {
                vec![format!("{tool_name}(C:\\tools\\\\(x86)\\run.exe *)")]
            },
        };
    }
    if let Some(content) = rule_content {
        if let Some(custom) = custom_content_refusal(&tool_name, &content) {
            return custom;
        }
        if tool_name == "Bash" && content == ":*" {
            return PermissionRuleCheck::Invalid {
                error: "Prefix cannot be empty before :*".into(),
                suggestion: Some("Specify a command prefix before :*".into()),
                examples: vec!["Bash(npm *)".into(), "Bash(git *)".into()],
            };
        }
        if FILE_PATTERN_TOOLS.contains(&tool_name.as_str()) && content.contains(":*") {
            return PermissionRuleCheck::Invalid {
                error: "The \":*\" syntax is only for Bash prefix rules".into(),
                suggestion: Some("Use glob patterns like \"*\" or \"**\" for file matching".into()),
                examples: vec![
                    format!("{tool_name}(*.ts) - matches .ts files"),
                    format!("{tool_name}(src/**) - matches all files in src"),
                    format!("{tool_name}(**/*.test.ts) - matches test files"),
                ],
            };
        }
    }
    PermissionRuleCheck::Valid
}

/// `permissionRuleRefusalMessage(check)` (permission-rule-lint.ts:453): the
/// reason the engine logs for a refused rule (`error. suggestion. Examples: …`).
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
    if !examples.is_empty() {
        msg.push_str(". Examples: ");
        msg.push_str(&examples.join(", "));
    }
    Some(msg)
}
