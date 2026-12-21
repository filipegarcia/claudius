//! The `@` mention picker's pure half: `components/chat/at-mention.ts`
//! (`parseAtMentionQuery`, `normalizeFileMentionQuery`, `itemToken`,
//! `filterAgents`), `AtMentionPicker.tsx`'s `fsListErrorText`, its request
//! URLs and count label, and the `@` / `/` tokens and the guarded splice
//! `PromptInput.tsx`'s `insertAtMention` / `insertSlashCommand` run
//! (at-mention.ts's `atTokenBeforeCaret`, `caretToken`, `spliceCaretToken`,
//! `atMentionBody`). Replayed against the TS by
//! `tests/composer_pickers_golden.rs`.

use claudius_agent::js;
use claudius_core::collate::locale_compare;
use serde_json::Value;

use crate::slash::{floor_boundary, slash_token_before_caret};

/// `AGENT_PREFIX` (at-mention.ts:20).
pub const AGENT_PREFIX: &str = "agent-";
/// `PICKER_LIMIT` (at-mention.ts:23): the rows either source shows.
pub const PICKER_LIMIT: usize = 30;
/// The `limit` the file search asks for (AtMentionPicker.tsx:78).
pub const FS_LIST_LIMIT: &str = "50";
/// The header (AtMentionPicker.tsx:200).
pub const HEADER: &str = "@-mention \u{b7} Tab to insert";
/// The count while a list loads (AtMentionPicker.tsx:194).
pub const LOADING: &str = "loading\u{2026}";
/// Note shown when a file search was partial and matched nothing (AtMentionPicker.tsx:336, CC 2.1.331).
pub const TRUNCATED_NOTE: &str =
    "This workspace is too large to search every file \u{2014} some matches may be missing.";

/// An SDK-loaded agent (`Agent`, from `/api/sessions/<id>/agents`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub name: String,
    pub description: Option<String>,
    pub model: Option<String>,
}

/// A `/api/fs/list` entry, as the picker keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsEntry {
    pub rel_path: String,
    pub dir: bool,
}

/// A picker row (`PickerItem`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerItem {
    File { rel_path: String, dir: bool },
    Agent(Agent),
}

impl PickerItem {
    /// The row's label (the path, or the agent's name).
    pub fn label(&self) -> &str {
        match self {
            PickerItem::File { rel_path, .. } => rel_path,
            PickerItem::Agent(a) => &a.name,
        }
    }

    /// The agent row's aside: `item.model ?? item.description`.
    pub fn aside(&self) -> Option<&str> {
        match self {
            PickerItem::File { .. } => None,
            PickerItem::Agent(a) => a.model.as_deref().or(a.description.as_deref()),
        }
    }

    /// The lucide icon (`Bot`, `Folder`, `File`).
    pub fn icon(&self) -> &'static str {
        match self {
            PickerItem::Agent(_) => "Bot",
            PickerItem::File { dir: true, .. } => "Folder",
            PickerItem::File { .. } => "File",
        }
    }
}

