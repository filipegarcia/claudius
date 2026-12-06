//! `MoveSessionsPrompt` (components/workspaces/MoveSessionsPrompt.tsx) and
//! the Workspace page's use of it (app/[workspaceId]/workspace/page.tsx:
//! 186-224) as rules, for U25: when Save asks, the prompt's texts, and the
//! warning a partial move leaves. The view is
//! [`crate::view::move_sessions::move_sessions_prompt`].

use serde_json::Value;

/// `MoveSessionsPreview`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveSessionsPreview {
    /// Sessions under the current root; `None` when the preview failed.
    pub count: Option<u64>,
    /// Live sessions mid-turn: these block the move.
    pub busy: u64,
    /// Other workspaces on the same root.
    pub shared_with: Vec<String>,
    pub from: String,
    pub to: String,
}

/// `GET /api/workspaces/<id>/move-sessions`' body, read as
/// `Omit<MoveSessionsPreview, "from" | "to">` (`None`: not ok / failed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewCounts {
    pub count: Option<u64>,
    pub busy: u64,
    pub shared_with: Vec<String>,
}

impl PreviewCounts {
    pub fn from_json(v: &Value) -> PreviewCounts {
        PreviewCounts {
            count: v.get("count").and_then(Value::as_u64),
            busy: v.get("busy").and_then(Value::as_u64).unwrap_or(0),
            shared_with: v
                .get("sharedWith")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

/// Save on a changed root (page.tsx:189-201): the prompt to show, or
/// `None` when the old root has no sessions (save straight on).
pub fn prompt_for(
    preview: Option<PreviewCounts>,
    from: &str,
    to: &str,
) -> Option<MoveSessionsPreview> {
    if let Some(p) = &preview
        && p.count.is_some_and(|c| c == 0)
    {
        return None;
    }
    let p = preview.unwrap_or(PreviewCounts {
        count: None,
        busy: 0,
        shared_with: Vec::new(),
    });
    Some(MoveSessionsPreview {
        count: p.count,
        busy: p.busy,
        shared_with: p.shared_with,
        from: from.to_owned(),
        to: to.to_owned(),
    })
}

/// `POST /api/workspaces/<id>/move-sessions`' answer (page.tsx:211-224):
/// an error to show, or the warning a partial move leaves (`None`: clean).
pub fn move_result(ok: bool, status: u16, body: &Value) -> Result<Option<String>, String> {
    if !ok {
        return Err(match body.get("error").and_then(Value::as_str) {
            Some(e) => e.to_owned(),
            None => format!("Moving sessions failed (HTTP {status})."),
        });
    }
    let mut problems = Vec::new();
    if let Some(failed) = body.get("failed").and_then(Value::as_array)
        && !failed.is_empty()
    {
        let n = failed.len();
        let first = failed[0]
            .get("error")
            .map(|e| claudius_agent::js::to_string(Some(e)))
            .unwrap_or_else(|| "undefined".into());
        problems.push(format!(
            "{n} session{} couldn't be moved ({first})",
            if n == 1 { "" } else { "s" }
        ));
    }
    if let Some(d) = body
        .get("dataError")
        .filter(|d| claudius_agent::js::truthy(d))
    {
        problems.push(claudius_agent::js::to_string(Some(d)));
    }
    Ok((!problems.is_empty()).then(|| format!("Saved, but {}.", problems.join("; "))))
}

impl MoveSessionsPreview {
    /// `session` / `sessions`.
    pub fn noun(&self) -> &'static str {
        if self.count == Some(1) {
            "session"
        } else {
            "sessions"
        }
    }

    /// The lead paragraph's opening sentence, its count bold as
    /// `(before, bold, after)`; `bold` is empty when the count is unknown.
    pub fn lead(&self) -> (String, String, String) {
        match self.count {
            None => (
                "This workspace\u{2019}s sessions are stored under its current root.".into(),
                String::new(),
                String::new(),
            ),
            Some(n) => (
                "This workspace has ".into(),
                format!("{n} {}", self.noun()),
                " stored under its current root.".into(),
            ),
        }
    }

    /// The lead's second sentence.
    pub const LEAD_TAIL: &'static str =
        "If you don\u{2019}t move them, they won\u{2019}t appear here once the root changes.";

    /// The muted paragraph.
    pub const NOTE: &'static str = "Moving takes the transcripts and their Claudius data with them: titles, tasks, usage and open tabs. Files in your project folders aren\u{2019}t touched.";

    /// The busy warning, at `busy > 0`.
    pub fn busy_text(&self) -> Option<String> {
        if self.busy == 0 {
            return None;
        }
        let one = self.busy == 1;
        Some(format!(
            "{} chat{} still working in this workspace. Sessions can only move once {} stopped.",
            self.busy,
            if one { " is" } else { "s are" },
            if one {
                "it finishes or is"
            } else {
                "they finish or are"
            }
        ))
    }

    /// The shared-root warning.
    pub fn shared_text(&self) -> Option<String> {
        if self.shared_with.is_empty() {
            return None;
        }
        let one = self.shared_with.len() == 1;
        Some(format!(
            "{} {} the same root folder. {} sessions are stored there too and would move as well.",
            self.shared_with.join(", "),
            if one { "uses" } else { "use" },
            if one { "Its" } else { "Their" }
        ))
    }

    /// The confirm button.
    pub fn move_label(&self) -> String {
        match self.count {
            None => "Move sessions".into(),
            Some(n) => format!("Move {n} {}", self.noun()),
        }
    }
}
