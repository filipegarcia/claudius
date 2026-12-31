//! Modal transcript viewer (`components/sessions/TranscriptViewer.tsx`) as a
//! pure model (U10b2).
//!
//! Mirrors `TranscriptViewer.tsx`'s `toRows` compaction folding, tool-result
//! and `<task-notification>` suppression, collapsible thinking / tool_use
//! blocks, plus modal viewer controls: role filter, text filter, Pretty / Raw
//! toggle, Copy and Export.

use std::collections::HashSet;

use serde_json::Value;

use crate::js;

/// `COMPACT_SUMMARY_PREFIX` (`lib/shared/user-prompt.ts`).
pub const COMPACT_SUMMARY_PREFIX: &str =
    "This session is being continued from a previous conversation";

/// The compaction divider's label (`TranscriptViewer.tsx:85`).
pub const COMPACTION_LABEL: &str = "Compacted earlier conversation";

/// The overlay's header title and dimensions.
pub const TITLE: &str = "Transcript";
pub const WIDTH: f32 = 880.;
pub const MAX_HEIGHT_VH: f32 = 82.;
pub const FILTER_PLACEHOLDER: &str = "Filter transcript\u{2026}";

/// A content block inside a transcript message (`TranscriptViewer.tsx:17-21`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptBlock {
    Text(String),
    Thinking(String),
    ToolUse {
        id: String,
        name: String,
        /// `JSON.stringify(input, null, 2)`.
        input: String,
    },
    ToolResult {
        id: String,
        text: String,
        is_error: bool,
    },
}

/// One visible row in the transcript viewer (`TranscriptViewer.tsx:62`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptRow {
    Compaction {
        uuid: String,
        stats: Option<String>,
        summary: Option<String>,
    },
    System {
        uuid: String,
        text: String,
    },
    User {
        uuid: String,
        text: String,
    },
    Assistant {
        uuid: String,
        blocks: Vec<TranscriptBlock>,
    },
}

impl TranscriptRow {
    pub fn uuid(&self) -> &str {
        match self {
            TranscriptRow::Compaction { uuid, .. }
            | TranscriptRow::System { uuid, .. }
            | TranscriptRow::User { uuid, .. }
            | TranscriptRow::Assistant { uuid, .. } => uuid,
        }
    }

    pub fn role_matches(&self, filter: RoleFilter) -> bool {
        match filter {
            RoleFilter::All => true,
            RoleFilter::User => matches!(self, TranscriptRow::User { .. }),
            RoleFilter::Assistant => matches!(self, TranscriptRow::Assistant { .. }),
            RoleFilter::System => {
                matches!(
                    self,
                    TranscriptRow::System { .. } | TranscriptRow::Compaction { .. }
                )
            }
        }
    }