/// `atTokenBeforeCaret(before)` (at-mention.ts:169):
/// `/(^|\s)@([^\s@]*)$/`'s token, without its `@`.
pub fn at_token_before_caret(before: &str) -> Option<&str> {
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| crate::rules::is_js_space(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let tok = before[start..].strip_prefix('@')?;
    (!tok.contains('@')).then_some(tok)
}

/// `caretToken(value, caret, sigil)` (at-mention.ts:189): the `@` or `/`
/// token ending at `caret`: its body (no sigil) and its sigil's byte
/// offset in `value`.
pub fn caret_token(value: &str, caret: usize, sigil: char) -> Option<(&str, usize)> {
    let caret = floor_boundary(value, caret);
    let before = &value[..caret];
    let query = match sigil {
        '@' => at_token_before_caret(before),
        _ => slash_token_before_caret(before),
    }?;
    // The sigil is one ASCII byte.
    Some((query, caret - query.len() - 1))
}

/// `followCaretToken(value, caret, sigil, openStart)` (at-mention.ts:211, CC 2.1.347).
pub fn follow_caret_token(
    value: &str,
    caret: usize,
    sigil: char,
    open_start: Option<usize>,
) -> Option<String> {
    let open_start = open_start?;
    let (query, start) = caret_token(value, caret, sigil)?;
    (start == open_start).then(|| query.to_owned())
}

/// `spliceCaretToken(value, caret, sigil, query, insert)` (at-mention.ts:229,
/// CC 2.1.347): when the token before the caret is still `query` (the one
/// the menu shows), the whole token (the part after the caret too: up to
/// whitespace, or another `@` for a mention) becomes `<sigil><insert> `,
/// a space after it reused. The new text and the caret, just after the
/// inserted space; `None` (no edit) when it isn't that token.
pub fn splice_caret_token(
    value: &str,
    caret: usize,
    sigil: char,
    query: &str,
    insert: &str,
) -> Option<(String, usize)> {
    let (tok, start) = caret_token(value, caret, sigil)?;
    if tok != query {
        return None;
    }
    let caret = floor_boundary(value, caret);
    let after = &value[caret..];
    // `/^[^\s@]*/` or `/^\S*/`.
    let tail = after
        .find(|c: char| crate::rules::is_js_space(c) || (sigil == '@' && c == '@'))
        .unwrap_or(after.len());
    let rest = &after[tail..];
    let head = format!("{}{sigil}{insert} ", &value[..start]);
    let at = head.len();
    Some((
        format!("{head}{}", rest.strip_prefix(' ').unwrap_or(rest)),
        at,
    ))
}

/// `insertAtMention(rel)` (PromptInput.tsx:1934, CC 2.1.347):
/// `spliceCaretToken(value, caret, "@", query, rel)`, `query` the token the
/// menu shows. `None` when the token before the caret isn't that one.
pub fn insert_at_mention(
    value: &str,
    caret: usize,
    query: &str,
    rel: &str,
) -> Option<(String, usize)> {
    splice_caret_token(value, caret, '@', query, rel)
}

/// `parseAtMentionQuery(query)` (at-mention.ts:31): agent mode, and its
/// filter (empty in file mode).
pub fn parse_at_mention_query(query: &str) -> (bool, &str) {
    match query.strip_prefix(AGENT_PREFIX) {
        Some(f) => (true, f),
        None => (false, ""),
    }
}

/// `normalizeFileMentionQuery(query)` (at-mention.ts:43): a leading and a
/// trailing `"` dropped (a quoted pick reopened on its token, CC 2.1.346),
/// then one leading `./`.
pub fn normalize_file_mention_query(query: &str) -> &str {
    let q = query.strip_prefix('"').unwrap_or(query);
    let q = q.strip_suffix('"').unwrap_or(q);
    q.strip_prefix("./").unwrap_or(q)
}

/// `itemToken(item)` (at-mention.ts:85): what the pick inserts after `@`,
/// a file's path quoted when it needs to be (CC 2.1.346).
pub fn item_token(item: &PickerItem) -> String {
    match item {
        PickerItem::File { rel_path, .. } => at_mention_body(rel_path),
        PickerItem::Agent(a) => format!("{AGENT_PREFIX}{}", a.name),
    }
}

/// `atMentionBody(path)` (at-mention.ts:65, CC 2.1.346): the token body
/// (no `@`) for a file path. Plain ASCII path characters
/// (`/^[A-Za-z0-9_./-]+$/`) go as they are; a path holding `"` stays
/// unquoted, its backslashes doubled and its spaces backslash-escaped (the
/// engine reads `@"([^"]+)"`); anything else is quoted.
pub fn at_mention_body(path: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-');
    if !path.is_empty() && path.chars().all(safe) {
        return path.to_owned();
    }
    if path.contains('"') {
        return path.replace('\\', "\\\\").replace(' ', "\\ ");
    }
    format!("\"{path}\"")
}

/// `atMentionToken(path)` (at-mention.ts:73, CC 2.1.346): `@` and
/// [`at_mention_body`].
pub fn at_mention_token(path: &str) -> String {
    format!("@{}", at_mention_body(path))
}

/// `atMenuKeyAction` result (at-mention.ts:125, CC 2.1.331).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtMenuKeyAction {
    Hold,
    Pass,
    Pick,
}

/// `atMenuKeyAction` (at-mention.ts:125, CC 2.1.331).
pub fn at_menu_key_action(loading: bool, rows: usize) -> AtMenuKeyAction {
    if loading {
        AtMenuKeyAction::Hold
    } else if rows == 0 {
        AtMenuKeyAction::Pass
    } else {
        AtMenuKeyAction::Pick
    }
}

/// `atTokenBlocksEnter` (at-mention.ts:137, CC 2.1.331).
pub fn at_token_blocks_enter(at_query: Option<&str>, no_rows_for: Option<&str>) -> bool {
    match at_query {
        Some(q) => no_rows_for != Some(q),
        None => false,
    }
}

/// `heldEnterOutcome` result (at-mention.ts:152, CC 2.1.331).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldEnterOutcome {
    Wait,
    Drop,
    Send,
}

