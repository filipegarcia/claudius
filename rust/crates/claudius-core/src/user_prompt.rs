//! Port of `lib/shared/user-prompt.ts` — deciding which `user` SDK messages
//! are real human prompts (vs. tool results, CLI plumbing, reminders).

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

pub const COMPACT_SUMMARY_PREFIX: &str =
    "This session is being continued from a previous conversation";

/// JS `\s` (no U+0085, plus U+FEFF), which the regex crate's `\s` isn't.
const JS_SPACE: &str = r"[\t\n\x0b\x0c\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}]";
static TASK_NOTIFICATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&r"^\s*<task-notification[\s>]".replace(r"\s", JS_SPACE)).unwrap());
/// `/^\s*<(?:command-name|…)[\s>]/i`. Without the `u` flag `/i` folds
/// ASCII only (`ſ` is not `s`, `K` not `k`), so the lowercase pattern runs
/// on ASCII-lowercased text.
static CLI_PLUMBING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&r"^\s*<(?:command-name|command-message|command-args|local-command-stdout|local-command-stderr|local-command-caveat)[\s>]".replace(r"\s", JS_SPACE)).unwrap()
});
static GOAL_REMINDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&r"^\s*<session-goal>(?s:.)*?</session-goal>\s*".replace(r"\s", JS_SPACE)).unwrap()
});
static SYSTEM_REMINDER_LEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&r"^\s*<system-reminder>((?s:.)*?)</system-reminder>\s*".replace(r"\s", JS_SPACE))
        .unwrap()
});

fn is_task_notification(t: &str) -> bool {
    TASK_NOTIFICATION.is_match(t)
}
fn is_compact_summary(t: &str) -> bool {
    // `trimStart()`: JS whitespace, not Rust's.
    t.trim_start_matches(claudius_agent::js::is_whitespace)
        .starts_with(COMPACT_SUMMARY_PREFIX)
}
fn is_cli_plumbing(t: &str) -> bool {
    // The pattern ends well within this, and a message can be very long.
    let t = t.trim_start_matches(claudius_agent::js::is_whitespace);
    let start: String = t.chars().take(32).collect();
    CLI_PLUMBING.is_match(&start.to_ascii_lowercase())
}

fn without_goal_reminder(text: &str) -> &str {
    GOAL_REMINDER
        .find(text)
        .map_or(text, |goal| &text[goal.end()..])
}

pub fn strip_goal_reminder(text: &str) -> String {
    without_goal_reminder(text).to_owned()
}

/// Calls `each` with every leading reminder's text, and returns the rest.
fn skip_system_reminders<'t>(text: &'t str, mut each: impl FnMut(&'t str)) -> &'t str {
    let mut rest = text;
    while let Some(c) = SYSTEM_REMINDER_LEADING.captures(rest) {
        let (all, body) = (c.get(0).unwrap(), c.get(1).unwrap());
        each(claudius_agent::js::trim(body.as_str()));
        rest = &rest[all.end()..];
    }
    rest
}

pub fn split_leading_system_reminders(text: &str) -> (Vec<String>, String) {
    let mut reminders = Vec::new();
    let rest = skip_system_reminders(text, |r| reminders.push(r.to_owned()));
    (reminders, rest.to_owned())
}

pub fn strip_system_reminders(text: &str) -> String {
    skip_system_reminders(text, |_| {}).to_owned()
}

fn strip_leading_reminders(text: &str) -> &str {
    skip_system_reminders(without_goal_reminder(text), |_| {})
}

fn classify(text: &str) -> Option<&str> {
    if text.is_empty()
        || is_task_notification(text)
        || is_compact_summary(text)
        || is_cli_plumbing(text)
    {
        return None;
    }
    Some(strip_leading_reminders(text)).filter(|t| !t.is_empty())
}

/// A message's text, its blocks' joined; `None` for no kind of content.
fn text_of(content: &Value) -> Option<Cow<'_, str>> {
    match content {
        Value::String(s) => Some(s.into()),
        Value::Array(blocks) => {
            let mut text = Cow::Borrowed("");
            for b in blocks {
                if b.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(t) = b.get("text").and_then(Value::as_str)
                {
                    text += t;
                }
            }
            Some(text)
        }
        _ => None,
    }
}