    /// Plain text searchable by the viewer's filter box.
    pub fn searchable_text(&self) -> String {
        match self {
            TranscriptRow::Compaction { stats, summary, .. } => {
                let mut s = COMPACTION_LABEL.to_owned();
                if let Some(st) = stats {
                    s.push(' ');
                    s.push_str(st);
                }
                if let Some(sum) = summary {
                    s.push('\n');
                    s.push_str(sum);
                }
                s
            }
            TranscriptRow::System { text, .. } | TranscriptRow::User { text, .. } => text.clone(),
            TranscriptRow::Assistant { blocks, .. } => blocks
                .iter()
                .filter_map(|b| match b {
                    TranscriptBlock::Text(t) | TranscriptBlock::Thinking(t) => Some(t.as_str()),
                    TranscriptBlock::ToolUse { name, input, .. } => {
                        Some(if input.is_empty() {
                            name.as_str()
                        } else {
                            // Include tool name + input below.
                            ""
                        })
                    }
                    TranscriptBlock::ToolResult { .. } => None,
                })
                .chain(blocks.iter().filter_map(|b| match b {
                    TranscriptBlock::ToolUse { name, .. } => Some(name.as_str()),
                    _ => None,
                }))
                .chain(blocks.iter().filter_map(|b| match b {
                    TranscriptBlock::ToolUse { input, .. } => Some(input.as_str()),
                    _ => None,
                }))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

/// Role filter chips in the transcript viewer toolbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoleFilter {
    #[default]
    All,
    User,
    Assistant,
    System,
}

impl RoleFilter {
    pub const ALL: [RoleFilter; 4] = [
        RoleFilter::All,
        RoleFilter::User,
        RoleFilter::Assistant,
        RoleFilter::System,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RoleFilter::All => "All",
            RoleFilter::User => "User",
            RoleFilter::Assistant => "Claude",
            RoleFilter::System => "System",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            RoleFilter::All => "all",
            RoleFilter::User => "user",
            RoleFilter::Assistant => "assistant",
            RoleFilter::System => "system",
        }
    }
}

fn js_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0. && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `blocks(content)` (`TranscriptViewer.tsx:23-47`).
pub fn blocks_from_json(content: Option<&Value>) -> Vec<TranscriptBlock> {
    match content {
        Some(Value::String(s)) => vec![TranscriptBlock::Text(s.clone())],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|c| {
                let kind = c.get("type").and_then(Value::as_str)?;
                match kind {
                    "text" => c
                        .get("text")
                        .and_then(Value::as_str)
                        .map(|t| TranscriptBlock::Text(t.to_owned())),
                    "thinking" => c
                        .get("thinking")
                        .and_then(Value::as_str)
                        .map(|t| TranscriptBlock::Thinking(t.to_owned())),
                    "tool_use" => {
                        let input = match c.get("input") {
                            None | Some(Value::Null) => Value::Object(Default::default()),
                            Some(v) => v.clone(),
                        };
                        Some(TranscriptBlock::ToolUse {
                            id: js_string(c.get("id")),
                            name: js_string(c.get("name")),
                            input: serde_json::to_string_pretty(&input).unwrap_or_default(),
                        })
                    }
                    "tool_result" => {
                        let text = match c.get("content") {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Array(parts)) => parts
                                .iter()
                                .map(|p| p.get("text").and_then(Value::as_str).unwrap_or_default())
                                .collect(),
                            _ => String::new(),
                        };
                        Some(TranscriptBlock::ToolResult {
                            id: js_string(c.get("tool_use_id")),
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

fn plain_text(content: Option<&Value>) -> String {
    blocks_from_json(content)
        .into_iter()
        .filter_map(|b| match b {
            TranscriptBlock::Text(t) => Some(t),
            _ => None,
        })
        .collect()
}

fn is_compact_summary(m: &Value) -> bool {
    if m.get("type").and_then(Value::as_str) != Some("user") {
        return false;
    }
    if m.get("isCompactSummary") == Some(&Value::Bool(true)) {
        return true;
    }
    let content = m.get("message").and_then(|x| x.get("content"));
    plain_text(content)
        .trim_start()
        .starts_with(COMPACT_SUMMARY_PREFIX)
}

fn is_task_notification(text: &str) -> bool {
    let rest = text.trim_start();
    rest.strip_prefix("<task-notification")
        .and_then(|r| r.chars().next())
        .is_some_and(|c| c == '>' || c.is_whitespace())
}

fn format_commas(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        out.insert(0, '-');
    }
    out
}

fn compact_stats(b: &Value) -> Option<String> {
    let mut parts = Vec::new();
    if let (Some(pre), Some(post)) = (
        b.get("preTokens").and_then(Value::as_f64),
        b.get("postTokens").and_then(Value::as_f64),
    ) {
        parts.push(format!(
            "{}\u{2192}{} tokens",
            format_commas(pre as i64),
            format_commas(post as i64)
        ));
    }
    if let Some(d) = b.get("durationMs").and_then(Value::as_f64)
        && d >= 1000.
    {
        parts.push(format!("{}s", (d / 1000. + 0.5).floor()));
    }
    (!parts.is_empty()).then(|| parts.join(" \u{00b7} "))
}

/// Converts raw `HistoryMessage` JSON values into viewer rows
/// (`TranscriptViewer.tsx:71-153`).
pub fn rows_from_json(messages: &[Value]) -> Vec<TranscriptRow> {
    let mut out: Vec<TranscriptRow> = Vec::new();
    let mut pending: Option<usize> = None;
    for m in messages {
        let kind = m.get("type").and_then(Value::as_str).unwrap_or_default();
        let uuid = js_string(m.get("uuid"));
        let content = m.get("message").and_then(|x| x.get("content"));
        if kind == "system" && m.get("subtype").and_then(Value::as_str) == Some("compact_boundary")
        {
            out.push(TranscriptRow::Compaction {
                uuid,
                stats: m.get("compactBoundary").and_then(compact_stats),
                summary: None,
            });
            pending = Some(out.len() - 1);
        } else if is_compact_summary(m) {
            let text = js::trim(&plain_text(content)).to_owned();
            match pending.and_then(|i| out.get_mut(i)) {
                Some(TranscriptRow::Compaction { summary, .. }) => *summary = Some(text),
                _ => out.push(TranscriptRow::Compaction {
                    uuid,
                    stats: None,
                    summary: Some(text),
                }),
            }
            pending = None;
        } else if kind == "system" {
            let sub = m
                .get("subtype")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            out.push(TranscriptRow::System {
                uuid,
                text: format!(
                    "\u{2014} {} \u{2014}",
                    sub.map_or_else(|| "system".to_owned(), |s| s.replace('_', " "))
                ),
            });
        } else if kind == "user" {
            let bs = blocks_from_json(content);
            let text: String = bs
                .iter()
                .filter_map(|b| match b {
                    TranscriptBlock::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            let tool_results_only = !bs.is_empty()
                && bs
                    .iter()
                    .all(|b| matches!(b, TranscriptBlock::ToolResult { .. }));
            if !tool_results_only && !is_task_notification(&text) {
                out.push(TranscriptRow::User {
                    uuid,
                    text: claudius_core::user_prompt::strip_pasted_content_tags(&text),
                });
            }
            pending = None;
        } else if kind == "assistant" {
            let bs = blocks_from_json(content)
                .into_iter()
                .filter(|b| !matches!(b, TranscriptBlock::ToolResult { .. }))
                .collect();
            out.push(TranscriptRow::Assistant { uuid, blocks: bs });
            pending = None;
        }
    }
    out
}

/// Pure state of the modal transcript viewer overlay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptViewerModel {
    session_id: Option<String>,
    title: String,
    rows: Vec<TranscriptRow>,
    raw_json: String,
    role_filter: RoleFilter,
    query: String,
    show_raw: bool,
    expanded: HashSet<String>,
    copied: bool,
}

impl TranscriptViewerModel {
    pub fn from_json_messages(
        session_id: Option<String>,
        title: impl Into<String>,
        messages: &[Value],
    ) -> Self {
        let rows = rows_from_json(messages);
        let raw_json = messages
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        Self::from_rows(session_id, title, rows, raw_json)
    }

    pub fn from_rows(
        session_id: Option<String>,
        title: impl Into<String>,
        rows: Vec<TranscriptRow>,
        raw_json: String,
    ) -> Self {
        Self {
            session_id,
            title: title.into(),
            rows,
            raw_json,
            role_filter: RoleFilter::All,
            query: String::new(),
            show_raw: false,
            expanded: HashSet::new(),
            copied: false,
        }
    }

    // ---- reads ------------------------------------------------------------

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn rows(&self) -> &[TranscriptRow] {
        &self.rows
    }

    pub fn raw_json(&self) -> &str {
        &self.raw_json
    }

    pub fn role_filter(&self) -> RoleFilter {
        self.role_filter
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn show_raw(&self) -> bool {
        self.show_raw
    }

    pub fn copied(&self) -> bool {
        self.copied
    }

    pub fn is_expanded(&self, key: &str) -> bool {
        self.expanded.contains(key)
    }

    /// Subtitle for the overlay header.
    pub fn subtitle(&self) -> String {
        let count = format!(
            "{} message{}",
            self.rows.len(),
            if self.rows.len() == 1 { "" } else { "s" }
        );
        if self.title.is_empty() {
            count
        } else {
            format!("{} \u{00b7} {count}", self.title)
        }
    }

    /// Rows matching the current [`RoleFilter`] and case-insensitive `query`.
    pub fn filtered_rows(&self) -> Vec<(usize, &TranscriptRow)> {
        let q = js::lower(js::trim(&self.query));
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.role_matches(self.role_filter))
            .filter(|(_, r)| q.is_empty() || js::lower(&r.searchable_text()).contains(&q))
            .collect()
    }

    /// Formats the currently filtered transcript as readable plain text /
    /// markdown for clipboard copy.
    pub fn plain_text_export(&self) -> String {
        if self.show_raw {
            return self.raw_json.clone();
        }
        self.filtered_rows()
            .into_iter()
            .map(|(_, row)| match row {
                TranscriptRow::Compaction { stats, summary, .. } => {
                    let mut out = match stats {
                        Some(st) => format!("--- {COMPACTION_LABEL} ({st}) ---"),
                        None => format!("--- {COMPACTION_LABEL} ---"),
                    };
                    if let Some(sum) = summary {
                        out.push('\n');
                        out.push_str(sum);
                    }
                    out
                }
                TranscriptRow::System { text, .. } => text.clone(),
                TranscriptRow::User { text, .. } => format!("User:\n{text}"),
                TranscriptRow::Assistant { blocks, .. } => {
                    let body = blocks
                        .iter()
                        .filter_map(|b| match b {
                            TranscriptBlock::Text(t) => Some(t.clone()),
                            TranscriptBlock::Thinking(t) => Some(format!("[Thinking]\n{t}")),
                            TranscriptBlock::ToolUse { name, input, .. } => {
                                Some(format!("[Tool: {name}]\n{input}"))
                            }
                            TranscriptBlock::ToolResult { .. } => None,
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    format!("Claude:\n{body}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Suggested filename for Export.
    pub fn export_filename(&self) -> String {
        match self.session_id.as_deref() {
            Some(id) if !id.is_empty() => {
                let short: String = id.chars().take(8).collect();
                format!("transcript-{short}.jsonl")
            }
            _ => "transcript.jsonl".into(),
        }
    }

    // ---- mutations --------------------------------------------------------

    pub fn set_role_filter(&mut self, filter: RoleFilter) {
        self.role_filter = filter;
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    pub fn toggle_raw(&mut self) {
        self.show_raw = !self.show_raw;
    }

    pub fn set_show_raw(&mut self, raw: bool) {
        self.show_raw = raw;
    }

    pub fn toggle_expanded(&mut self, key: &str) -> bool {
        if self.expanded.contains(key) {
            self.expanded.remove(key);
            false
        } else {
            self.expanded.insert(key.to_owned());
            true
        }
    }

    pub fn set_copied(&mut self, copied: bool) {
        self.copied = copied;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fixture_messages() -> Vec<Value> {
        vec![
            json!({
                "type": "user",
                "uuid": "u1",
                "message": { "content": "Explain ownership in Rust" }
            }),
            json!({
                "type": "assistant",
                "uuid": "a1",
                "message": {
                    "content": [
                        { "type": "thinking", "thinking": "Recall borrow checker rules." },
                        { "type": "text", "text": "Ownership ensures memory safety without GC." },
                        { "type": "tool_use", "id": "t1", "name": "Read", "input": { "path": "src/main.rs" } }
                    ]
                }
            }),
            // Tool-result-only user turn: suppressed.
            json!({
                "type": "user",
                "uuid": "u_tr",
                "message": {
                    "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "fn main() {}" }]
                }
            }),
            // Synthetic task notification: suppressed.
            json!({
                "type": "user",
                "uuid": "u_tn",
                "message": { "content": "<task-notification>done</task-notification>" }
            }),
            // Compaction boundary + summary folded into one row.
            json!({
                "type": "system",
                "subtype": "compact_boundary",
                "uuid": "c1",
                "compactBoundary": { "preTokens": 120000, "postTokens": 30000, "durationMs": 4200 }
            }),
            json!({
                "type": "user",
                "uuid": "c1_sum",
                "isCompactSummary": true,
                "message": { "content": "This session is being continued from a previous conversation. Summary here." }
            }),
            json!({
                "type": "system",
                "subtype": "api_error",
                "uuid": "s1"
            }),
        ]
    }

    #[test]
    fn parses_fixture_messages_and_folds_compaction() {
        let model = TranscriptViewerModel::from_json_messages(
            Some("abcdef123456".into()),
            "Rust chat",
            &fixture_messages(),
        );
        assert_eq!(model.rows().len(), 4);
        assert!(matches!(&model.rows()[0], TranscriptRow::User { uuid, .. } if uuid == "u1"));
        assert!(
            matches!(&model.rows()[1], TranscriptRow::Assistant { uuid, blocks } if uuid == "a1" && blocks.len() == 3)
        );
        assert!(matches!(
            &model.rows()[2],
            TranscriptRow::Compaction {
                uuid,
                stats: Some(st),
                summary: Some(sum),
            } if uuid == "c1" && st == "120,000\u{2192}30,000 tokens \u{00b7} 4s" && sum.contains("Summary here.")
        ));
        assert!(matches!(
            &model.rows()[3],
            TranscriptRow::System { uuid, text } if uuid == "s1" && text == "\u{2014} api error \u{2014}"
        ));
        assert_eq!(model.export_filename(), "transcript-abcdef12.jsonl");
    }

    #[test]
    fn filters_by_role_and_query() {
        let mut model =
            TranscriptViewerModel::from_json_messages(None, "Demo", &fixture_messages());
        assert_eq!(model.filtered_rows().len(), 4);

        model.set_role_filter(RoleFilter::User);
        assert_eq!(model.filtered_rows().len(), 1);
        assert_eq!(model.filtered_rows()[0].1.uuid(), "u1");

        model.set_role_filter(RoleFilter::Assistant);
        assert_eq!(model.filtered_rows().len(), 1);
        assert_eq!(model.filtered_rows()[0].1.uuid(), "a1");

        model.set_role_filter(RoleFilter::System);
        assert_eq!(model.filtered_rows().len(), 2);

        model.set_role_filter(RoleFilter::All);
        model.set_query("borrow checker");
        assert_eq!(model.filtered_rows().len(), 1);
        assert_eq!(model.filtered_rows()[0].1.uuid(), "a1");

        model.set_query("no-such-phrase");
        assert_eq!(model.filtered_rows().len(), 0);
    }

    #[test]
    fn toggle_raw_and_expand_and_export() {
        let mut model =
            TranscriptViewerModel::from_json_messages(None, "Demo", &fixture_messages());
        assert!(!model.is_expanded("a1:thinking:0"));
        assert!(model.toggle_expanded("a1:thinking:0"));
        assert!(model.is_expanded("a1:thinking:0"));
        assert!(!model.toggle_expanded("a1:thinking:0"));

        let text = model.plain_text_export();
        assert!(text.contains("User:\nExplain ownership in Rust"));
        assert!(text.contains("Claude:\n[Thinking]"));

        model.toggle_raw();
        assert!(model.show_raw());
        assert!(model.plain_text_export().contains("\"uuid\":\"u1\""));
    }
}