/// `heldEnterOutcome` (at-mention.ts:152, CC 2.1.331).
pub fn held_enter_outcome(
    held_for: &str,
    query: &str,
    loading: bool,
    rows: usize,
) -> HeldEnterOutcome {
    if query != held_for {
        return HeldEnterOutcome::Drop;
    }
    if loading {
        return HeldEnterOutcome::Wait;
    }
    if rows == 0 {
        HeldEnterOutcome::Send
    } else {
        HeldEnterOutcome::Drop
    }
}

/// `filterAgents(agents, filter)` (at-mention.ts:62): a case-insensitive
/// substring of the name or description, by `localeCompare` of the names
/// (stable), at most [`PICKER_LIMIT`].
pub fn filter_agents(agents: &[Agent], filter: &str) -> Vec<PickerItem> {
    let needle = filter.to_lowercase();
    let mut hits: Vec<&Agent> = agents
        .iter()
        .filter(|a| {
            a.name.to_lowercase().contains(&needle)
                || a.description
                    .as_ref()
                    .is_some_and(|d| d.to_lowercase().contains(&needle))
        })
        .collect();
    hits.sort_by(|a, b| locale_compare(&a.name, &b.name));
    hits.into_iter()
        .take(PICKER_LIMIT)
        .map(|a| PickerItem::Agent(a.clone()))
        .collect()
}

/// `fsListErrorText(status, body)` (AtMentionPicker.tsx:22): the error row
/// for a 403 or a 5xx (`body.error ?? "Search failed (HTTP <status>)"`),
/// else nothing.
pub fn fs_list_error_text(status: u16, body: &Value) -> Option<String> {
    if status != 403 && status < 500 {
        return None;
    }
    Some(match body.get("error") {
        None | Some(Value::Null) => format!("Search failed (HTTP {status})"),
        Some(Value::String(s)) => s.clone(),
        Some(other) => js::to_string(Some(other)),
    })
}

/// `application/x-www-form-urlencoded` (`URLSearchParams.toString()`).
fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b' ' => out.push('+'),
            b'*' | b'-' | b'.' | b'_' => out.push(b as char),
            _ if b.is_ascii_alphanumeric() => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The file search's URL (AtMentionPicker.tsx:78): `q` (normalized),
/// `limit=50`, then `cwd` when there is one.
pub fn fs_list_url(query: &str, cwd: Option<&str>) -> String {
    let mut url = format!(
        "/api/fs/list?q={}&limit={FS_LIST_LIMIT}",
        form_encode(normalize_file_mention_query(query))
    );
    if let Some(c) = cwd.filter(|c| !c.is_empty()) {
        url.push_str("&cwd=");
        url.push_str(&form_encode(c));
    }
    url
}

/// `/api/sessions/<encodeURIComponent(id)>/agents` (AtMentionPicker.tsx:107).
pub fn agents_url(session_id: &str) -> String {
    format!(
        "/api/sessions/{}/agents",
        crate::rules::encode_uri_component(session_id)
    )
}

/// The search's `entries`, as the picker keeps them (`r.ok ? (d.entries ??
/// []) : []`, then `.slice(0, 30)`). Rows that aren't objects are dropped,
/// a missing `relPath` reads as `""`.
pub fn fs_entries_of(body: &Value) -> Vec<FsEntry> {
    let Some(list) = body.get("entries").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter(|e| e.is_object())
        .take(PICKER_LIMIT)
        .map(|e| FsEntry {
            rel_path: e
                .get("relPath")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            dir: e.get("type").and_then(Value::as_str) == Some("dir"),
        })
        .collect()
}

/// Whether `/api/fs/list` reported `truncated: true` (AtMentionPicker.tsx:118, CC 2.1.331).
pub fn fs_truncated_of(body: &Value) -> bool {
    body.get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The agents answer: `d && Array.isArray(d.agents) ? d.agents : []`.
/// Rows without a string `name` are dropped; a non-string `description` /
/// `model` reads as absent.
pub fn agents_of(body: Option<&Value>) -> Vec<Agent> {
    let Some(list) = body.and_then(|d| d.get("agents")).and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|a| {
            let text = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_owned);
            Some(Agent {
                name: a.get("name")?.as_str()?.to_owned(),
                description: text("description"),
                model: text("model"),
            })
        })
        .collect()
}

/// The header's count (AtMentionPicker.tsx:193).
pub fn count_label(loading: bool, agent_mode: bool, n: usize) -> String {
    if loading {
        return LOADING.into();
    }
    let kind = if agent_mode { "agent" } else { "file" };
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {kind}{s}")
}

#[cfg(test)]
mod tests;
