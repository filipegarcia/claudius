//! `lib/shared/hook-ask.ts` (CC 2.1.301): what the permission prompt shows
//! about an ask a PreToolUse hook raised. The engine hands `canUseTool` the
//! hook's own reason as `decisionReason`, tagged `decisionReasonType:
//! "hook"`; this marks the ask as a hook's and cleans the reason for
//! display. It never feeds a permission decision.
//!
//! The module also owns [`strip_ansi`], as hook-ask.ts owns `stripAnsi`:
//! `dangerous_rm_deny` and `feedback_refusal` import it from here, as
//! dangerous-rm-deny.ts and feedback-refusal.ts import it from hook-ask.ts.
//!
//! Replayed against the TS in `tests/session_callbacks_golden.rs` (and,
//! through its two importers, in `tests/cc2309_golden.rs` and
//! `tests/feedback_golden.rs`).

use serde_json::{Map, Value, json};

use claudius_agent::{ToolPermissionContext, js};

use crate::js_string;

/// `HOOK_ASK_REASON_MAX`, in UTF-16 code units (TS compares `.length`).
pub const HOOK_ASK_REASON_MAX: usize = 600;

/// `stripAnsi(text)`: `text.replace(ANSI_RE, "")` with
/// `/\u001b\[[0-?]*[ -/]*[@-~]|\u001b\][^\u0007\u001b]*(?:\u0007|\u001b\\)|\u001b[@-Z\\-_]|\u001b[ -/]*[0-~]/g`
/// (CSI sequences, OSC sequences ended by BEL or ST, two-character Fe escapes,
/// and nF/Fp/Fs sequences with optional intermediates such as `ESC ( B`,
/// `ESC 7`, `ESC =`), ported by hand.
pub fn strip_ansi(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\u{1b}'
            && let Some(end) = ansi_end(&chars, i)
        {
            i = end;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Where an `ANSI_RE` match starting at the ESC at `i` ends, trying the
/// alternatives in order. The classes of each are disjoint, so the greedy
/// runs never need to give anything back.
fn ansi_end(c: &[char], i: usize) -> Option<usize> {
    let at = |j: usize| c.get(j).copied();
    if at(i + 1) == Some('[') {
        let mut j = i + 2;
        while matches!(at(j), Some('0'..='?')) {
            j += 1;
        }
        while matches!(at(j), Some(' '..='/')) {
            j += 1;
        }
        if matches!(at(j), Some('@'..='~')) {
            return Some(j + 1);
        }
    }
    if at(i + 1) == Some(']') {
        let mut j = i + 2;
        while at(j).is_some_and(|ch| ch != '\u{7}' && ch != '\u{1b}') {
            j += 1;
        }
        match at(j) {
            Some('\u{7}') => return Some(j + 1),
            Some('\u{1b}') if at(j + 1) == Some('\\') => return Some(j + 2),
            _ => {}
        }
    }
    if matches!(at(i + 1), Some('@'..='Z' | '\\'..='_')) {
        return Some(i + 2);
    }
    // nF/Fp/Fs escapes with optional intermediates (`ESC ( B`, `ESC 7`, `ESC =`).
    let mut j = i + 1;
    while matches!(at(j), Some(' '..='/')) {
        j += 1;
    }
    matches!(at(j), Some('0'..='~')).then_some(j + 1)
}

fn clean_and_cap(decision_reason: Option<&str>) -> Option<String> {
    let stripped = strip_ansi(decision_reason.unwrap_or(""));
    let clean = js::trim(&stripped);
    if clean.is_empty() {
        return None;
    }
    let units = js_string::units(clean);
    if units.len() > HOOK_ASK_REASON_MAX {
        Some(format!(
            "{}\u{2026}",
            js_string::from_units(&units[..HOOK_ASK_REASON_MAX - 1])
        ))
    } else {
        Some(clean.to_owned())
    }
}

/// `hookAsk(decisionReason, decisionReasonType)`: `{ reason? }` when a hook
/// raised this ask, else `None`. A hook may answer `ask` without a reason —
/// the ask was still a hook's, so the object is present and only `reason`
/// is absent.
pub fn hook_ask(
    decision_reason: Option<&str>,
    decision_reason_type: Option<&str>,
) -> Option<Value> {
    if decision_reason_type != Some("hook") {
        return None;
    }
    match clean_and_cap(decision_reason) {
        Some(reason) => Some(json!({ "reason": reason })),
        None => Some(Value::Object(Map::new())),
    }
}

/// `safetyAskReason(decisionReason, decisionReasonType)` (CC 2.1.329):
/// the engine's explanation for a safety-check ask (`"safetyCheck"` or
/// `"subcommandResults"`), ANSI-stripped and length-capped, else `None`.
/// Display only — never feeds a permission decision.
pub fn safety_ask_reason(
    decision_reason: Option<&str>,
    decision_reason_type: Option<&str>,
) -> Option<String> {
    if !matches!(
        decision_reason_type,
        Some("safetyCheck" | "subcommandResults")
    ) {
        return None;
    }
    clean_and_cap(decision_reason)
}

/// Why Claude Code asks where neither a hook nor a safety check does: the
/// command would run outside the sandbox, the path is outside the folders the
/// chat may use, or one of the user's ask rules names the call. Shown in the
/// place of [`safety_ask_reason`] (GF779).
pub fn other_ask_reason(ctx: &ToolPermissionContext) -> Option<String> {
    let kind = ctx.decision_reason_type.as_deref();
    let mut parts = Vec::new();
    if kind == Some("sandboxOverride") {
        parts.push("Runs outside the sandbox.".to_owned());
    }
    if kind == Some("workingDir") {
        let path = ctx.blocked_path.as_deref().filter(|p| !p.is_empty());
        match path {
            Some(path) => parts.push(format!("Outside the folders this chat may use: {path}")),
            None => parts.extend(clean_and_cap(ctx.decision_reason.as_deref())),
        }
    }
    if let Some(rule) = &ctx.matched_ask_rule {
        let text = |k: &str| rule.get(k).and_then(Value::as_str);
        if let Some(tool) = text("toolName") {
            let rule = match text("ruleContent").filter(|c| !c.is_empty()) {
                Some(content) => format!("{tool}({content})"),
                None => tool.to_owned(),
            };
            parts.push(format!("An ask rule matches: {rule}"));
        }
    }
    clean_and_cap(Some(&parts.join("\n")))
}

/// `worktreeRemovalAsk(toolName, input, decisionReason, decisionReasonType)`
/// (CC 2.1.336): `{ reason? }` when `ExitWorktree` is removing a worktree with
/// `discard_changes: true`, else `None`. Quotes `decisionReason` when
/// `decisionReasonType == "other"`, ANSI-stripped and length-capped. Display
/// only.
pub fn worktree_removal_ask(
    tool_name: &str,
    input: &Value,
    decision_reason: Option<&str>,
    decision_reason_type: Option<&str>,
) -> Option<Value> {
    if tool_name != "ExitWorktree" {
        return None;
    }
    let obj = input.as_object()?;
    if obj.get("action").and_then(Value::as_str) != Some("remove")
        || obj.get("discard_changes") != Some(&Value::Bool(true))
    {
        return None;
    }
    if decision_reason_type != Some("other") {
        return Some(Value::Object(Map::new()));
    }
    match clean_and_cap(decision_reason) {
        Some(reason) => Some(json!({ "reason": reason })),
        None => Some(Value::Object(Map::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_hook_type_reports() {
        assert_eq!(hook_ask(Some("why"), None), None);
        assert_eq!(hook_ask(Some("why"), Some("rule")), None);
        assert_eq!(
            hook_ask(Some("why"), Some("hook")),
            Some(json!({"reason": "why"}))
        );
    }

    #[test]
    fn a_reasonless_hook_still_reports() {
        assert_eq!(hook_ask(None, Some("hook")), Some(json!({})));
        assert_eq!(hook_ask(Some("   "), Some("hook")), Some(json!({})));
        // Only escapes: nothing left after the strip.
        assert_eq!(hook_ask(Some("\u{1b}[31m"), Some("hook")), Some(json!({})));
    }

    #[test]
    fn ansi_is_stripped_and_the_text_trimmed() {
        assert_eq!(
            hook_ask(Some("\u{1b}[31m deny me \u{1b}[0m"), Some("hook")),
            Some(json!({"reason": "deny me"}))
        );
        assert_eq!(strip_ansi("\u{1b}]8;;http://x\u{7}link"), "link");
        assert_eq!(strip_ansi("a\u{1b}Mb"), "ab");
    }

    #[test]
    fn strip_ansi_follows_ansi_re() {
        assert_eq!(strip_ansi("\u{1b}[1;31mred\u{1b}[0m"), "red");
        assert_eq!(strip_ansi("\u{1b}]8;;u\u{7}l\u{1b}]8;;\u{1b}\\"), "l");
        // An OSC without its BEL / ST: `ESC ]` goes (Fe), `ESC y` goes (Fs).
        assert_eq!(strip_ansi("\u{1b}]x\u{1b}y"), "x");
        // A CSI with no final byte matches `ESC [` via nF/Fp/Fs; `ESC M` is Fe.
        assert_eq!(strip_ansi("\u{1b}[\u{1b}M"), "");
        // CC 2.1.337: `tput sgr0` (`ESC ( B ESC [ m`), `ESC 7`, `ESC =`.
        assert_eq!(strip_ansi("\u{1b}(B\u{1b}[mhello\u{1b}7\u{1b}="), "hello");
    }

    #[test]
    fn strip_ansi_takes_each_class_to_its_edges() {
        // CSI: parameters 0x30-0x3F, intermediates 0x20-0x2F, final 0x40-0x7E.
        assert_eq!(strip_ansi("a\u{1b}[?25lb"), "ab");
        assert_eq!(strip_ansi("a\u{1b}[1 qb"), "ab");
        assert_eq!(strip_ansi("a\u{1b}[0/@b"), "ab");
        assert_eq!(strip_ansi("a\u{1b}[2~b"), "ab");
        // Two-character Fe and nF/Fp/Fs escapes (0x30-0x7E).
        assert_eq!(strip_ansi("a\u{1b}@\u{1b}Z\u{1b}\\\u{1b}_b"), "ab");
        assert_eq!(strip_ansi("a\u{1b}`b"), "ab");
        // A bare trailing ESC (no following byte) is kept.
        assert_eq!(strip_ansi("a\u{1b}"), "a\u{1b}");
    }

    #[test]
    fn safety_ask_reason_extracts_and_cleans_only_safety_types() {
        assert_eq!(
            safety_ask_reason(Some("sensitive path"), Some("safetyCheck")),
            Some("sensitive path".into())
        );
        assert_eq!(
            safety_ask_reason(
                Some("\u{1b}[31mdangerous rm\u{1b}[0m "),
                Some("subcommandResults")
            ),
            Some("dangerous rm".into())
        );
        assert_eq!(safety_ask_reason(Some("hook reason"), Some("hook")), None);
        assert_eq!(safety_ask_reason(Some("other"), Some("other")), None);
        assert_eq!(safety_ask_reason(Some("   "), Some("safetyCheck")), None);
        assert_eq!(safety_ask_reason(None, Some("safetyCheck")), None);
        let long = "z".repeat(700);
        let capped = safety_ask_reason(Some(&long), Some("safetyCheck")).unwrap();
        assert_eq!(js_string::len16(&capped), HOOK_ASK_REASON_MAX);
        assert!(capped.ends_with('\u{2026}'));
    }

    #[test]
    fn worktree_removal_ask_requires_exit_worktree_remove_discard_changes() {
        let remove_discard = json!({"action": "remove", "discard_changes": true});
        assert_eq!(
            worktree_removal_ask(
                "ExitWorktree",
                &remove_discard,
                Some("3 uncommitted files"),
                Some("other")
            ),
            Some(json!({"reason": "3 uncommitted files"}))
        );
        // Non-"other" reason type or empty reason still returns `{}` so the card warns.
        assert_eq!(
            worktree_removal_ask("ExitWorktree", &remove_discard, Some("x"), Some("rule")),
            Some(json!({}))
        );
        assert_eq!(
            worktree_removal_ask("ExitWorktree", &remove_discard, Some("  "), Some("other")),
            Some(json!({}))
        );
        // Without discard_changes: true, or action != "remove", or other tool -> None.
        assert_eq!(
            worktree_removal_ask(
                "ExitWorktree",
                &json!({"action": "remove"}),
                Some("x"),
                Some("other")
            ),
            None
        );
        assert_eq!(
            worktree_removal_ask(
                "ExitWorktree",
                &json!({"action": "keep", "discard_changes": true}),
                Some("x"),
                Some("other")
            ),
            None
        );
        assert_eq!(
            worktree_removal_ask("Bash", &remove_discard, Some("x"), Some("other")),
            None
        );
    }

    #[test]
    fn a_long_reason_is_capped_with_an_ellipsis() {
        let long = "x".repeat(700);
        let got = hook_ask(Some(&long), Some("hook")).unwrap();
        let reason = got["reason"].as_str().unwrap();
        assert_eq!(js_string::len16(reason), HOOK_ASK_REASON_MAX);
        assert!(reason.ends_with('\u{2026}'));
        // Exactly at the cap: kept whole.
        let at_cap = "y".repeat(HOOK_ASK_REASON_MAX);
        assert_eq!(
            hook_ask(Some(&at_cap), Some("hook")).unwrap()["reason"],
            json!(at_cap)
        );
    }
}