/// `extractUserPromptText`.
pub fn extract_user_prompt_text(content: Option<&Value>) -> Option<String> {
    classify(&text_of(content?)?).map(str::to_owned)
}

pub fn is_real_user_prompt(content: Option<&Value>) -> bool {
    content
        .and_then(text_of)
        .is_some_and(|text| classify(&text).is_some())
}

/// `isAnchorableUserPrompt` — real prompts plus image-only turns.
pub fn is_anchorable_user_prompt(content: Option<&Value>) -> bool {
    if is_real_user_prompt(content) {
        return true;
    }
    let Some(Value::Array(blocks)) = content else {
        return false;
    };
    let mut has_image = false;
    for b in blocks {
        match b.get("type").and_then(Value::as_str) {
            Some("tool_result") => return false,
            Some("image") => has_image = true,
            _ => {}
        }
    }
    has_image
}

// ─────────────────────── <pasted_content> unwrap ────────────────────────

const PASTE_OPEN_PREFIX: &str = "<pasted_content id=\"";

enum PasteSegment<'a> {
    Text(&'a str),
    Block { body: &'a str, raw: &'a str },
}

fn is_paste_id_bytes(b: &[u8]) -> bool {
    b.len() == 4
        && b.iter()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

fn parse_pasted_content(text: &str) -> Vec<PasteSegment<'_>> {
    let mut out = Vec::new();
    let mut kept = 0usize;
    let mut from = 0usize;
    let bytes = text.as_bytes();
    while let Some(rel) = text[from..].find(PASTE_OPEN_PREFIX) {
        let open = from + rel;
        let id_start = open + PASTE_OPEN_PREFIX.len();
        let Some(id_bytes) = bytes.get(id_start..id_start + 4) else {
            break;
        };
        if !is_paste_id_bytes(id_bytes) || !text[id_start + 4..].starts_with("\">\n") {
            from = id_start;
            continue;
        }
        // `is_paste_id_bytes` guarantees all 4 bytes are ASCII hex.
        let id = &text[id_start..id_start + 4];
        let body_start = id_start + 4 + 3;
        let close = format!("</pasted_content id=\"{id}\">");
        let needle = format!("\n{close}");
        let Some(close_rel) = text[body_start - 1..].find(&needle) else {
            break;
        };
        let close_at = body_start - 1 + close_rel + 1;
        let mut before = open;
        for _ in 0..2 {
            if before > kept && bytes[before - 1] == b'\n' {
                before -= 1;
            } else {
                break;
            }
        }
        if before > kept {
            out.push(PasteSegment::Text(&text[kept..before]));
        }
        kept = close_at + close.len();
        for _ in 0..2 {
            if kept < bytes.len() && bytes[kept] == b'\n' {
                kept += 1;
            } else {
                break;
            }
        }
        let body = if close_at - 1 < body_start {
            ""
        } else {
            &text[body_start..close_at - 1]
        };
        out.push(PasteSegment::Block {
            body,
            raw: &text[before..kept],
        });
        from = kept;
    }
    if kept < text.len() {
        out.push(PasteSegment::Text(&text[kept..]));
    }
    out
}

fn is_opening_punct(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '"' | '\'' | '`')
}

fn is_closing_punct(c: char) -> bool {
    matches!(
        c,
        ')' | ']' | '}' | '"' | '\'' | '`' | '.' | ',' | ';' | ':' | '!' | '?'
    )
}

fn starts_at_boundary(s: &str) -> bool {
    let rest = s.trim_start_matches(is_closing_punct);
    rest.is_empty()
        || rest
            .chars()
            .next()
            .is_some_and(claudius_agent::js::is_whitespace)
}

fn starts_with_two_spaces(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(claudius_agent::js::is_whitespace)
        && chars.next().is_some_and(claudius_agent::js::is_whitespace)
}

