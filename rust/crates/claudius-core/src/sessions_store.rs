//! Session JSONL store — the Rust replacement for the SDK functions
//! `lib/server/sessions-store.ts` wraps (`listSessions`, `getSessionInfo`,
//! `getSessionMessages`, `renameSession`, `forkSession`).
//!
//! The SDK derives list metadata from a 64 KiB head + 64 KiB tail of each
//! `<config>/projects/<enc-cwd>/<uuid>.jsonl` using string scans (not full
//! JSON parses) — reproduced here function-for-function (`zt`, `Ya`, `FEe`,
//! `pE`, `$f`/`gi`, `uD`, `sl`) so titles/summaries match what the TS app shows.
//!
//! Transcript reconstruction lives in [`crate::transcript`].
//!
//! `listSessions` itself (scan, `continued-in` hiding, the relocated-cwd
//! check, order and paging) is [`crate::sessions_list`]; [`list`] is the
//! `sessions-store.ts` wrapper over it. Remote session stores aren't
//! ported (tracked in PORT_PLAN.md).

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::session_heads::HeadFacts;
use crate::transcript_cache::FileKey;
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

const HEAD_TAIL: usize = 65_536;

static UUID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap()
});
// JS `.` stops at every line terminator; JS `\s` is `js::is_whitespace`
// and JS `\w` is ASCII.
static COMMAND_NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<command-name>([^\n\r\x{2028}\x{2029}]*?)</command-name>").unwrap()
});
static BASH_INPUT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<bash-input>(.*?)</bash-input>").unwrap());
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}";
static SKIP_PROMPT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:[{JS_SPACE}]*<[a-z][A-Za-z0-9_-]*[{JS_SPACE}>]|\[Request interrupted by user[^\]]*\])"
    ))
    .unwrap()
});
// `Cf` in `hU`: runs of control / format characters and line separators.
static TITLE_JUNK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}\x{2028}\x{2029}]+").unwrap());

pub fn is_uuid(s: &str) -> bool {
    UUID_RE.is_match(s)
}

/// `SDKSessionInfo`
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub session_id: String,
    pub summary: String,
    pub last_modified: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    /// SDK 0.3.327: the `archived.json` mark ([`crate::sessions_archived`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

pub struct HeadTail {
    pub head: String,
    pub tail: String,
    pub mtime_ms: i64,
    pub size: u64,
}

fn lossy(buf: &[u8]) -> String {
    String::from_utf8_lossy(buf).into_owned()
}

/// Node's `stat().mtime.getTime()`: `Math.round` of the double
/// `sec * 1e3 + nsec / 1e6` (so a few ns short of a half millisecond can
/// round up).
pub fn node_ms(t: std::time::SystemTime) -> i64 {
    let nanos = match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    };
    let (sec, nsec) = (
        nanos.div_euclid(1_000_000_000),
        nanos.rem_euclid(1_000_000_000),
    );
    let ms = sec as f64 * 1e3 + nsec as f64 / 1e6;
    let floor = ms.floor();
    (if ms - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }) as i64
}

/// Open for reading without following a final symlink and without blocking
/// on a FIFO (`O_NOFOLLOW | O_NONBLOCK`, as the SDK opens transcripts).
pub(crate) fn open_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut opts, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    opts.open(path)
}

/// `_i()` — first and last 64 KiB of a regular file (not through a symlink).
/// Each read fills its 64 KiB unless the file ends first (SDK 0.3.327 `X0`).
pub fn read_head_tail(path: &Path) -> Option<HeadTail> {
    read_head_tail_keyed(path).map(|(ht, _)| ht)
}

/// [`read_head_tail`], and the file's key when it's the same before the read
/// and after it.
pub(crate) fn read_head_tail_keyed(path: &Path) -> Option<(HeadTail, Option<FileKey>)> {
    let mut f = open_no_follow(path).ok()?;
    crate::read_meter::note(path, |r| r.heads += 1);
    let meta = f.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let size = meta.len();
    let mut buf = Vec::with_capacity(HEAD_TAIL);
    (&mut f).take(HEAD_TAIL as u64).read_to_end(&mut buf).ok()?;
    let n = buf.len();
    if n == 0 {
        return None;
    }
    let head = lossy(&buf[..n]);
    let tail_start = size.saturating_sub(HEAD_TAIL as u64);
    let tail = if tail_start > 0 {
        f.seek(SeekFrom::Start(tail_start)).ok()?;
        let mut t = Vec::with_capacity(HEAD_TAIL);
        (&mut f).take(HEAD_TAIL as u64).read_to_end(&mut t).ok()?;
        lossy(&t)
    } else {
        head.clone()
    };
    let mtime_ms = meta.modified().ok().map(node_ms).unwrap_or(0);
    let after = f.metadata().ok().as_ref().and_then(FileKey::of);
    let key = FileKey::of(&meta).filter(|k| Some(*k) == after);
    let read = HeadTail {
        head,
        tail,
        mtime_ms,
        size,
    };
    Some((read, key))
}

/// `JSON.parse(line)` for a transcript line or a file beside it.
pub(crate) use crate::transcript::read_line as parse_line;

/// `cD` — JSON-unescape a raw string body when it contains escapes.
fn unescape(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_owned();
    }
    match parse_line(&format!("\"{raw}\"")) {
        Some(Value::String(s)) => s,
        _ => raw.to_owned(),
    }
}

/// Scan for the end of a JSON string body starting at byte `start`.
fn string_end(text: &str, start: usize) -> Option<usize> {
    let b = text.as_bytes();
    let mut i = start;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// `Ya` — first `"key":"value"` occurrence (either spacing style, in order).
pub fn first_string_field(text: &str, key: &str) -> Option<String> {
    for pat in [format!("\"{key}\":\""), format!("\"{key}\": \"")] {
        if let Some(at) = text.find(&pat) {
            let start = at + pat.len();
            if let Some(end) = string_end(text, start) {
                return Some(unescape(&text[start..end]));
            }
        }
    }
    None
}

/// `zt` — LAST `"key":"value"` occurrence by position.
pub fn last_string_field(text: &str, key: &str) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for pat in [format!("\"{key}\":\""), format!("\"{key}\": \"")] {
        let mut from = 0;
        while let Some(rel) = text[from..].find(&pat) {
            let at = from + rel;
            let start = at + pat.len();
            let Some(end) = string_end(text, start) else {
                break;
            };
            if best.as_ref().is_none_or(|(pos, _)| at > *pos) {
                best = Some((at, unescape(&text[start..end])));
            }
            from = end + 1;
        }
    }
    best.map(|(_, v)| v)
}

