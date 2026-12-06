//! `lib/shared/permission-rule-lint.ts`, 1:1: the five inline,
//! non-blocking warnings the Permissions page shows under a rule as it is
//! typed and beside a saved one. No regex is compiled: each of the TS's
//! fixed patterns is spelled out by hand (JS `\s` is
//! [`js::is_whitespace`], JS `.` everything but a line terminator).

use claudius_agent::js;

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

/// The lints a rule of `kind` gets, in the page's order (page.tsx:544-566,
/// :577-581): the env-wildcard lint and the subcommand-wildcard lint only
/// for `allow`, the env one winning over the other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuleLints {
    pub scoped: Option<UnsupportedScopedRule>,
    pub bash: Option<BashWildcardWarning>,
    pub env: Option<BashEnvWildcardWarning>,
    pub trailing: Option<TrailingGarbageWarning>,
    pub windows: Option<WindowsPathParenWarning>,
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
        }
    }

    /// No warning at all.
    pub fn is_empty(&self) -> bool {
        *self == RuleLints::default()
    }

    /// The saved row's icons: `(selector, title)` in the page's order
    /// (page.tsx:587-626).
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
        out
    }

    /// The draft's warnings under the form: `(selector, pieces)` in the
    /// page's order (page.tsx:660-725), each piece `(text, is_code)`.
    pub fn warnings(&self) -> Vec<(&'static str, Vec<(String, bool)>)> {
        let t = |s: &str| (s.to_owned(), false);
        let code = |s: &str| (s.to_owned(), true);
        let mut out = Vec::new();
        if let Some(l) = &self.scoped {
            out.push((
                "permission-rule-warning",
                vec![
                    code(&format!("{}(path)", l.tool)),
                    t(" isn't a supported path-scoped rule \u{2014} use "),
                    code(l.suggestion),
                    t(" instead. The rule will still save as typed."),
                ],
            ));
        }
        if let Some(l) = &self.bash {
            out.push((
                "permission-rule-bash-wildcard-warning",
                vec![
                    t("The wildcard in "),
                    code(&l.command),
                    t(" sits before a fixed word \u{2014} it also matches options inserted in between (e.g. a flag), not just the subcommand you intended. The rule will still save as typed."),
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
                    t(" later in the line, without a prompt. Give the variable an exact value instead. The rule will still save as typed."),
                ],
            ));
        }
        if let Some(l) = &self.trailing {
            out.push((
                "permission-rule-trailing-garbage-warning",
                vec![
                    code(&l.trailing),
                    t(" after the closing parenthesis never matches anything \u{2014} this rule is invalid. The rule will still save as typed."),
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
                    t("). The rule will still save as typed."),
                ],
            ));
        }
        out
    }
}
