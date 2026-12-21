//! `components/sessions/TranscriptViewer.tsx` as plain rows: what each
//! `HistoryMessage` shows (or hides), with each compaction folded into one
//! divider (`toRows`); and each text as the page's `<Markdown>` gets it
//! ([`prompt_prose`], [`reply_prose`], [`fold`]), prepared as claudius-chat
//! prepares the chat's (the viewer and the chat render one `Markdown`).

use std::sync::Arc;

use claudius_chat::tool_text::safe_pretty_json;
use claudius_chat::{math, prepass, rows::FOLD_BYTES, text as chat_text};
use claudius_client::shared::coerce_tool_input;
use claudius_core::js_string;
use serde_json::Value;

use super::search::{js_trim, js_trim_start, locale_number};

/// `COMPACT_SUMMARY_PREFIX` (`lib/shared/user-prompt.ts`).
pub const COMPACT_SUMMARY_PREFIX: &str =
    "This session is being continued from a previous conversation";

/// A content block (`Block`).
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text(String),
    Thinking(String),
    ToolUse {
        id: String,
        name: String,
        /// `safePrettyJson(coerceToolInput(input))`: `JSON.stringify(input,
        /// null, 2)` with JS numbers and key order, compact past 64 levels
        /// or 200 000 UTF-16 units; a non-object input as `{ input }`.
        input: String,
    },
    ToolResult {
        id: String,
        text: String,
        is_error: bool,
    },
}

/// `String(v ?? "")`: JS numbers (`1.0` is `1`, `1e21` `1e+21`), arrays
/// joined with `,`, objects `[object Object]` (empty where the TS throws).
fn js_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(other) => js_string::to_js_string(other).unwrap_or_default(),
    }
}