/// `er(text, type)` (SDK 0.3.327, mode `"older"`): scanning lines from the
/// end, the first `custom-title` / `ai-title` / `tag` entry (by its
/// `"type"`, either spacing) whose string field (`customTitle`, `aiTitle`,
/// `tag`) it holds. A line that doesn't parse is read from its last
/// `{"type":"<type>"` on, when that isn't the line's start or right after
/// `:`, `,` or `[`: an entry appended onto a torn line.
pub(crate) fn last_typed_field(text: &str, entry_type: &str) -> Option<String> {
    let key = match entry_type {
        "custom-title" => "customTitle",
        "ai-title" => "aiTitle",
        _ => entry_type,
    };
    let key_pat = format!("\"{key}\":");
    let type_pats = [
        format!("\"type\":\"{entry_type}\""),
        format!("\"type\": \"{entry_type}\""),
    ];
    // `Z0`: `Err` when the text doesn't parse.
    let read = |t: &str| -> Result<Option<String>, ()> {
        match parse_line(t).ok_or(())? {
            Value::Object(o) if o.get("type").and_then(Value::as_str) == Some(entry_type) => {
                Ok(o.get(key).and_then(Value::as_str).map(str::to_owned))
            }
            _ => Ok(None),
        }
    };
    for line in text.rsplit('\n') {
        if !line.contains(&key_pat) || !type_pats.iter().any(|p| line.contains(p.as_str())) {
            continue;
        }
        // (At the line's start, `d > 0` fails; re-reading the line would
        // fail the same way.)
        let found = read(line).or_else(|()| match line.rfind(&format!("{{{}", type_pats[0])) {
            Some(d) if !line[..d].ends_with([':', ',', '[']) => read(&line[d..]),
            _ => Err(()),
        });
        if let Ok(Some(v)) = found {
            return Some(v);
        }
    }
    None
}

/// `FEe` — scanning lines from the end, the first line that parses and has
/// a string `key` (and `type == type_filter` if given).
pub(crate) fn last_json_field(text: &str, key: &str, type_filter: Option<&str>) -> Option<String> {
    let key_pat = format!("\"{key}\":");
    let type_pat = type_filter.map(|t| format!("\"type\":\"{t}\""));
    for line in text.rsplit('\n') {
        if !line.contains(&key_pat)
            || type_pat
                .as_ref()
                .is_some_and(|p| !line.contains(p.as_str()))
        {
            continue;
        }
        if let Some(Value::Object(o)) = parse_line(line) {
            if type_filter.is_some_and(|t| o.get("type").and_then(Value::as_str) != Some(t)) {
                continue;
            }
            if let Some(Value::String(s)) = o.get(key) {
                return Some(s.clone());
            }
        }
    }
    None
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// `ls(s, max)`: the first `max` UTF-16 units, without a trailing half of a
/// surrogate pair.
fn truncate_utf16(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..i];
        }
    }
    s
}

fn is_user_line(l: &str) -> bool {
    l.contains("\"type\":\"user\"") || l.contains("\"type\": \"user\"")
}

fn has_flag(l: &str, flag: &str) -> bool {
    l.contains(&format!("\"{flag}\":true")) || l.contains(&format!("\"{flag}\": true"))
}

