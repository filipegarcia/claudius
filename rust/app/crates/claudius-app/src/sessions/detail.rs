//! One session's page (`app/[workspaceId]/sessions/[id]/page.tsx`) without
//! GPUI: its metadata and transcript (`info` + `transcript`, as one
//! `Promise.all`), the header's title and rename box, and its actions
//! (resume, fork, rewind, copy conversation, export, raw, delete) with their
//! errors.

use std::borrow::Cow;
use std::sync::Arc;

use serde_json::Value;

use super::data::{
    Reply, SessionsRequest, StoredSession, TranscriptPage, action_result, fork_result,
};
use super::list::resume_href;
use super::search::{self, js_trim};
use super::transcript::{self, Row};
use crate::route::encode_uri_component;

/// How long "Copied" / "Couldn't copy" shows before resetting to "Copy"
/// (`app/[workspaceId]/sessions/[id]/page.tsx`: house-style 1500 ms timer).
pub const COPY_RESET_MS: u64 = 1500;

/// Default tooltip for the "Copy" button.
pub const COPY_TOOLTIP: &str =
    "Copy the whole conversation as plain text (the same text Export downloads)";

/// Fallback failure explanation when no specific error message is available.
pub const COPY_FAILED_FALLBACK: &str = "Couldn't copy — the conversation couldn't be copied to the clipboard. Use Export to download it instead.";

/// "Copy conversation" button state (`app/[workspaceId]/sessions/[id]/page.tsx`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyState {
    #[default]
    Idle,
    Copying,
    Copied,
    Failed,
}

impl CopyState {
    /// Button label shown on screen and announced via `aria-live="polite"`.
    pub fn label(self) -> &'static str {
        match self {
            CopyState::Idle => "Copy",
            CopyState::Copying => "Copying…",
            CopyState::Copied => "Copied",
            CopyState::Failed => "Couldn't copy",
        }
    }
}

fn format_copy_failure(why: &str) -> String {
    let trimmed = why.trim();
    if trimmed.is_empty() {
        COPY_FAILED_FALLBACK.to_owned()
    } else {
        format!("Couldn't copy — {trimmed}. Use Export to download it instead.")
    }
}

/// What an answer is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailCall {
    Info {
        seq: u64,
    },
    Transcript {
        seq: u64,
    },
    Rename,
    Fork,
    /// "Rewind here" at this message.
    Rewind {
        uuid: String,
    },
    Delete,
    Export,
    /// "Copy": fetches the same plain-text export to write to the clipboard.
    Copy,
}

/// Work for the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailEffect {
    Send(DetailCall, SessionsRequest),
    /// Follow this link, through the redirects.
    Open(String),
    /// The export's text: save it as this file.
    Save {
        filename: String,
        text: String,
    },
    /// The export's text: write it to the clipboard, then report via
    /// [`SessionDetail::copied`].
    Copy(String),
    /// Reset [`CopyState::Copied`] / [`CopyState::Failed`] back to
    /// [`CopyState::Idle`] after [`COPY_RESET_MS`].
    ScheduleCopyReset,
}

#[derive(Clone, Debug)]
pub struct SessionDetail {
    id: String,
    dir: Option<String>,
    info: Option<StoredSession>,
    messages: Vec<Value>,
    /// [`raw`](Self::raw) of them, once asked for.
    raw: std::cell::OnceCell<gpui_kit::SharedString>,
    /// The transcript's rows, built once per load (the page draws them
    /// every frame).
    rows: Arc<[Row]>,
    /// Bumped each time the messages are replaced.
    revision: u64,
    history_error: Option<String>,
    loading: bool,
    error: Option<String>,
    renaming: bool,
    title_draft: String,
    /// The open rename box holds what the user typed.
    title_typed: bool,
    rewinding: Option<String>,
    show_raw: bool,
    confirm_delete: bool,
    notice: Option<String>,
    copy_state: CopyState,
    copy_error: Option<String>,
    seq: u64,
    info_reply: Option<Result<Reply, String>>,
    transcript_reply: Option<Result<TranscriptRead, String>>,
}