/// `blocks(content)`: a string is one text block; an array keeps the
/// blocks it knows.
pub fn blocks(content: Option<&Value>) -> Vec<Block> {
    match content {
        Some(Value::String(s)) => vec![Block::Text(s.clone())],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|c| {
                let kind = c.get("type").and_then(Value::as_str)?;
                match kind {
                    "text" => c
                        .get("text")
                        .and_then(Value::as_str)
                        .map(|t| Block::Text(t.to_owned())),
                    "thinking" => c
                        .get("thinking")
                        .and_then(Value::as_str)
                        .map(|t| Block::Thinking(t.to_owned())),
                    // `TranscriptViewer.tsx:231`.
                    "tool_use" => Some(Block::ToolUse {
                        id: js_str(c.get("id")),
                        name: js_str(c.get("name")),
                        input: safe_pretty_json(&coerce_tool_input(c.get("input"))),
                    }),
                    "tool_result" => {
                        let text = match c.get("content") {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Array(parts)) => parts
                                .iter()
                                .map(|p| p.get("text").and_then(Value::as_str).unwrap_or_default())
                                .collect(),
                            _ => String::new(),
                        };
                        Some(Block::ToolResult {
                            id: js_str(c.get("tool_use_id")),
                            text,
                            is_error: c.get("is_error").is_some_and(truthy),
                        })
                    }
                    _ => None,
                }
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// JS truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0. && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn content(m: &Value) -> Option<&Value> {
    m.get("message").and_then(|x| x.get("content"))
}

/// The text blocks joined (`plainText`).
pub fn plain_text(content: Option<&Value>) -> String {
    blocks(content)
        .into_iter()
        .filter_map(|b| match b {
            Block::Text(t) => Some(t),
            _ => None,
        })
        .collect()
}

fn kind(m: &Value) -> &str {
    m.get("type").and_then(Value::as_str).unwrap_or_default()
}

fn uuid(m: &Value) -> String {
    js_str(m.get("uuid"))
}

/// The SDK's compaction summary: flagged, or a user turn that opens with
/// the prefix.
pub fn is_compact_summary(m: &Value) -> bool {
    if kind(m) != "user" {
        return false;
    }
    if m.get("isCompactSummary") == Some(&Value::Bool(true)) {
        return true;
    }
    js_trim_start(&plain_text(content(m))).starts_with(COMPACT_SUMMARY_PREFIX)
}

/// The divider's stats (`formatCompactStats`): `167,000→42,000 tokens · 38s`.
pub fn compact_stats(b: &Value) -> Option<String> {
    let mut parts = Vec::new();
    if let (Some(pre), Some(post)) = (
        b.get("preTokens").and_then(Value::as_f64),
        b.get("postTokens").and_then(Value::as_f64),
    ) {
        parts.push(format!(
            "{}→{} tokens",
            locale_number(pre as i64),
            locale_number(post as i64)
        ));
    }
    if let Some(d) = b.get("durationMs").and_then(Value::as_f64)
        && d >= 1000.
    {
        parts.push(format!("{}s", (d / 1000. + 0.5).floor()));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// One row of the viewer.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A compaction: the boundary's stats, the summary behind "show
    /// summary".
    Compaction {
        uuid: String,
        stats: Option<String>,
        summary: Option<String>,
    },
    /// Another system row: `— api error —`.
    System { uuid: String, text: String },
    /// A user turn's text (with "↺ Rewind here").
    User { uuid: String, text: String },
    /// "Claude", then its text, thinking and tool calls.
    Assistant { uuid: String, blocks: Vec<Block> },
}

/// The divider's label.
pub const COMPACTION_LABEL: &str = "Compacted earlier conversation";

/// `/^\s*<task-notification[\s>]/`.
fn is_task_notification(text: &str) -> bool {
    let rest = text.trim_start_matches(super::search::is_js_space);
    rest.strip_prefix("<task-notification")
        .and_then(|r| r.chars().next())
        .is_some_and(|c| c == '>' || super::search::is_js_space(c))
}

/// The rows (`toRows`, then the viewer's per-row choices): a tool-result-only
/// user turn and an SDK `<task-notification>` are hidden; each compaction is
/// one divider holding the summary that follows its boundary.
pub fn rows(messages: &[Value]) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let mut pending: Option<usize> = None;
    for m in messages {
        let k = kind(m);
        if k == "system" && m.get("subtype").and_then(Value::as_str) == Some("compact_boundary") {
            out.push(Row::Compaction {
                uuid: uuid(m),
                stats: m.get("compactBoundary").and_then(compact_stats),
                summary: None,
            });
            pending = Some(out.len() - 1);
        } else if is_compact_summary(m) {
            let text = js_trim(&plain_text(content(m))).to_owned();
            match pending.and_then(|i| out.get_mut(i)) {
                Some(Row::Compaction { summary, .. }) => *summary = Some(text),
                _ => out.push(Row::Compaction {
                    uuid: uuid(m),
                    stats: None,
                    summary: Some(text),
                }),
            }
            pending = None;
        } else if k == "assistant" || k == "user" || k == "system" {
            if let Some(row) = message_row(m) {
                out.push(row);
            }
            if k != "system" {
                pending = None;
            }
        }
    }
    out
}

fn message_row(m: &Value) -> Option<Row> {
    let bs = blocks(content(m));
    match kind(m) {
        "system" => {
            let sub = m
                .get("subtype")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            Some(Row::System {
                uuid: uuid(m),
                text: format!(
                    "— {} —",
                    sub.map_or_else(|| "system".to_owned(), |s| s.replace('_', " "))
                ),
            })
        }
        "user" => {
            let text: String = bs
                .iter()
                .filter_map(|b| match b {
                    Block::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            let tool_results_only =
                !bs.is_empty() && bs.iter().all(|b| matches!(b, Block::ToolResult { .. }));
            if tool_results_only || is_task_notification(&text) {
                return None;
            }
            Some(Row::User {
                uuid: uuid(m),
                text,
            })
        }
        _ => Some(Row::Assistant {
            uuid: uuid(m),
            blocks: bs
                .into_iter()
                .filter(|b| !matches!(b, Block::ToolResult { .. }))
                .collect(),
        }),
    }
}

/// The "Raw" view: each message's JSON on its line
/// (`messages.map((m) => JSON.stringify(m)).join("\n")`, `[id]/page.tsx:324`),
/// with JS numbers and key order.
pub fn raw(messages: &[Value]) -> String {
    messages
        .iter()
        .map(js_string::stringify)
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- the texts, as `<Markdown>` gets them ------------------------------------

/// A `<Markdown>` block's text as the renderer parses it.
#[derive(Clone, Debug, PartialEq)]
pub struct Prose {
    /// The pre-passes' output; past the depth cap, the raw text.
    pub text: Arc<str>,
    /// `isMarkdownTooDeep` (`Markdown.tsx:512-519`): the raw text shows
    /// plain, with the note (`PlainMarkdownFallback`).
    pub too_deep: bool,
}

/// A prompt's text: `<Markdown breaks literalAsterisks allowExecute={false}>`
/// (`TranscriptViewer.tsx:173`, as `UserMessage.tsx:317`). The depth check
/// reads the raw text; then `keepLiteralAsterisks` and
/// `preserveLoneBackslashes` (`Markdown.tsx:521`), and `remark-breaks` with
/// math off (`$` escaped, soft breaks hard: claudius-chat's
/// `user_markdown`), as claudius-chat's `user_row` prepares a prompt.
pub fn prompt_prose(text: &str) -> Prose {
    if prepass::is_markdown_too_deep(text) {
        return Prose {
            text: text.into(),
            too_deep: true,
        };
    }
    let kept = prepass::preserve_lone_backslashes(&prepass::keep_literal_asterisks(text));
    Prose {
        text: chat_text::user_markdown(&kept).into(),
        too_deep: false,
    }
}

/// A reply's text block: `<Markdown math>` (`TranscriptViewer.tsx:203`, as
/// `AssistantMessage.tsx:146`): `preserveLoneBackslashes`, then the math
/// pass (`Markdown.tsx:515-523`), as claudius-chat's `assistant_row`.
pub fn reply_prose(text: &str) -> Prose {
    if prepass::is_markdown_too_deep(text) {
        return Prose {
            text: text.into(),
            too_deep: true,
        };
    }
    let (shown, _math) = math::prepare(&prepass::preserve_lone_backslashes(text));
    Prose {
        text: shown.into(),
        too_deep: false,
    }
}

/// What a block shows: claudius-chat's native fold (U00a: a row's markdown
/// is laid out in one frame, so a text past [`FOLD_BYTES`] waits behind
/// "Show more", as in the chat; the TS page shows it whole).
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    /// It fits.
    Whole,
    /// Opened with "Show more": the whole text and "Show less".
    Expanded,
    /// The head (a fence the cut left open closed again) and "Show more
    /// (N KB)".
    Folded { text: Arc<str>, hidden_bytes: usize },
}

/// [`Shown`] for `prose`, `expanded` once its "Show more" was clicked
/// (claudius-chat `rows.rs` `fold`).
pub fn fold(prose: &Prose, expanded: bool) -> Shown {
    let Some(cut) = chat_text::fold_cut(&prose.text, FOLD_BYTES) else {
        return Shown::Whole;
    };
    if expanded {
        return Shown::Expanded;
    }
    let head = if prose.too_deep {
        prose.text[..cut].to_owned()
    } else {
        chat_text::folded_markdown(&prose.text, cut)
    };
    Shown::Folded {
        text: head.into(),
        hidden_bytes: prose.text.len() - cut,
    }
}

/// The compaction divider's open summary (`SystemPill.tsx:383`, `:430-451`):
/// the engine's `<tools-used-before-summary>` names as chips, then the rest.
pub fn summary_parts(summary: &str) -> prepass::CompactSummaryParts {
    prepass::split_compact_summary_tools(summary)
}