/// `tE` / `kee` — unwrap `<pasted_content id="xxxx">` blocks to their
/// bodies, eating up to two newlines on each side of a block exactly like
/// the SDK (byte offsets are safe: every marker is ASCII).
fn strip_pasted(e: &str) -> String {
    const OPEN: &str = "<pasted_content id=\"";
    let is_hex4 = |x: &str| {
        x.len() == 4
            && x.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let b = e.as_bytes();
    let mut parts: Vec<&str> = Vec::new();
    let mut saw_block = false;
    let (mut n, mut r) = (0usize, 0usize);
    while let Some(rel) = e.get(r..).and_then(|t| t.find(OPEN)) {
        let o = r + rel;
        let s_ = o + OPEN.len();
        let id = e.get(s_..s_ + 4).unwrap_or("");
        if !is_hex4(id) || !e.get(s_ + 4..).is_some_and(|t| t.starts_with("\">\n")) {
            r = s_;
            continue;
        }
        let a = s_ + 4 + 3;
        let close = format!("</pasted_content id=\"{id}\">");
        let Some(d_rel) = e[a - 1..].find(&format!("\n{close}")) else {
            break;
        };
        let d = a - 1 + d_rel + 1;
        let mut p = o;
        for _ in 0..2 {
            if p > n && b[p - 1] == b'\n' {
                p -= 1
            } else {
                break;
            }
        }
        if p > n {
            parts.push(&e[n..p]);
        }
        n = d + close.len();
        for _ in 0..2 {
            if n < b.len() && b[n] == b'\n' {
                n += 1
            } else {
                break;
            }
        }
        parts.push(&e[a..d - 1]);
        saw_block = true;
        r = n;
    }
    if !saw_block {
        return e.to_owned();
    }
    if n < e.len() {
        parts.push(&e[n..]);
    }
    parts.concat()
}

/// `gi` — first-prompt text of one parsed entry, or None to keep looking.
pub(crate) fn prompt_of_entry(e: &Value, command_fallback: &mut String) -> Option<String> {
    prompt_of_entry_as(e, command_fallback, false)
}

/// The end of the prompt a plugin submits between turns (SDK 0.3.327 `yDe`).
const PLUGIN_PROMPT_TAIL: &str = "\n\nThis is how Claude Code surfaces a prompt a plugin submits between turns \u{2014} it starts this turn in the user's place. Address the message above.";

/// `G0(content, pluginPrompt)` (SDK 0.3.327 `CDe` / `ADe`): a plugin's
/// prompt (`The <label> plugin sent a message:\n<text><tail>`, with `text`
/// the entry's `pluginPrompt.text`) as shown, `Prompt from the <label>
/// plugin: <text>`; `None` when the content isn't one.
fn shown_plugin_prompt(content: &str, plugin_prompt: Option<&Value>) -> Option<String> {
    let text = plugin_prompt?
        .as_object()?
        .get("text")?
        .as_str()
        .filter(|t| !t.is_empty())?;
    let first = content.find('\n').map_or("", |i| &content[..=i]);
    const HEAD: &str = "The ";
    const SENT: &str = " plugin sent a message:\n";
    if first.encode_utf16().count() <= HEAD.len() + SENT.len()
        || !first.starts_with(HEAD)
        || !first.ends_with(SENT)
    {
        return None;
    }
    let rest = &content[first.len()..];
    if rest.strip_prefix(text) != Some(PLUGIN_PROMPT_TAIL) {
        return None;
    }
    let label = &first[HEAD.len()..first.len() - SENT.len()];
    Some(format!("Prompt from the {label} plugin: {text}"))
}

/// `HW(text, hostText)`: a prompt's text without what its host put in, or
/// with what the host shows for it. As it was if that leaves a tag first.
fn without_host_text(text: &str, host_text: Option<&Value>) -> String {
    let Some(host) = host_text.filter(|h| claudius_agent::js::truthy(h)) else {
        return text.to_owned();
    };
    let mut out = text.to_owned();
    for part in host.as_array().into_iter().flatten() {
        let field = |k: &str| part.get(k).and_then(Value::as_str);
        if let Some(t) = field("text").filter(|t| !t.is_empty()) {
            out = out.replacen(t, field("shown").unwrap_or_default(), 1);
        }
    }
    let out = claudius_agent::js::trim(&out);
    let is_tag = |s: &str| s.starts_with('<') && !s.starts_with("<pasted_content ");
    let tag_first = is_tag(out) || out.split_once('\n').is_some_and(|(_, s)| is_tag(s));
    if tag_first && !text.starts_with('<') {
        return text.to_owned();
    }
    out.to_owned()
}

/// `fs(e, state, mode)` (SDK 0.3.327): [`prompt_of_entry`], and with `shown`
/// a plugin's prompt reads as [`shown_plugin_prompt`], which is neither a
/// command nor a `!` input.
fn prompt_of_entry_as(e: &Value, command_fallback: &mut String, shown: bool) -> Option<String> {
    if e.get("type").and_then(Value::as_str) != Some("user") {
        return None;
    }
    if e.get("isMeta") == Some(&Value::Bool(true))
        || e.get("isCompactSummary") == Some(&Value::Bool(true))
    {
        return None;
    }
    let content = e.get("message")?.get("content")?;
    let relabelled = match content {
        Value::String(s) if shown => shown_plugin_prompt(s, e.get("pluginPrompt")),
        _ => None,
    };
    let mut texts: Vec<&str> = Vec::new();
    match content {
        _ if relabelled.is_some() => texts.extend(relabelled.as_deref()),
        Value::String(s) => texts.push(s),
        Value::Array(parts) => {
            for p in parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("tool_result") => return None,
                    Some("text") => {
                        if let Some(t) = p.get("text").and_then(Value::as_str) {
                            texts.push(t)
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    // `BW`
    let short = |i: &str| {
        if i.encode_utf16().count() > 200 {
            format!("{}…", claudius_agent::js::trim(truncate_utf16(i, 200)))
        } else {
            i.to_owned()
        }
    };
    let last = texts.last().copied();
    for t in texts {
        let i = if shown {
            strip_pasted(&without_host_text(t, e.get("hostText")))
        } else {
            strip_pasted(t)
        };
        let i = i.replace('\n', " ");
        let i = claudius_agent::js::trim(&i);
        if i.is_empty() {
            continue;
        }
        if let Some(c) = COMMAND_NAME_RE.captures(i).filter(|_| relabelled.is_none()) {
            if command_fallback.is_empty() {
                *command_fallback = c[1].to_owned();
            }
            continue;
        }
        if let Some(c) = BASH_INPUT_RE.captures(i).filter(|_| relabelled.is_none()) {
            return Some(format!("! {}", claudius_agent::js::trim(&c[1])));
        }
        if SKIP_PROMPT_RE.is_match(i) {
            // Typed into the VS Code extension, it may start with a tag.
            let field = |v: &Value, k: &str, want: &str| v.get(k).is_some_and(|v| v == want);
            if field(e, "entrypoint", "claude-vscode")
                && e.get("origin").is_some_and(|o| field(o, "kind", "human"))
                && Some(t) == last
                && command_fallback.is_empty()
            {
                *command_fallback = short(i);
            }
            continue;
        }
        return Some(short(i));
    }
    None
}

/// `$f`
fn first_prompt(head: &str) -> String {
    first_prompt_as(head, false)
}

/// `ah(head, mode)` (SDK 0.3.327): [`first_prompt`], `shown` as
/// [`prompt_of_entry_as`] reads it.
fn first_prompt_as(head: &str, shown: bool) -> String {
    let mut fallback = String::new();
    for line in head.split('\n') {
        if !is_user_line(line) || line.contains("\"tool_result\"") {
            continue;
        }
        if has_flag(line, "isMeta") || has_flag(line, "isCompactSummary") {
            continue;
        }
        if let Some(v) = parse_line(line)
            && let Some(p) = prompt_of_entry_as(&v, &mut fallback, shown)
        {
            return p;
        }
    }
    fallback
}

/// `uD` — "Image"/"Document" for media-only first prompts.
fn media_fallback(head: &str) -> String {
    for line in head.split('\n') {
        if !is_user_line(line) || line.contains("\"tool_result\"") || has_flag(line, "isMeta") {
            continue;
        }
        if line.contains("\"type\":\"image\"") || line.contains("\"type\": \"image\"") {
            return "Image".into();
        }
        if line.contains("\"type\":\"document\"") || line.contains("\"type\": \"document\"") {
            return "Document".into();
        }
    }
    String::new()
}

/// `EG` (SDK 0.3.358): the text of the first message another session sent, for
/// a chat with nothing else to name it by. Read from the line as it's written:
/// `/<cross-session-message\b[^>]*>(?:\\n)+(?!<\/)((?:[^"\\]|\\[^n])+)/`.
fn cross_session_fallback(head: &str) -> Option<String> {
    fn message(line: &str) -> Option<&str> {
        const TAG: &str = "<cross-session-message";
        line.match_indices(TAG).find_map(|(at, _)| {
            let after = &line[at + TAG.len()..];
            if after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                return None;
            }
            let (_, rest) = after.split_once('>')?;
            let body = rest.trim_start_matches("\\n");
            if body.len() == rest.len() || body.starts_with("</") {
                return None;
            }
            let mut chars = body.char_indices();
            let mut end = 0;
            while let Some((i, c)) = chars.next() {
                end = i;
                match c {
                    '"' => break,
                    '\\' if matches!(chars.next(), None | Some((_, 'n'))) => break,
                    _ => end = chars.offset(),
                }
            }
            Some(&body[..end]).filter(|b| !b.is_empty())
        })
    }
    head.split('\n')
        .filter(|l| is_user_line(l) && !l.contains("\"tool_result\""))
        .find_map(message)
        .map(|m| sanitize_title(&unescape(m)))
}

/// `uu`'s last summary (SDK 0.3.358): "Voice call" for a session whose head
/// or tail holds a voice-call talk line (`/"subtype": ?"voice_call_talk"/`).
fn voice_call_fallback(head: &str, tail: &str) -> Option<String> {
    [head, tail]
        .iter()
        .any(|t| {
            t.contains("\"subtype\":\"voice_call_talk\"")
                || t.contains("\"subtype\": \"voice_call_talk\"")
        })
        .then(|| "Voice call".to_owned())
}

/// `VS` (SDK 0.3.358) — sanitize a title: JS-trimmed, the first 200 code
/// points, each run of control / format characters (`\p{Cc}`, `\p{Cf}`,
/// U+2028, U+2029) one space, trimmed again. A run of format characters
/// beside a letter or sign that isn't ASCII keeps its joiner instead: it
/// belongs to an emoji or a Persian or Indic word.
fn sanitize_title(s: &str) -> String {
    use claudius_agent::js::{is_whitespace, trim};
    let cut = truncate_chars(trim(s), 200);
    let joins = |c: Option<char>| c.is_some_and(|c| !c.is_ascii() && !is_whitespace(c));
    let clean = TITLE_JUNK_RE.replace_all(&cut, |run: &regex::Captures| {
        let run = run.get(0).expect("the match");
        let of_format = !run
            .as_str()
            .contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'));
        let joiner = run.as_str().find(['\u{200c}', '\u{200d}']);
        let beside =
            joins(cut[..run.start()].chars().next_back()) || joins(cut[run.end()..].chars().next());
        match joiner.filter(|_| of_format && beside) {
            Some(at) => run.as_str()[at..].chars().take(1).collect(),
            None => " ".to_owned(),
        }
    });
    trim(&clean).to_owned()
}

/// `ol` — `<dir>/<sessionId>/custom-title.json` sidecar (read as lossy
/// UTF-8, like `readFile(…, "utf8")`).
pub(crate) fn sidecar_title(file: &Path, session_id: &str) -> Option<String> {
    let p = file.parent()?.join(session_id).join("custom-title.json");
    let raw = String::from_utf8_lossy(&std::fs::read(p).ok()?).into_owned();
    let v = parse_line(&raw)?;
    let t = sanitize_title(v.as_object()?.get("customTitle")?.as_str()?);
    (!t.is_empty()).then_some(t)
}

/// `sl` (SDK 0.3.327 `Ua`) — build `SDKSessionInfo` from head/tail. The
/// title is the last `custom-title` entry (tail, then the sidecar, then
/// head), then the last `ai-title` entry (tail, head), each read with
/// [`last_typed_field`]; `lastPrompt` and `summary` are the last line's
/// top-level field ([`last_json_field`]); the tag is the last `tag` entry.
/// The summary falls back to the first prompt, a media-only prompt, and
/// (0.3.358) another session's message and "Voice call".
/// 0.3.312 took the last `"<key>":"…"` text of any line for all five.
/// `archived` is left unset ([`listed_info`] reads it).
pub fn info_from_head_tail(
    session_id: &str,
    ht: &HeadTail,
    project_path: Option<&str>,
    sidecar: Option<String>,
) -> Option<SessionInfo> {
    InfoParts::of(ht).info(session_id, project_path, sidecar)
}

/// What [`info_from_head_tail`] takes from the head and tail.
pub(crate) struct InfoParts {
    /// The tail has a `custom-title` entry, so the sidecar isn't read.
    title_in_tail: bool,
    /// `None`: a sidechain, which isn't listed.
    read: Option<InfoRead>,
}

struct InfoRead {
    mtime_ms: i64,
    size: u64,
    tail_title: Option<String>,
    /// The head's title, or a generated one.
    other_title: Option<String>,
    /// The summary of a chat without a title.
    untitled: Option<String>,
    first_prompt: Option<String>,
    git_branch: Option<String>,
    cwd: Option<String>,
    tag: Option<String>,
    created_at: Option<i64>,
}

impl InfoParts {
    pub(crate) fn of(ht: &HeadTail) -> InfoParts {
        let (h, t) = (&ht.head, &ht.tail);
        let tail_title = last_typed_field(t, "custom-title");
        InfoParts {
            title_in_tail: tail_title.is_some(),
            read: InfoRead::of(ht, h, t, tail_title),
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        let len = |s: &Option<String>| s.as_ref().map_or(0, String::len);
        self.read.as_ref().map_or(0, |r| {
            [
                &r.tail_title,
                &r.other_title,
                &r.untitled,
                &r.first_prompt,
                &r.git_branch,
                &r.cwd,
                &r.tag,
            ]
            .into_iter()
            .map(len)
            .sum()
        })
    }

    fn info(
        &self,
        session_id: &str,
        project_path: Option<&str>,
        sidecar: Option<String>,
    ) -> Option<SessionInfo> {
        let r = self.read.as_ref()?;
        let custom_title = (r.tail_title.clone())
            .or(sidecar)
            .or_else(|| r.other_title.clone());
        let project = || project_path.filter(|p| !p.is_empty()).map(str::to_owned);
        Some(SessionInfo {
            session_id: session_id.to_owned(),
            summary: custom_title.clone().or_else(|| r.untitled.clone())?,
            last_modified: r.mtime_ms,
            file_size: Some(r.size),
            custom_title,
            first_prompt: r.first_prompt.clone(),
            git_branch: r.git_branch.clone(),
            cwd: r.cwd.clone().or_else(project),
            tag: r.tag.clone(),
            created_at: r.created_at,
            archived: None,
        })
    }
}

impl InfoRead {
    fn of(ht: &HeadTail, h: &str, t: &str, tail_title: Option<String>) -> Option<InfoRead> {
        let first_line = h.split('\n').next().unwrap_or("");
        if first_line.contains("\"isSidechain\":true")
            || first_line.contains("\"isSidechain\": true")
        {
            return None;
        }
        // `a || b || …`: an empty string falls through.
        let some = |v: Option<String>| v.filter(|s| !s.is_empty());
        let typed = |text: &str, entry_type: &str| some(last_typed_field(text, entry_type));
        let first_prompt = some(Some(first_prompt(h)));
        Some(InfoRead {
            mtime_ms: ht.mtime_ms,
            size: ht.size,
            tail_title: some(tail_title),
            other_title: typed(h, "custom-title")
                .or_else(|| typed(t, "ai-title"))
                .or_else(|| typed(h, "ai-title")),
            untitled: some(last_json_field(t, "lastPrompt", None))
                .or_else(|| some(last_json_field(t, "summary", None)))
                .or_else(|| first_prompt.clone())
                .or_else(|| some(Some(media_fallback(h))))
                .or_else(|| some(cross_session_fallback(h)))
                .or_else(|| voice_call_fallback(h, t)),
            first_prompt,
            git_branch: some(last_string_field(t, "gitBranch"))
                .or_else(|| some(first_string_field(h, "gitBranch"))),
            cwd: some(last_json_field(t, "relocatedCwd", Some("relocated")))
                .or_else(|| some(first_string_field(h, "cwd"))),
            tag: typed(t, "tag"),
            created_at: some(first_string_field(h, "timestamp"))
                .and_then(|ts| crate::js_date::date_parse(&ts)),
        })
    }
}

/// One session as `listSessions` (`TU` / 0.3.327 `YB`) and `getSessionInfo`
/// build it from its head and tail: the sidecar title only when the tail
/// has no `custom-title` entry, then [`info_from_head_tail`], then
/// `archived` from the mark beside the transcript.
pub(crate) fn listed_info(
    session_id: &str,
    file: &Path,
    facts: &HeadFacts,
    project_path: Option<&str>,
) -> Option<SessionInfo> {
    let sidecar = if facts.info.title_in_tail {
        None
    } else {
        sidecar_title(file, session_id)
    };
    let mark = crate::sessions_archived::read_mark(file, session_id);
    let mut info = facts.info.info(session_id, project_path, sidecar)?;
    info.archived = crate::sessions_archived::state(mark.as_ref(), || facts.last_prompt(file));
    Some(info)
}

/// `getSessionInfo`'s read of a found transcript (`xU`, 0.3.327 `GQ`): as a
/// listing reads it ([`listed_info`]).
fn info_for(session_id: &str, file: &Path, project_path: Option<&str>) -> Option<SessionInfo> {
    let facts = crate::session_heads::facts(file)?;
    listed_info(session_id, file, &facts, project_path)
}

/// `lib/server/sessions-store.ts` `list({ dir, limit, includeWorktrees })`:
/// the SDK's `listSessions` with `limit ?? 200` and
/// `includeWorktrees ?? true` ([`crate::sessions_list`]). `limit` is a JS
/// number (the `/api/sessions/all` route passes `Number(q) || 200`).
pub fn list(
    dir: Option<&str>,
    limit: Option<f64>,
    include_worktrees: Option<bool>,
) -> Vec<SessionInfo> {
    list_with(
        &crate::sessions_list::ListEnv::from_process(),
        dir,
        limit,
        include_worktrees,
    )
}

/// [`list`] against an explicit projects dir (tests).
pub fn list_with(
    env: &crate::sessions_list::ListEnv,
    dir: Option<&str>,
    limit: Option<f64>,
    include_worktrees: Option<bool>,
) -> Vec<SessionInfo> {
    let opts = crate::sessions_list::ListOptions::ts_list(dir, limit, include_worktrees);
    crate::sessions_list::list_sessions_in(&opts, env)
}

/// `forkSession` options (`ForkSessionOptions` minus `sessionStore`).
#[derive(Debug, Default, Clone)]
pub struct ForkOptions {
    pub up_to_message_id: Option<String>,
    pub title: Option<String>,
    pub dir: Option<String>,
}

/// `forkSession(id, { dir, upToMessageId, title })` (SDK `BU`): copy the
/// session into a new `<new id>.jsonl` next to it and return the new id. The
/// copy is built by [`crate::fork`].
pub fn fork(session_id: &str, opts: &ForkOptions) -> anyhow::Result<String> {
    let (file, buf) = fork_source(session_id, opts.dir.as_deref())?;
    let (up_to, title) = (opts.up_to_message_id.as_deref(), opts.title.as_deref());
    let (text, fork_id) = fork_text(&file, &buf, session_id, up_to, title)?;
    write_fork(&file, &fork_id, &text)?;
    Ok(fork_id)
}

/// [`fork`]'s lookup: the session's transcript and its bytes, or the SDK's
/// error.
pub fn fork_source(session_id: &str, dir: Option<&str>) -> anyhow::Result<(PathBuf, Vec<u8>)> {
    if !is_uuid(session_id) {
        anyhow::bail!("Invalid sessionId: {session_id}");
    }
    let env = crate::sessions_list::ListEnv::from_process();
    crate::session_file::read_source(session_id, dir, &env).ok_or_else(|| {
        match dir.filter(|d| !d.is_empty()) {
            Some(d) => {
                anyhow::anyhow!("Session {session_id} not found in project directory for {d}")
            }
            None => anyhow::anyhow!("Session {session_id} not found"),
        }
    })
}

/// [`fork`] after the lookup: fork `file` (`<project dir>/<session_id>.jsonl`)
/// into a sibling `<new id>.jsonl`, written like the SDK's `Xc`: one
/// `JSON.stringify` line per entry, mode 0600, truncating.
pub fn fork_file(
    file: &Path,
    session_id: &str,
    up_to_message_id: Option<&str>,
    title: Option<&str>,
) -> anyhow::Result<String> {
    let buf = std::fs::read(file)?;
    let (text, fork_id) = fork_text(file, &buf, session_id, up_to_message_id, title)?;
    write_fork(file, &fork_id, &text)?;
    Ok(fork_id)
}

/// [`fork_file`] short of the write: the JSONL text of a fork of `buf`,
/// `file`'s bytes, and its new id.
pub fn fork_text(
    file: &Path,
    buf: &[u8],
    session_id: &str,
    up_to_message_id: Option<&str>,
    title: Option<&str>,
) -> anyhow::Result<(String, String)> {
    let sidecar = sidecar_title(file, session_id);
    let loaded = crate::fork::load(buf, session_id);
    let req = crate::fork::ForkRequest {
        session_id,
        up_to_message_id,
        title,
        now: chrono::Utc::now()
            .format("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string(),
    };
    let (entries, fork_id) =
        crate::fork::build(&loaded, &req, || fork_title(buf, sidecar), &mut || {
            uuid::Uuid::new_v4().to_string()
        })?;
    // SDK 0.3.352 `vp(JSON.stringify(i), i)` replaces lone surrogates with
    // U+FFFD when writing the forked JSONL.
    fn well_formed(v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(crate::js_string::lossy(s).into_owned()),
            Value::Array(a) => Value::Array(a.iter().map(well_formed).collect()),
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, val)| (crate::js_string::lossy(k).into_owned(), well_formed(val)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    let mut text = String::new();
    for e in &entries {
        text.push_str(&crate::js_string::stringify(&well_formed(e)));
        text.push('\n');
    }
    Ok((text, fork_id))
}

/// [`fork_file`]'s write: `text` as `<fork_id>.jsonl` next to `file`.
pub fn write_fork(file: &Path, fork_id: &str, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let dir = file
        .parent()
        .ok_or_else(|| anyhow::anyhow!("transcript has no parent directory"))?;
    // `fork_id` is a fresh v4 uuid ([`fork_text`]), so the name can't
    // escape `dir`; anything else is refused.
    if !is_uuid(fork_id) {
        anyhow::bail!("Invalid fork id: {fork_id}");
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut out = opts.open(dir.join(format!("{fork_id}.jsonl")))?;
    out.write_all(text.as_bytes())?;
    Ok(())
}

/// The fork's title fallback (the closure `WUe` hands `$j`, SDK 0.3.327):
/// the tail's last `custom-title` entry (even `""`, which then falls
/// through), else the sidecar or the head's; then the last `ai-title`
/// entry (tail, head); then the first prompt as shown. Entries are read
/// with [`last_typed_field`] (0.3.312 took the last `"customTitle":"…"`
/// text of any line).
fn fork_title(buf: &[u8], sidecar: Option<String>) -> String {
    let head = lossy(&buf[..buf.len().min(HEAD_TAIL)]);
    let tail = lossy(&buf[buf.len().saturating_sub(HEAD_TAIL)..]);
    let custom = match last_typed_field(&tail, "custom-title") {
        Some(c) => Some(c),
        None => sidecar.or_else(|| last_typed_field(&head, "custom-title")),
    };
    [
        custom,
        last_typed_field(&tail, "ai-title"),
        last_typed_field(&head, "ai-title"),
    ]
    .into_iter()
    .flatten()
    .find(|t| !t.is_empty())
    .unwrap_or_else(|| first_prompt_as(&head, true))
}

/// CC 2.1.319 (`lib/shared/rename-warning.ts`): the engine's wording for a
/// rename the index took but the transcript didn't, verbatim.
pub const RENAME_MAY_NOT_LAST_WARNING: &str =
    "The new name may not last: the session transcript could not be updated";

/// `/\bSession \S+ not found\b/`, a fixed pattern: JS `\b` is ASCII, JS `\S`
/// is everything but `js::is_whitespace`.
static MISSING_TRANSCRIPT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?-u:\b)Session [^{JS_SPACE}]+ not found(?-u:\b)"
    ))
    .unwrap()
});

/// `isMissingTranscriptError(err)` on a [`rename`] error's message: the "no
/// transcript yet" errors (`Session <id> not found …`), which aren't a lost
/// write (the pending mirror re-sends the name, or nobody else reads one).
/// Anything else (EACCES, ENOSPC, an invalid id …) is a transcript that
/// could not be updated.
pub fn is_missing_transcript_error(message: &str) -> bool {
    MISSING_TRANSCRIPT_RE.is_match(message)
}

/// `renameSession(id, title, { dir })` — append a `custom-title` entry to
/// the existing transcript (never creates one).
pub fn rename(session_id: &str, title: &str, dir: Option<&str>) -> anyhow::Result<()> {
    if !is_uuid(session_id) {
        anyhow::bail!("Invalid sessionId: {session_id}");
    }
    let t = claudius_agent::js::trim(title);
    if t.is_empty() {
        anyhow::bail!("title must be non-empty");
    }
    let line =
        serde_json::json!({"type": "custom-title", "customTitle": t, "sessionId": session_id})
            .to_string()
            + "\n";
    let env = crate::sessions_list::ListEnv::from_process();
    // `Zde` / `FO`; the error is Node's text (`EACCES: permission denied, open
    // '<path>'`).
    match crate::session_file::append(session_id, dir, &line, &env) {
        Ok(true) => Ok(()),
        Err(e) => Err(anyhow::anyhow!(e.message)),
        Ok(false) => match dir.filter(|d| !d.is_empty()) {
            Some(d) => anyhow::bail!("Session {session_id} not found in project directory for {d}"),
            // The SDK lists the projects dir first (`m3`), so a missing or
            // unreadable one has its own message.
            None if std::fs::read_dir(&env.projects).is_err() => {
                anyhow::bail!("Session {session_id} not found (no projects directory)")
            }
            None => anyhow::bail!("Session {session_id} not found in any project directory"),
        },
    }
}

/// `getSessionInfo(id, { dir })`: the transcript the SDK's lookup picks
/// ([`crate::session_file::find`]), read as `xU` reads it (not through a
/// symlink, so a linked or directory `<id>.jsonl` is `None`).
pub fn info(session_id: &str, dir: Option<&str>) -> Option<SessionInfo> {
    info_in(
        session_id,
        dir,
        &crate::sessions_list::ListEnv::from_process(),
    )
}

/// [`info`] against an explicit projects dir (tests).
pub fn info_in(
    session_id: &str,
    dir: Option<&str>,
    env: &crate::sessions_list::ListEnv,
) -> Option<SessionInfo> {
    if !is_uuid(session_id) {
        return None;
    }
    let found = crate::session_file::find(session_id, dir, env)?;
    info_for(session_id, &found.file, found.project_path.as_deref())
}

/// [`info`] of several chats of `dir`, with one `git worktree list` for all.
pub fn infos<'a>(dir: &'a str) -> impl Fn(&str) -> Option<SessionInfo> + 'a {
    let env = crate::sessions_list::ListEnv::from_process();
    let worktrees = std::cell::OnceCell::new();
    move |id| {
        if !is_uuid(id) {
            return None;
        }
        let found = crate::session_file::find_among(id, Some(dir), &env, &worktrees)?;
        info_for(id, &found.file, found.project_path.as_deref())
    }
}

/// Whether a chat of `dir` has a transcript, wherever a resume would find it,
/// with one `git worktree list` for all. One that can't be asked for counts.
pub(crate) fn transcripts_of(dir: &str) -> impl Fn(&str) -> bool + use<> {
    let (dir, root) = (dir.to_owned(), crate::paths::project_root(dir));
    let env = crate::sessions_list::ListEnv::from_process();
    let worktrees = std::cell::OnceCell::new();
    move |id| {
        let Some(own) = crate::paths::within(&root, &format!("{id}.jsonl")) else {
            return true;
        };
        !matches!(own.try_exists(), Ok(false))
            || is_uuid(id)
                && crate::session_file::find_among(id, Some(&dir), &env, &worktrees).is_some()
    }
}

/// The transcript `getSessionMessages(id, { dir })` reads: the file
/// [`crate::session_file::find`] picks (read through a symlink).
pub fn transcript_file(session_id: &str, dir: Option<&str>) -> Option<PathBuf> {
    if !is_uuid(session_id) {
        return None;
    }
    let env = crate::sessions_list::ListEnv::from_process();
    crate::session_file::find(session_id, dir, &env).map(|found| found.file)
}

/// The transcript a resume of `id` in `cwd` reads: the one its history comes
/// from ([`transcript_file`]), which for a linked, decomposed or long `cwd`
/// isn't in the folder the raw path encodes to. Where that finds none, the
/// file in the raw folder, where TS looks for all but the history.
pub(crate) fn resumed_file(id: &str, cwd: &str) -> Option<PathBuf> {
    if !crate::is_safe_id(id) {
        return None;
    }
    transcript_file(id, Some(cwd))
        .or_else(|| crate::paths::within(&crate::paths::project_root(cwd), &format!("{id}.jsonl")))
}

/// `getSessionMessages(id, { dir, includeSystemMessages })` → `SessionMessage[]`,
/// from the transcript [`crate::session_file::find`] picks (read through a
/// symlink; a directory or a failed read is `[]`), through the plan cache
/// ([`crate::transcript_cache`]).
pub fn messages(session_id: &str, dir: Option<&str>, include_system: bool) -> Vec<Value> {
    transcript_file(session_id, dir)
        .and_then(|file| crate::transcript_cache::values(&file, include_system).ok())
        .unwrap_or_default()
}

/// [`messages`] as `JSON.stringify` writes the array, appended to `out`,
/// built straight from the messages' lines (no `Value` for the whole list).
pub fn write_messages_json(
    session_id: &str,
    dir: Option<&str>,
    include_system: bool,
    out: &mut String,
) {
    out.push('[');
    let at = out.len();
    if let Some(file) = transcript_file(session_id, dir)
        && crate::transcript_cache::write_all(&file, include_system, out).is_err()
    {
        out.truncate(at);
    }
    out.push(']');
}

/// The `limit` messages of [`messages`] before the one whose `uuid` is
/// `before` (or the last `limit`): what `GET /api/sessions/:id/transcript`
/// slices, read from the messages' own lines once the file's plan is cached.
pub fn messages_page(
    session_id: &str,
    dir: Option<&str>,
    include_system: bool,
    before: Option<&str>,
    limit: f64,
) -> crate::transcript_cache::Page {
    use crate::transcript_cache as cache;
    transcript_file(session_id, dir)
        .and_then(|file| cache::page(&file, include_system, before, limit).ok())
        .unwrap_or_else(|| cache::empty_page(before, limit))
}

/// `remove(id, dir)` (`deleteSession`, [`crate::session_file::delete`]):
/// `Err` is the thrown error's `message`.
pub fn remove(session_id: &str, dir: Option<&str>) -> Result<(), String> {
    crate::session_file::delete(
        session_id,
        dir,
        &crate::sessions_list::ListEnv::from_process(),
    )
}

/// The folder to open chat `id` in, and whose database has its title, draft
/// and queue: the one its transcript records, spelled as its workspace is
/// (GF803). A chat that has a row under the recorded spelling, as the TS app
/// makes, stays there with what it saved.
pub fn home_cwd(id: &str) -> Option<String> {
    let cwd = info(id, None)?.cwd.filter(|c| !c.is_empty())?;
    let spellings = crate::same_folder::Spellings::read();
    let root = spellings.of(&cwd);
    if root == cwd {
        return Some(cwd);
    }
    let file = |c: &str| crate::paths::db_path(c).to_string_lossy().into_owned();
    let apart = !crate::same_folder::same_entry(&file(&cwd), &file(root));
    if apart && crate::sessions_db::is_indexed(&cwd, id) {
        return Some(cwd);
    }
    Some(root.to_owned())
}

/// The disk half of `DELETE /api/sessions/file/:id` (CC 2.1.314: a deleted
/// session stays deleted), once the route has ended an idle live copy:
///
/// 1. [`remove`] the transcript. Where that throws, a message matching
///    `/\bnot found\b/i` ([`is_transcript_not_found`]) is let through only
///    when no project holds a transcript of the session ([`info`] without a
///    `dir`): a session renamed before its first message has an index row
///    and nothing else, while a stale `dir` that misses a real transcript
///    must still fail. Any other throw is the `Err` (the route's 500).
/// 2. Best effort, each failure ignored: the legacy title
///    ([`crate::sessions_db::delete_legacy_title`], first, since a title
///    read would copy it back into a row), the index row
///    ([`crate::sessions_db::delete_indexed_session`], which
///    `/api/sessions/all` would list as a title-only stub), and the saved
///    tab strips ([`crate::open_tabs::remove_session_from_saved_tabs`],
///    whose active tab the next chat boot would resume and re-index), and the
///    rest Claudius keeps of the chat ([`crate::chat_data`]).
pub fn delete_session(session_id: &str, dir: Option<&str>) -> Result<(), String> {
    if let Err(e) = remove(session_id, dir)
        && (!is_transcript_not_found(&e) || info(session_id, None).is_some())
    {
        return Err(e);
    }
    let _ = crate::sessions_db::delete_legacy_title(session_id);
    let _ = crate::sessions_db::delete_indexed_session(session_id);
    // Another project can have a copy of the chat: that one keeps its data.
    let env = crate::sessions_list::ListEnv::from_process();
    if crate::session_file::find(session_id, None, &env).is_none() {
        crate::chat_data::remove_all(session_id, dir);
    }
    let _ = crate::open_tabs::remove_session_from_saved_tabs(session_id);
    Ok(())
}

/// `/\bnot found\b/i.test(message)`: ASCII case folding, `\b` against
/// `[A-Za-z0-9_]`.
pub fn is_transcript_not_found(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    let b = lower.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    lower
        .match_indices("not found")
        .any(|(i, m)| (i == 0 || !word(b[i - 1])) && b.get(i + m.len()).is_none_or(|&c| !word(c)))
}

/// `stringifyContent` (sessions-store.ts), with `""` where the TS throws
/// (see [`try_stringify_content`]).
pub fn stringify_content(content: &Value) -> String {
    try_stringify_content(Some(content)).unwrap_or_default()
}

/// `stringifyContent(content)`, `None` being `undefined`. Returns `None`
/// where the TS throws a `TypeError`: a `null` content block (`c.type`) or a
/// `null` tool_result part (`p.text`). Other non-object blocks have no
/// `type` and are skipped.
pub fn try_stringify_content(content: Option<&Value>) -> Option<String> {
    use claudius_agent::js;
    let parts = match content {
        Some(Value::String(s)) => return Some(s.clone()),
        Some(Value::Array(parts)) => parts,
        _ => return Some(String::new()),
    };
    let mut out = Vec::new();
    for c in parts {
        if c.is_null() {
            return None;
        }
        let str_of = |k: &str| c.get(k).and_then(Value::as_str);
        match str_of("type") {
            Some("text") => out.extend(str_of("text").map(str::to_owned)),
            Some("thinking") => out.extend(str_of("thinking").map(|t| format!("[thinking]\n{t}"))),
            Some("tool_use") => {
                // `String(c.name)` / `JSON.stringify(c.input ?? {}, null, 2)`.
                let empty = Value::Object(Map::new());
                let input = c.get("input").filter(|v| !v.is_null()).unwrap_or(&empty);
                out.push(format!(
                    "[tool_use {}]\n{}",
                    js::to_string(c.get("name")),
                    js::stringify_pretty(input)
                ));
            }
            Some("tool_result") => {
                let text = match c.get("content") {
                    Some(Value::String(s)) => s.clone(),
                    // `inner.map((p) => p.text ?? "").join("")`.
                    Some(Value::Array(inner)) => {
                        let mut text = String::new();
                        for p in inner {
                            if p.is_null() {
                                return None;
                            }
                            match p.get("text") {
                                None | Some(Value::Null) => {}
                                t => text.push_str(&js::to_string(t)),
                            }
                        }
                        text
                    }
                    _ => String::new(),
                };
                out.push(format!("[tool_result]\n{text}"));
            }
            _ => {}
        }
    }
    Some(out.join("\n\n"))
}

/// `exportPlainText`: the whole conversation, pre-compaction turns included
/// ([`crate::compacted_history::full_history`], without system messages),
/// or the post-compact chain ([`messages`]) where that read fails. A
/// compaction summary (`isCompactSummary`) is labelled as one. `None` where
/// the TS throws, on a summary / `user` / `assistant` message whose
/// `message` is `null` or missing (`m.message.content`), or on content
/// [`try_stringify_content`] rejects.
pub fn export_plain_text(session_id: &str, dir: Option<&str>) -> Option<String> {
    let all = crate::compacted_history::full_history(session_id, dir, false)
        .unwrap_or_else(|_| messages(session_id, dir, false));
    let mut out = Vec::new();
    for m in all {
        if m.get("isCompactSummary") == Some(&Value::Bool(true)) {
            let message = m.get("message").filter(|v| !v.is_null())?;
            out.push(format!(
                "---\n[Compacted earlier conversation. Summary:]\n\n{}\n---\n",
                try_stringify_content(message.get("content"))?
            ));
            continue;
        }
        let head = match m.get("type").and_then(Value::as_str) {
            Some("user") => "# User\n\n",
            Some("assistant") => "# Claude\n\n",
            Some("system") => {
                out.push("---\n[system]\n".to_owned());
                continue;
            }
            _ => continue,
        };
        let message = m.get("message").filter(|v| !v.is_null())?;
        out.push(format!(
            "{head}{}\n",
            try_stringify_content(message.get("content"))?
        ));
    }
    Some(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_field_scanners() {
        let t = r#"{"a":"x","customTitle":"one"}
{"customTitle": "two \"q\""}"#;
        assert_eq!(first_string_field(t, "customTitle").as_deref(), Some("one"));
        assert_eq!(
            last_string_field(t, "customTitle").as_deref(),
            Some("two \"q\"")
        );
    }

    /// GF157: as the SDK's `VS`.
    #[test]
    fn a_title_keeps_the_joiners_its_letters_need() {
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        let persian = "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}";
        for (title, want) in [
            (family, family),
            (persian, persian),
            ("a\u{200d}b", "a b"),
            ("a\u{200d}\u{e9}", "a\u{200d}\u{e9}"),
            (
                "\u{e9}\u{200b}\u{200d}\u{200c}\u{e9}",
                "\u{e9}\u{200d}\u{e9}",
            ),
            ("\u{e9}\u{200b}\u{e9}", "\u{e9} \u{e9}"),
            ("\u{e9}\u{7}\u{200d}\u{e9}", "\u{e9} \u{e9}"),
            ("\u{a0}x\u{3000}\u{200d}y", "x\u{3000} y"),
        ] {
            assert_eq!(sanitize_title(title), want, "{title:?}");
        }
        // Cut first: the joiners count.
        let long = format!("{}\u{200b}\u{200b}yz", "x".repeat(198));
        assert_eq!(sanitize_title(&long), "x".repeat(198));
    }

    /// GF21: another session's message names a chat that has nothing else.
    #[test]
    fn a_chat_with_only_another_sessions_message_is_named_by_it() {
        let summary = |content: Value| {
            let line =
                serde_json::json!({"type": "user", "message": {"content": content}}).to_string();
            let ht = HeadTail {
                head: line.clone(),
                tail: line,
                mtime_ms: 0,
                size: 1,
            };
            info_from_head_tail("s", &ht, None, None).map(|i| i.summary)
        };
        let from = |body: &str| {
            Value::from(format!(
                "<cross-session-message from=\"x\">{body}</cross-session-message>"
            ))
        };
        for (content, want) in [
            (from("\n\nsay \"hi\"\tnow\n"), Some("say \"hi\" now")),
            (from("one line"), None),
            (from("\n"), None),
            (
                Value::from(
                    "<cross-session-message>\n</cross-session-message><cross-session-message>\nsecond\n",
                ),
                Some("second"),
            ),
            (Value::from("<cross-session-messages>\nx\n"), None),
            (
                serde_json::json!([{"type": "text", "text": from("\nhi\n")}, {"type": "image"}]),
                Some("Image"),
            ),
        ] {
            assert_eq!(summary(content.clone()).as_deref(), want, "{content}");
        }
    }

    /// GF21: a prompt typed into the VS Code extension that starts with a tag.
    #[test]
    fn a_vs_code_prompt_may_start_with_a_tag() {
        let entry = |more: Value| {
            let mut e = serde_json::json!({"type": "user", "entrypoint": "claude-vscode", "origin": {"kind": "human"},
                "message": {"content": [{"type": "text", "text": "<a> x"}, {"type": "text", "text": "<b> y"}]}});
            e.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            e.to_string()
        };
        let own = entry(serde_json::json!({}));
        assert_eq!(first_prompt(&own), "<b> y");
        assert_eq!(
            first_prompt(&entry(serde_json::json!({"origin": {"kind": "peer"}}))),
            ""
        );
        assert_eq!(
            first_prompt(&entry(serde_json::json!({"entrypoint": "cli"}))),
            ""
        );
        let plain = serde_json::json!({"type": "user", "message": {"content": "plain"}});
        assert_eq!(first_prompt(&format!("{own}\n{plain}")), "plain");
    }

    /// GF23: as SDK 0.3.358 titles a fork.
    #[test]
    fn a_forks_title_leaves_out_what_the_host_put_in() {
        for (text, host, want) in [
            (
                "SECRET hello",
                serde_json::json!([{"text": "SECRET"}]),
                "hello",
            ),
            (
                "SECRET hello",
                serde_json::json!([{"text": "SECRET", "shown": "$& One:"}]),
                "$& One: hello",
            ),
            (
                "SECRET a SECRET",
                serde_json::json!([{"text": "SECRET"}, null]),
                "a SECRET",
            ),
            // Not when a tag would come first: that isn't a prompt.
            (
                "SECRET<b>x</b> hello",
                serde_json::json!([{"text": "SECRET"}]),
                "SECRET<b>x</b> hello",
            ),
            ("SECRET hello", serde_json::json!("SECRET"), "SECRET hello"),
        ] {
            let e =
                serde_json::json!({"type": "user", "hostText": host, "message": {"content": text}});
            let title = |shown| prompt_of_entry_as(&e, &mut String::new(), shown);
            assert_eq!(title(true).as_deref(), Some(want), "{host}");
            assert_eq!(title(false).as_deref(), Some(text));
        }
    }

    #[test]
    fn first_prompt_skips_meta_and_commands() {
        let head = [
            r#"{"type":"user","isMeta":true,"message":{"content":"meta"}}"#,
            r#"{"type":"user","message":{"content":"<command-name>/clear</command-name>"}}"#,
            r#"{"type":"user","message":{"content":"<local-command-stdout>x</local-command-stdout>"}}"#,
            r#"{"type":"user","message":{"content":[{"type":"text","text":"real\nprompt"}]}}"#,
        ]
        .join("\n");
        assert_eq!(first_prompt(&head), "real prompt");
        assert_eq!(
            first_prompt(&head.lines().take(3).collect::<Vec<_>>().join("\n")),
            "/clear"
        );
    }

    #[test]
    fn pasted_blocks_unwrap_like_sdk() {
        let t = "this\n\n<pasted_content id=\"ab12\">\nPROD failed\n</pasted_content id=\"ab12\">\n\ntail";
        assert_eq!(strip_pasted(t), "thisPROD failedtail");
        assert_eq!(strip_pasted("plain"), "plain");
        assert_eq!(
            strip_pasted("<pasted_content id=\"zz\">x"),
            "<pasted_content id=\"zz\">x"
        );
    }
}