/// The transcript's answer, read: the page and its rows, or what the page
/// shows instead once the metadata is there.
pub type TranscriptRead = Result<TranscriptRows, String>;

/// A transcript page and its rows.
pub type TranscriptRows = (TranscriptPage, Arc<[Row]>);

/// Reads the transcript's answer. A long chat's takes seconds: not on the
/// main thread (GF915).
pub fn read_transcript(tx: &Reply) -> TranscriptRead {
    READS.with(|n| n.set(n.get() + 1));
    if !tx.ok() {
        return Err(format!("transcript: {}", tx.status));
    }
    let page = TranscriptPage::from_json(&tx.parse()?);
    let rows = transcript::rows(&page.messages).into();
    Ok((page, rows))
}

thread_local! {
    static READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many transcripts this thread has read (tests).
#[doc(hidden)]
pub fn transcripts_read_here() -> u64 {
    READS.with(std::cell::Cell::get)
}

impl SessionDetail {
    /// `/sessions/<id>?dir=<dir>`, before its first load.
    pub fn new(id: &str, dir: Option<&str>) -> SessionDetail {
        SessionDetail {
            id: id.to_owned(),
            dir: dir.filter(|d| !d.is_empty()).map(str::to_owned),
            info: None,
            messages: Vec::new(),
            raw: Default::default(),
            rows: Arc::new([]),
            revision: 0,
            history_error: None,
            loading: true,
            error: None,
            renaming: false,
            title_draft: String::new(),
            title_typed: false,
            rewinding: None,
            show_raw: false,
            confirm_delete: false,
            notice: None,
            copy_state: CopyState::Idle,
            copy_error: None,
            seq: 0,
            info_reply: None,
            transcript_reply: None,
        }
    }

    // ---- reads ------------------------------------------------------------

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn dir(&self) -> Option<&str> {
        self.dir.as_deref()
    }

    pub fn info(&self) -> Option<&StoredSession> {
        self.info.as_ref()
    }

    pub fn messages(&self) -> &[Value] {
        &self.messages
    }

    pub fn history_error(&self) -> Option<&str> {
        self.history_error.as_deref()
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn copy_state(&self) -> CopyState {
        self.copy_state
    }

    /// Explanation of the last failed copy, while in [`CopyState::Failed`].
    pub fn copy_error(&self) -> Option<&str> {
        self.copy_error.as_deref()
    }

    /// Tooltip for the "Copy" button: describes what it copies, or explains why
    /// the last attempt failed.
    pub fn copy_tooltip(&self) -> Cow<'_, str> {
        if self.copy_state == CopyState::Failed {
            Cow::Borrowed(self.copy_error.as_deref().unwrap_or(COPY_FAILED_FALLBACK))
        } else {
            Cow::Borrowed(COPY_TOOLTIP)
        }
    }

    pub fn renaming(&self) -> bool {
        self.renaming
    }

    pub fn title_draft(&self) -> &str {
        &self.title_draft
    }

    pub fn rewinding(&self) -> Option<&str> {
        self.rewinding.as_deref()
    }

    pub fn show_raw(&self) -> bool {
        self.show_raw
    }

    /// The delete confirm is up.
    pub fn confirming_delete(&self) -> bool {
        self.confirm_delete
    }

    /// The question it asks.
    pub const DELETE_QUESTION: &'static str = "Delete this session permanently?";

    /// The header's title: Claudius's, the SDK's, the creation time, or
    /// `(untitled)`.
    pub fn title(&self, now_year: i32) -> String {
        self.info
            .as_ref()
            .map_or_else(|| "(untitled)".into(), |i| i.display_title(now_year))
    }

    /// The meta line under the header: the cwd, `branch: …`, `created …`,
    /// `updated …`, `N messages`. `stamp` writes a time
    /// (`toLocaleString()`).
    pub fn meta_with(&self, stamp: &dyn Fn(f64) -> String) -> Vec<String> {
        let Some(info) = &self.info else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(cwd) = info.cwd() {
            out.push(cwd.to_owned());
        }
        if let Some(b) = info.git_branch.as_deref().filter(|b| !b.is_empty()) {
            out.push(format!("branch: {b}"));
        }
        if let Some(c) = info.created_at.filter(|c| *c != 0. && !c.is_nan()) {
            out.push(format!("created {}", stamp(c)));
        }
        out.push(format!("updated {}", stamp(info.last_modified)));
        out.push(format!("{} messages", self.messages.len()));
        out
    }

    /// [`SessionDetail::meta_with`] in local time.
    pub fn meta(&self) -> Vec<String> {
        self.meta_with(&|ms| search::locale_string(&chrono::Local, ms))
    }

    /// The transcript's rows.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// [`SessionDetail::rows`], shared.
    pub fn shared_rows(&self) -> Arc<[Row]> {
        self.rows.clone()
    }

    /// Changes each time the messages (so the rows) are replaced.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The "Raw" text.
    pub fn raw(&self) -> gpui_kit::SharedString {
        self.raw
            .get_or_init(|| transcript::raw(&self.messages).into())
            .clone()
    }

    // ---- loading ----------------------------------------------------------

    /// Reads the metadata and the transcript (on arrival, after a rename,
    /// or when the source says the session changed).
    pub fn load(&mut self) -> Vec<DetailEffect> {
        self.loading = true;
        self.seq += 1;
        self.info_reply = None;
        self.transcript_reply = None;
        vec![
            DetailEffect::Send(
                DetailCall::Info { seq: self.seq },
                SessionsRequest::Info {
                    id: self.id.clone(),
                    dir: self.dir.clone(),
                },
            ),
            DetailEffect::Send(
                DetailCall::Transcript { seq: self.seq },
                SessionsRequest::Transcript {
                    id: self.id.clone(),
                    dir: self.dir.clone(),
                },
            ),
        ]
    }

    /// Both answers in (or either failed outright): `info: <status>` /
    /// `transcript: <status>` for an error answer; else the page fills, the
    /// rename box pre-filled from a trusted title only.
    fn loaded(&mut self) {
        let both = self.info_reply.is_some() && self.transcript_reply.is_some();
        let failed = matches!(self.info_reply, Some(Err(_)))
            || matches!(self.transcript_reply, Some(Err(_)));
        if !both && !failed {
            return;
        }
        let result = match (self.info_reply.take(), self.transcript_reply.take()) {
            (Some(Err(e)), _) | (_, Some(Err(e))) => Err(e),
            (Some(Ok(info)), Some(Ok(tx))) => Self::read(&info, tx),
            _ => return,
        };
        match result {
            Ok((meta, (tx, rows))) => {
                // Not over what is being typed; the TS replaces that (GF668).
                if !(self.renaming && self.title_typed) {
                    self.title_draft = meta.title_draft();
                }
                self.info = Some(meta);
                self.messages = tx.messages;
                self.raw = Default::default();
                self.rows = rows;
                self.revision += 1;
                self.history_error = tx.history_error;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
    }

    fn read(info: &Reply, tx: TranscriptRead) -> Result<(StoredSession, TranscriptRows), String> {
        if !info.ok() {
            return Err(format!("info: {}", info.status));
        }
        // A refused transcript goes before metadata that doesn't parse, a
        // transcript that doesn't parse after it.
        let refused = |e: &String| e.starts_with("transcript: ");
        if let Err(e) = &tx
            && refused(e)
        {
            return Err(e.clone());
        }
        let meta: StoredSession =
            serde_json::from_value(info.parse()?).map_err(|e| e.to_string())?;
        Ok((meta, tx?))
    }

    /// [`Self::replied`] for the transcript, read elsewhere
    /// ([`read_transcript`]).
    pub fn transcript_replied(&mut self, seq: u64, reply: Result<TranscriptRead, String>) {
        if seq == self.seq {
            self.transcript_reply = Some(reply);
            self.loaded();
        }
    }

    // ---- the header -------------------------------------------------------

    /// The pencil: the rename box (its text as last drafted).
    pub fn start_rename(&mut self) {
        self.renaming = true;
        self.title_typed = false;
    }

    pub fn set_draft(&mut self, text: &str) {
        if self.title_draft != text {
            self.title_draft = text.to_owned();
            self.title_typed = true;
        }
    }

    /// "Cancel" / Escape.
    pub fn cancel_rename(&mut self) {
        self.renaming = false;
    }

    /// "Save" / Enter: the trimmed title; a blank one does nothing.
    pub fn save_rename(&mut self) -> Vec<DetailEffect> {
        let title = js_trim(&self.title_draft);
        if title.is_empty() {
            return Vec::new();
        }
        self.error = None;
        vec![DetailEffect::Send(
            DetailCall::Rename,
            SessionsRequest::Rename {
                session_id: self.id.clone(),
                title: title.to_owned(),
                dir: self.dir.clone(),
            },
        )]
    }

    /// "Resume".
    pub fn resume(&self) -> Vec<DetailEffect> {
        vec![DetailEffect::Open(resume_href(&self.id))]
    }

    /// "Fork": the whole session.
    pub fn fork(&mut self) -> Vec<DetailEffect> {
        self.error = None;
        vec![DetailEffect::Send(
            DetailCall::Fork,
            SessionsRequest::Fork {
                session_id: self.id.clone(),
                up_to_message_id: None,
                dir: self.dir.clone(),
            },
        )]
    }

    /// "↺ Rewind here": a fork up to this message, opened in the chat.
    pub fn rewind(&mut self, uuid: &str) -> Vec<DetailEffect> {
        if self.rewinding.as_deref() == Some(uuid) {
            return Vec::new();
        }
        self.error = None;
        self.rewinding = Some(uuid.to_owned());
        vec![DetailEffect::Send(
            DetailCall::Rewind {
                uuid: uuid.to_owned(),
            },
            SessionsRequest::Fork {
                session_id: self.id.clone(),
                up_to_message_id: Some(uuid.to_owned()),
                dir: self.dir.clone(),
            },
        )]
    }

    /// "Copy": fetches the same plain-text transcript as Export and puts it on
    /// the clipboard. Ignored while a copy is already in flight.
    pub fn copy_conversation(&mut self) -> Vec<DetailEffect> {
        if self.copy_state == CopyState::Copying {
            return Vec::new();
        }
        self.copy_state = CopyState::Copying;
        self.copy_error = None;
        vec![DetailEffect::Send(
            DetailCall::Copy,
            SessionsRequest::Export {
                id: self.id.clone(),
                dir: self.dir.clone(),
            },
        )]
    }

    /// The clipboard write succeeded or failed; schedules the house-style
    /// confirmation reset timer ([`COPY_RESET_MS`]).
    pub fn copied(&mut self, result: Result<(), String>) -> Vec<DetailEffect> {
        match result {
            Ok(()) => {
                self.copy_state = CopyState::Copied;
                self.copy_error = None;
            }
            Err(why) => {
                self.copy_state = CopyState::Failed;
                self.copy_error = Some(format_copy_failure(&why));
            }
        }
        vec![DetailEffect::ScheduleCopyReset]
    }

    /// Resets the "Copied" / "Couldn't copy" state back to "Copy" once the
    /// confirmation timer fires.
    pub fn copy_reset(&mut self) {
        if self.copy_state != CopyState::Copying {
            self.copy_state = CopyState::Idle;
            self.copy_error = None;
        }
    }

    /// "Export".
    pub fn export(&mut self) -> Vec<DetailEffect> {
        self.notice = None;
        vec![DetailEffect::Send(
            DetailCall::Export,
            SessionsRequest::Export {
                id: self.id.clone(),
                dir: self.dir.clone(),
            },
        )]
    }

    /// The export is being written, which a slow disk makes long (GF877).
    pub fn saving(&mut self) {
        self.notice = Some("Exporting…".into());
    }

    /// The export was written (or the save failed).
    pub fn saved(&mut self, result: Result<String, String>) {
        self.notice = None;
        match result {
            Ok(path) => self.notice = Some(format!("Exported to {path}")),
            Err(e) => self.error = Some(format!("Export failed: {e}")),
        }
    }

    /// "Raw" / "Pretty".
    pub fn toggle_raw(&mut self) {
        self.show_raw = !self.show_raw;
    }

    /// "Delete": asks first.
    pub fn ask_delete(&mut self) {
        self.confirm_delete = true;
    }

    pub fn confirm_delete(&mut self, yes: bool) -> Vec<DetailEffect> {
        if !std::mem::take(&mut self.confirm_delete) || !yes {
            return Vec::new();
        }
        self.error = None;
        vec![DetailEffect::Send(
            DetailCall::Delete,
            SessionsRequest::Delete {
                id: self.id.clone(),
                dir: self.dir.clone(),
            },
        )]
    }

    // ---- answers ----------------------------------------------------------

    pub fn replied(&mut self, call: DetailCall, reply: Result<Reply, String>) -> Vec<DetailEffect> {
        match call {
            DetailCall::Info { seq } => {
                if seq == self.seq {
                    self.info_reply = Some(reply);
                    self.loaded();
                }
                Vec::new()
            }
            DetailCall::Transcript { seq } => {
                self.transcript_replied(seq, reply.map(|r| read_transcript(&r)));
                Vec::new()
            }
            DetailCall::Rename => match action_result(&reply) {
                Ok(()) => {
                    self.error = None;
                    self.renaming = false;
                    self.load()
                }
                Err(e) => {
                    self.error = Some(format!("Rename failed: {e}"));
                    Vec::new()
                }
            },
            DetailCall::Fork => match fork_result(&reply) {
                Some(new_id) => vec![DetailEffect::Open(match &self.dir {
                    Some(d) => format!("/sessions/{new_id}?dir={}", encode_uri_component(d)),
                    None => format!("/sessions/{new_id}"),
                })],
                None => {
                    self.error = Some("Fork failed".into());
                    Vec::new()
                }
            },
            DetailCall::Rewind { uuid } => {
                if self.rewinding.as_deref() == Some(uuid.as_str()) {
                    self.rewinding = None;
                }
                match fork_result(&reply) {
                    Some(new_id) => vec![DetailEffect::Open(resume_href(&new_id))],
                    None => {
                        self.error = Some("Fork failed".into());
                        Vec::new()
                    }
                }
            }
            DetailCall::Delete => match action_result(&reply) {
                Ok(()) => vec![DetailEffect::Open("/sessions".into())],
                Err(e) => {
                    self.error = Some(format!("Delete failed: {e}"));
                    Vec::new()
                }
            },
            DetailCall::Export => match reply {
                Ok(r) if r.ok() => vec![DetailEffect::Save {
                    filename: r
                        .filename
                        .clone()
                        .unwrap_or_else(|| format!("claudius-session-{}.txt", self.id)),
                    text: r.body,
                }],
                other => {
                    let why = match &other {
                        Ok(r) if !r.body.is_empty() && r.parse().is_err() => r.body.clone(),
                        _ => action_result(&other).err().unwrap_or_default(),
                    };
                    self.error = Some(format!("Export failed: {why}"));
                    Vec::new()
                }
            },
            DetailCall::Copy => match reply {
                Ok(r) if r.ok() => vec![DetailEffect::Copy(r.body)],
                other => {
                    let why = match &other {
                        Ok(r) if !r.body.is_empty() && r.parse().is_err() => r.body.clone(),
                        _ => action_result(&other).err().unwrap_or_default(),
                    };
                    self.copied(Err(why))
                }
            },
        }
    }
}
