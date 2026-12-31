//! `components/panels/BashViewer.tsx`'s rules (U28a): a background shell's
//! output viewer, which a shell row's command opens from the rail
//! (`onOpenBash`). [`crate::bash_viewer_view::BashViewerView`] draws it.
//!
//! - The shell it shows is the chat's live copy, else the one the row
//!   handed over (ChatSurface.tsx:947, [`live_bash`]).
//! - Its output is every text the agent already pulled: the launching
//!   Bash call's result, then each `BashOutput` call's for the same
//!   `bash_id`, in transcript order ([`collect_bash_output`]).
//! - The header: the command (cut at 64), its status chip, the elapsed
//!   time (a one-second clock), the SDK-side id ([`BashViewerModel`]).

use std::sync::Arc;

use claudius_client::state::ChatState;
use claudius_client::types::{BackgroundBash, DisplayBlock, DisplayMessage, Role};
use claudius_core::hook_ask::strip_ansi;
use claudius_core::js_string::{from_units, units};
use serde_json::Value;

use crate::format::fmt_elapsed_sec;

/// `<Overlay width={720}>`.
pub const WIDTH: f32 = 720.;

/// The note over the output (BashViewer.tsx:113-116).
pub const NOTE: &str = "Output is captured from the agent's most recent BashOutput poll. Ask Claude to re-check the shell to see fresh lines.";

/// `out || "(no output captured yet)"` (BashViewer.tsx:122).
pub const EMPTY: &str = "(no output captured yet)";

/// The copy button before and after a copy (BashViewer.tsx:130).
pub const COPY: &str = "Copy output";
pub const COPIED: &str = "Copied!";

pub const CLOSE: &str = "Close";

/// The title's cut (BashViewer.tsx:93), in UTF-16 units.
pub const TITLE_MAX: usize = 64;

/// The auto-scroll's "near the bottom" distance, px (BashViewer.tsx:71).
pub const NEAR_BOTTOM_PX: f32 = 60.;

/// `liveOpenBash` (ChatSurface.tsx:947):
/// `session.backgroundBashes[openBash.toolUseId] ?? openBash`.
pub fn live_bash(open: &BackgroundBash, state: &ChatState) -> BackgroundBash {
    state
        .background_bashes
        .get(&open.tool_use_id)
        .unwrap_or(open)
        .clone()
}

/// `collectBashOutput` (BashViewer.tsx:26-47): the results of the
/// launching Bash call (by tool-use id) and of every `BashOutput` call
/// whose `bash_id` input is the shell's (once it has one), top-level
/// assistant messages only, joined by newlines. A call without a result
/// adds nothing.
pub fn collect_bash_output(bash: &BackgroundBash, messages: &[Arc<DisplayMessage>]) -> String {
    let mut lines: Vec<String> = Vec::new();
    // `bash.bashId && …`: an empty id matches nothing.
    let bash_id = bash.bash_id.as_deref().filter(|s| !s.is_empty());
    for m in messages {
        if m.role != Role::Assistant {
            continue;
        }
        for b in &m.blocks {
            let DisplayBlock::ToolUse {
                id,
                name,
                input,
                result: Some(result),
                ..
            } = b
            else {
                continue;
            };
            if *id == bash.tool_use_id {
                lines.push(strip_ansi(&result.content));
                continue;
            }
            if name == "BashOutput" {
                // `inputBashId === bash.bashId`: a string, strictly equal.
                let input_id = input.get("bash_id").and_then(Value::as_str);
                if bash_id.is_some() && input_id == bash_id {
                    lines.push(strip_ansi(&result.content));
                }
            }
        }
    }
    lines.join("\n")
}

/// The title: the command, cut at 64 UTF-16 units with an ellipsis past
/// that (`command.slice(0, 64) + "…"`).
pub fn title(command: &str) -> String {
    let u = units(command);
    if u.len() > TITLE_MAX {
        format!("{}\u{2026}", from_units(&u[..TITLE_MAX]))
    } else {
        command.to_owned()
    }
}

/// `bash.killed ? "killed" : "running"`.
pub fn status(bash: &BackgroundBash) -> &'static str {
    if bash.killed == Some(true) {
        "killed"
    } else {
        "running"
    }
}

/// `fmtElapsedSec((now - bash.startedAt) / 1000)` (not clamped: a start
/// ahead of the clock reads negative, as the TS's).
pub fn elapsed(bash: &BackgroundBash, now_ms: f64) -> String {
    fmt_elapsed_sec((now_ms - bash.started_at) / 1000.)
}

/// `bash.bashId && "id {bashId}"`: shown once the launch ack named it.
pub fn id_label(bash: &BackgroundBash) -> Option<String> {
    bash.bash_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|id| format!("id {id}"))
}

/// What the `<pre>` shows.
pub fn shown_output(out: &str) -> &str {
    if out.is_empty() { EMPTY } else { out }
}

/// The copy button's label after `ticks` copies (it never resets).
pub fn copy_label(ticks: u32) -> &'static str {
    if ticks > 0 { COPIED } else { COPY }
}

/// `onScroll` (BashViewer.tsx:68-72): whether the reader is near the
/// bottom, so new output scrolls into view
/// (`scrollHeight - scrollTop - clientHeight < 60`).
pub fn near_bottom(scroll_height: f32, scroll_top: f32, client_height: f32) -> bool {
    scroll_height - scroll_top - client_height < NEAR_BOTTOM_PX
}

/// The viewer as it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct BashViewerModel {
    pub tool_use_id: String,
    /// The command, cut ([`title`]).
    pub title: String,
    pub killed: bool,
    /// `killed` / `running`.
    pub status: &'static str,
    pub elapsed: String,
    pub id: Option<String>,
    /// The output (empty: none captured yet, [`shown_output`]).
    pub out: String,
}

impl BashViewerModel {
    /// The viewer over `bash` (the live one, [`live_bash`]), the top-level
    /// transcript, at `now_ms`.
    pub fn new(bash: &BackgroundBash, messages: &[Arc<DisplayMessage>], now_ms: f64) -> Self {
        BashViewerModel {
            tool_use_id: bash.tool_use_id.clone(),
            title: title(&bash.command),
            killed: bash.killed == Some(true),
            status: status(bash),
            elapsed: elapsed(bash, now_ms),
            id: id_label(bash),
            out: collect_bash_output(bash, messages),
        }
    }

    /// The `<pre>`'s text.
    pub fn shown(&self) -> &str {
        shown_output(&self.out)
    }
}