/// `stripPastedContentTags` (`lib/shared/large-paste.ts`, CC 2.1.334):
/// unwrap every well-formed `<pasted_content id="xxxx">…</pasted_content id="xxxx">`
/// block for display (session snapshot bubble only — `extract_user_prompt_text`
/// keeps the tags intact so re-sent prompts preserve the paste provenance).
pub fn strip_pasted_content_tags(text: &str) -> String {
    let segs = parse_pasted_content(text);
    if !segs.iter().any(|s| matches!(s, PasteSegment::Block { .. })) {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut break_before = false;
    for (i, seg) in segs.iter().enumerate() {
        let next = segs.get(i + 1);
        let next_is_block = matches!(next, Some(PasteSegment::Block { .. }));
        match seg {
            PasteSegment::Text(raw_t) => {
                let mut t = *raw_t;
                if break_before {
                    t = t.trim_start_matches(claudius_agent::js::is_whitespace);
                }
                if let Some(PasteSegment::Block { body, .. }) = next
                    && body.contains('\n')
                {
                    t = t.trim_end_matches(claudius_agent::js::is_whitespace);
                }
                if t.is_empty() {
                    continue;
                }
                if break_before && !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(t);
                break_before = false;
            }
            PasteSegment::Block { body, .. } => {
                let multiline = body.contains('\n');
                let trimmed = out.trim_end_matches(is_opening_punct);
                let after_space = trimmed.is_empty()
                    || trimmed
                        .chars()
                        .next_back()
                        .is_some_and(claudius_agent::js::is_whitespace);
                if (multiline || break_before || !after_space) && !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(body);
                let following = match next {
                    None => "",
                    Some(PasteSegment::Text(t)) => *t,
                    Some(PasteSegment::Block { raw, .. }) => *raw,
                };
                break_before = multiline
                    || next_is_block
                    || starts_with_two_spaces(following)
                    || !starts_at_boundary(following);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_prompts() {
        assert_eq!(
            extract_user_prompt_text(Some(&json!("hi"))).as_deref(),
            Some("hi")
        );
        assert_eq!(
            extract_user_prompt_text(Some(&json!("<command-name>/x</command-name>"))),
            None
        );
        assert_eq!(
            extract_user_prompt_text(Some(&json!(
                "<system-reminder>a</system-reminder>\n<system-reminder>b</system-reminder>real"
            )))
            .as_deref(),
            Some("real")
        );
        assert_eq!(
            extract_user_prompt_text(Some(&json!("<session-goal>g</session-goal>\n\nask")))
                .as_deref(),
            Some("ask")
        );
        assert!(!is_anchorable_user_prompt(Some(
            &json!([{"type":"tool_result","content":"x"}])
        )));
        assert!(is_anchorable_user_prompt(Some(
            &json!([{"type":"image","source":{}}])
        )));
    }

    #[test]
    fn paste_tags_preserved_in_extract_and_unwrapped_for_snapshot() {
        let wrapped =
            "Check <pasted_content id=\"1a2b\">\nfoo\n</pasted_content id=\"1a2b\"> please";
        // extract_user_prompt_text keeps tags intact for replayed prompts.
        assert_eq!(
            extract_user_prompt_text(Some(&json!(wrapped))).as_deref(),
            Some(wrapped)
        );
        // strip_pasted_content_tags unwraps inline paste.
        assert_eq!(strip_pasted_content_tags(wrapped), "Check foo please");
        // Multiline paste goes on its own line.
        let multi = "Look:\n\n<pasted_content id=\"abcd\">\nline1\nline2\n</pasted_content id=\"abcd\">\n\nfix it";
        assert_eq!(
            strip_pasted_content_tags(multi),
            "Look:\nline1\nline2\nfix it"
        );
        // Malformed id is left unchanged.
        let bad = "<pasted_content id=\"ZZZZ\">\nbody\n</pasted_content id=\"ZZZZ\">";
        assert_eq!(strip_pasted_content_tags(bad), bad);
    }
}
