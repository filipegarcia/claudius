//! `lib/shared/settings-load-error.ts`: `sanitizeJsonParseReason`, which
//! turns V8's `JSON.parse` message into a reason safe to show (the echoed
//! source is dropped, since settings files hold secrets), replayed against
//! the TS in `tests/settings_errors_golden.rs`; and
//! `settingsSaveFailedMessage` (CC 2.1.326), the error a permissions or
//! `/add-dir` save that didn't reach disk answers with, replayed in
//! `claudius-server/tests/settings_routes.rs`. (`pluginSettingsWriteBlockedMessage`
//! is [`crate::plugins`]' own.)

use claudius_agent::js;

use crate::errno_hint::errno_hint;

const SUFFIX: &str = "\" is not valid JSON";
const ECHO: &str = ", \"";
const CAP: usize = 160;

/// `sanitizeJsonParseReason(message)` on a JS string's UTF-16 units:
/// - cut at the first `, "` when the message ends with `" is not valid
///   JSON` (V8's echo of the source);
/// - every remaining `"…"` span (`/"[^"]*"/g`) becomes `"…"`;
/// - runs of JS whitespace (`\s`) become one space, then `trim()`;
/// - over 160 units, the first 159 and `…` (which can leave half a
///   surrogate pair);
/// - `invalid JSON` if nothing is left.
pub fn sanitize_json_parse_reason_utf16(message: &[u16]) -> Vec<u16> {
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let (suffix, echo) = (units(SUFFIX), units(ECHO));
    let mut reason = message;
    if let Some(at) = reason
        .windows(echo.len())
        .position(|w| w == echo.as_slice())
        && reason.ends_with(&suffix)
    {
        reason = &reason[..at];
    }
    let quote = u16::from(b'"');
    let mut quoted = Vec::with_capacity(reason.len());
    let mut i = 0;
    while i < reason.len() {
        if reason[i] == quote
            && let Some(len) = reason[i + 1..].iter().position(|u| *u == quote)
        {
            quoted.extend(units("\"\u{2026}\""));
            i += len + 2;
            continue;
        }
        quoted.push(reason[i]);
        i += 1;
    }
    let space = |u: u16| char::from_u32(u32::from(u)).is_some_and(js::is_whitespace);
    let mut collapsed: Vec<u16> = Vec::with_capacity(quoted.len());
    let mut in_run = false;
    for u in quoted {
        if !space(u) {
            collapsed.push(u);
            in_run = false;
        } else if !in_run {
            collapsed.push(u16::from(b' '));
            in_run = true;
        }
    }
    let start = collapsed
        .iter()
        .position(|u| !space(*u))
        .unwrap_or(collapsed.len());
    let end = collapsed
        .iter()
        .rposition(|u| !space(*u))
        .map_or(start, |e| e + 1);
    let mut out = collapsed[start..end].to_vec();
    if out.len() > CAP {
        out.truncate(CAP - 1);
        out.push(0x2026);
    }
    if out.is_empty() {
        return units("invalid JSON");
    }
    out
}

/// What a file's parse error says of it: [`sanitize_json_parse_reason_utf16`]
/// with every form of V8's echo cut (`"\u{2026}"`, `..."\u{2026}"...`, or the
/// whole text), whatever quotes the echoed part holds.
pub fn file_parse_reason_utf16(message: &[u16]) -> Vec<u16> {
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let Some(head) = message.strip_suffix(units(" is not valid JSON").as_slice()) else {
        return sanitize_json_parse_reason_utf16(message);
    };
    if head.starts_with(&units("\"")) || head.starts_with(&units("...\"")) {
        return units("\"\u{2026}\" is not valid JSON");
    }
    let find = |s: &str| {
        let s = units(s);
        head.windows(s.len()).position(|w| w == s.as_slice())
    };
    let echo = [find(", \""), find(", ...\"")].into_iter().flatten().min();
    match echo {
        Some(at) => sanitize_json_parse_reason_utf16(&head[..at]),
        None => sanitize_json_parse_reason_utf16(message),
    }
}

/// [`file_parse_reason_utf16`] on a `str`.
pub fn file_parse_reason(message: &str) -> String {
    let units: Vec<u16> = message.encode_utf16().collect();
    char::decode_utf16(file_parse_reason_utf16(&units))
        .filter_map(Result::ok)
        .collect()
}

/// [`sanitize_json_parse_reason_utf16`] on a `str`. A lone surrogate left
/// by the 160-unit cut is dropped, since a `String` can't hold it.
pub fn sanitize_json_parse_reason(message: &str) -> String {
    let units: Vec<u16> = message.encode_utf16().collect();
    char::decode_utf16(sanitize_json_parse_reason_utf16(&units))
        .filter_map(Result::ok)
        .collect()
}

/// `settingsSaveFailedMessage(path, {parseReason, code})` (CC 2.1.326):
/// what a permissions / `/add-dir` save that didn't reach disk says, naming
/// the settings file. A non-empty `parse_reason` (the file doesn't load, so
/// nothing was written) wins: `Not saved: <path> doesn't load (<reason>).
/// Fix the file, then try again. It was not changed.` Otherwise a non-empty
/// errno `code` gives `Not saved: couldn't write <path> — <hint>
/// (<code>).` ([`errno_hint`]; the bare code for one it doesn't name), and
/// no code `Not saved: couldn't update <path>.` (both are JS truthiness
/// checks, so an empty string counts as absent).
pub fn settings_save_failed_message(
    path: &str,
    parse_reason: Option<&str>,
    code: Option<&str>,
) -> String {
    if let Some(reason) = parse_reason.filter(|r| !r.is_empty()) {
        return format!(
            "Not saved: {path} doesn't load ({reason}). Fix the file, then try again. It was not changed."
        );
    }
    let Some(code) = code.filter(|c| !c.is_empty()) else {
        return format!("Not saved: couldn't update {path}.");
    };
    match errno_hint(code) {
        Some(hint) => format!("Not saved: couldn't write {path} \u{2014} {hint} ({code})."),
        None => format!("Not saved: couldn't write {path} \u{2014} {code}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parse_reason_never_quotes_the_file() {
        for text in [
            r#"{"env":{"KEY": marker-VALUE-1234567890}}"#,
            r#"{"a":1,"KEY": marker}"#,
            r#"{"KEY": "marker" "VALUE"}"#,
            r#"{"KEY": "marker", 'VALUE': 2, "more": "and more of it"}"#,
            "marker",
            r#"{"some longer start": "of the file", "KEY" "marker": 1}"#,
            "{\"KEY\": \"marker\nVALUE\"}",
        ] {
            let message = js::json_parse_error(text).expect("doesn't parse");
            let shown = file_parse_reason(&message);
            for part in ["mar", "VAL", "KEY", "env"] {
                assert!(!shown.contains(part), "{text}: {shown}");
            }
            assert!(!shown.is_empty());
        }
        assert_eq!(
            file_parse_reason("Unexpected end of JSON input"),
            "Unexpected end of JSON input"
        );
        assert_eq!(
            file_parse_reason(r#"Unexpected token ',', ..."a": , "b" }"... is not valid JSON"#),
            "Unexpected token ','"
        );
    }

    /// `settingsSaveFailedMessage` (settings-load-error.ts:58) on each
    /// shape its detail can have.
    #[test]
    fn save_failures_name_the_file() {
        let f = settings_save_failed_message;
        let p = "/p/.claude/settings.json";
        assert_eq!(
            f(p, Some("Unexpected end of JSON input"), None),
            "Not saved: /p/.claude/settings.json doesn't load (Unexpected end of JSON input). Fix the file, then try again. It was not changed."
        );
        assert_eq!(
            f(p, Some("r"), Some("EACCES")),
            "Not saved: /p/.claude/settings.json doesn't load (r). Fix the file, then try again. It was not changed."
        );
        assert_eq!(
            f(p, Some(""), Some("EACCES")),
            "Not saved: couldn't write /p/.claude/settings.json \u{2014} permission denied (EACCES)."
        );
        assert_eq!(
            f(p, None, Some("EROFS")),
            "Not saved: couldn't write /p/.claude/settings.json \u{2014} read-only file system (EROFS)."
        );
        assert_eq!(
            f(p, None, Some("ELOOP")),
            "Not saved: couldn't write /p/.claude/settings.json \u{2014} ELOOP."
        );
        assert_eq!(
            f(p, Some(""), Some("")),
            "Not saved: couldn't update /p/.claude/settings.json."
        );
        assert_eq!(f("", None, None), "Not saved: couldn't update .");
    }
}
