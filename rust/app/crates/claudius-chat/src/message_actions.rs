//! A prompt's footer actions (U27): `UserMessage.tsx`'s Copy (`:169-178`),
//! `RewindFilesButton` (`:196-198`, `components/chat/RewindFilesButton.tsx`)
//! and "Rewind here" (`:199-213`, `ChatSurface`'s `onRewind`: a fork).
//!
//! The requests and how their replies read, no GPUI:
//!
//! - **Restore files:** `POST /api/sessions/<id>/rewind` with
//!   `{userMessageId, dryRun}` ([`rewind_request`]), read as `callRewind`
//!   does ([`rewind_reply`]): a dry run first (the preview), then the real
//!   one once confirmed ([`RewindPhase`]).
//! - **Rewind here:** `POST /api/sessions/fork` with `{sessionId,
//!   upToMessageId}` ([`fork_request`]); the new session opens
//!   (`router.push("/?session=<id>")`), a failure is the chat's toast
//!   ([`fork_reply`], [`fork_failed_message`]).
//!
//! Both act on [`forkable_uuid`] of the bubble's id (CC 2.1.295).

use claudius_agent::js;
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use serde_json::{Value, json};

/// `TRAILING_BUBBLE_SUFFIX` (`lib/shared/forkable-uuid.ts`).
pub const TRAILING_BUBBLE_SUFFIX: &str = ":trailing";

/// `forkableUuid`: the JSONL record behind a bubble (a `:trailing`
/// bubble's id without its suffix; any other id as it is).
pub fn forkable_uuid(uuid: &str) -> &str {
    uuid.strip_suffix(TRAILING_BUBBLE_SUFFIX).unwrap_or(uuid)
}

/// `forkFailedMessage`: the toast when the fork fails.
pub fn fork_failed_message(error: &str) -> String {
    format!("Couldn't fork from here: {error}")
}

/// How long "Copied" shows (`setTimeout(() => setCopied(false), 1500)`).
pub const COPIED_MS: u64 = 1500;

/// Client-side backstop timeout for `/api/sessions/<id>/rewind`
/// (`REWIND_CLIENT_TIMEOUT_MS`, `lib/shared/rewind-timeout.ts`, CC 2.1.332).
pub const REWIND_CLIENT_TIMEOUT_MS: u64 = 45_000;

/// `rewindTimeoutMessage(dryRun)` (`lib/shared/rewind-timeout.ts`, CC 2.1.332).
pub fn rewind_timeout_message(dry_run: bool) -> &'static str {
    if dry_run {
        "Claude's process isn't responding, so the code changes couldn't be checked. Try again once it has started."
    } else {
        "Claude's process isn't responding. The restore may still be applied once it answers, so check your files before trying again."
    }
}

/// CC 2.1.337 — `POST /api/sessions/<id>/background-task` with `{ toolUseId }`.
pub fn background_task_request(session_id: &str, tool_use_id: &str) -> FetchRequest {
    post(
        format!(
            "/api/sessions/{}/background-task",
            encode_component(session_id)
        ),
        json!({ "toolUseId": tool_use_id }),
    )
}

/// Outcome of a `RunInBackgroundButton` request (CC 2.1.337).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkillBgPhase {
    #[default]
    Idle,
    Moving,
    Moved,
    Refused,
    Failed,
}

/// Parse the `/api/sessions/<id>/background-task` reply (CC 2.1.337).
pub fn background_task_reply(outcome: &FetchOutcome) -> SkillBgPhase {
    if !outcome.ok() {
        return SkillBgPhase::Failed;
    }
    let body = body_json(outcome).unwrap_or_else(|_| json!({}));
    if body.get("backgrounded").is_some_and(js::truthy) {
        SkillBgPhase::Moved
    } else {
        SkillBgPhase::Refused
    }
}

/// `encodeURIComponent`.
pub(crate) fn encode_component(s: &str) -> String {
    const KEEP: &[u8] = b"-_.!~*'()";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || KEEP.contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn post(url: String, body: Value) -> FetchRequest {
    FetchRequest {
        id: FetchId(0),
        method: "POST",
        url,
        headers: vec![("Content-Type", "application/json")],
        body: Some(js::stringify(&body)),
    }
}

/// `callRewind`'s request.
pub fn rewind_request(session_id: &str, user_message_id: &str, dry_run: bool) -> FetchRequest {
    post(
        format!("/api/sessions/{}/rewind", encode_component(session_id)),
        json!({ "userMessageId": user_message_id, "dryRun": dry_run }),
    )
}

/// `onRewind`'s request.
pub fn fork_request(session_id: &str, up_to_message_id: &str) -> FetchRequest {
    post(
        "/api/sessions/fork".into(),
        json!({ "sessionId": session_id, "upToMessageId": up_to_message_id }),
    )
}

/// `await res.json()`: the body parsed (a leading BOM dropped), or the
/// reason it rejects.
fn body_json(outcome: &FetchOutcome) -> Result<Value, String> {
    match outcome {
        FetchOutcome::Response { body, .. } => {
            let text = body.strip_prefix('\u{feff}').unwrap_or(body);
            js::json_parse(text)
        }
        FetchOutcome::Failed(e) => Err(e.clone()),
    }
}

/// `body.<key>` on a parsed body: `undefined` on a primitive, a throw on
/// `null` (V8's `TypeError` text).
fn member<'a>(body: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    match body {
        Value::Null => Err(format!("Cannot read properties of null (reading '{key}')")),
        Value::Object(o) => Ok(o.get(key)),
        _ => Ok(None),
    }
}

/// `x ?? fallback` as `new Error(...)`'s message (`String(x)`).
fn message_or(v: Option<&Value>, fallback: impl FnOnce() -> String) -> String {
    match v {
        None | Some(Value::Null) => fallback(),
        v => js::to_string(v),
    }
}

/// `RewindResult` (the SDK's `RewindFilesResult`), as the button reads
/// it: a field of another type is absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RewindResult {
    /// `canRewind`, truthy.
    pub can_rewind: bool,
    /// `error`, as `String(error)` prints it.
    pub error: Option<String>,
    /// `filesChanged`, each item as React prints it.
    pub files_changed: Vec<String>,
    pub insertions: Option<f64>,
    pub deletions: Option<f64>,
    /// SDK 0.3.216: tracked files the safety guards refused (a real
    /// rewind's only).
    pub skipped_links: Option<f64>,
    /// SDK 0.3.347: count of files left untouched because a backup failed
    /// (reported on both dry-run previews and real rewinds; a real rewind also
    /// counts them in `skipped_links`).
    pub skipped_for_failed_backup: Option<f64>,
}

impl RewindResult {
    pub fn from_json(v: &Value) -> RewindResult {
        let n = |k: &str| v.get(k).and_then(Value::as_f64);
        RewindResult {
            can_rewind: v.get("canRewind").is_some_and(js::truthy),
            error: v
                .get("error")
                .filter(|e| !e.is_null())
                .map(|e| js::to_string(Some(e))),
            files_changed: v
                .get("filesChanged")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|f| js::to_string(Some(f))).collect())
                .unwrap_or_default(),
            insertions: n("insertions"),
            deletions: n("deletions"),
            skipped_links: n("skippedLinks"),
            skipped_for_failed_backup: n("skippedForFailedBackup"),
        }
    }
}

/// `callRewind`: the reply's `result`, or the error the button shows
/// (the server's `error`, else `rewind failed: <status>`; "malformed
/// rewind response" without a truthy `result`; the fetch's own failure).
pub fn rewind_reply(outcome: &FetchOutcome) -> Result<RewindResult, String> {
    if let FetchOutcome::Failed(e) = outcome {
        return Err(e.clone());
    }
    // `res.json().catch(() => ({}))`.
    let body = body_json(outcome).unwrap_or_else(|_| json!({}));
    if !outcome.ok() {
        let status = match outcome {
            FetchOutcome::Response { status, .. } => *status,
            FetchOutcome::Failed(_) => 0,
        };
        let error = member(&body, "error")?;
        return Err(message_or(error, || format!("rewind failed: {status}")));
    }
    match member(&body, "result")? {
        Some(r) if js::truthy(r) => Ok(RewindResult::from_json(r)),
        _ => Err("malformed rewind response".into()),
    }
}

/// `onRewind`: the new session's id (`None`: a reply without one, which
/// goes nowhere), or the text after "Couldn't fork from here: " (the
/// server's `error`, else `HTTP <status>`; a reply that isn't JSON or the
/// fetch's own failure, their message).
pub fn fork_reply(outcome: &FetchOutcome) -> Result<Option<String>, String> {
    if let FetchOutcome::Failed(e) = outcome {
        return Err(e.clone());
    }
    if !outcome.ok() {
        let status = match outcome {
            FetchOutcome::Response { status, .. } => *status,
            FetchOutcome::Failed(_) => 0,
        };
        let body = body_json(outcome).unwrap_or_else(|_| json!({}));
        let error = member(&body, "error")?;
        return Err(message_or(error, || format!("HTTP {status}")));
    }
    let data = body_json(outcome)?;
    let id = member(&data, "sessionId")?;
    // `if (data.sessionId) router.push(`/?session=${data.sessionId}`)`.
    Ok(id.filter(|v| js::truthy(v)).map(|v| js::to_string(Some(v))))
}

/// Where a fork goes: `/?session=<id>`.
pub fn fork_href(session_id: &str) -> String {
    format!("/?session={session_id}")
}

/// `RewindFilesButton`'s `phase` (`idle` is no phase).
#[derive(Clone, Debug, PartialEq)]
pub enum RewindPhase {
    /// The dry run or the real rewind in flight.
    Loading,
    Preview(RewindResult),
    Error(String),
    Done(RewindResult),
}

impl RewindPhase {
    /// `dialogOpen`: preview, result or error.
    pub fn dialog_open(&self) -> bool {
        !matches!(self, RewindPhase::Loading)
    }
}

/// `startPreview`'s outcome: the preview, or the error (a dry run that
/// can't rewind says why, else "Nothing to restore to this message.").
pub fn preview_phase(reply: Result<RewindResult, String>) -> RewindPhase {
    match reply {
        Ok(r) if !r.can_rewind => RewindPhase::Error(
            r.error
                .unwrap_or_else(|| "Nothing to restore to this message.".into()),
        ),
        Ok(r) => RewindPhase::Preview(r),
        Err(e) => RewindPhase::Error(e),
    }
}

/// `confirm`'s outcome (CC 2.1.327: a real rewind where every differing file
/// fails returns `canRewind: false` with `error` — show error instead of Done).
pub fn done_phase(reply: Result<RewindResult, String>) -> RewindPhase {
    match reply {
        Ok(r) if !r.can_rewind => RewindPhase::Error(
            r.error
                .unwrap_or_else(|| "None of the files could be restored.".into()),
        ),
        Ok(r) => RewindPhase::Done(r),
        Err(e) => RewindPhase::Error(e),
    }
}

fn plural(n: f64) -> &'static str {
    if n == 1.0 { "" } else { "s" }
}

/// `FileStat`'s count: `{n} file{s}`.
pub fn files_label(n: usize) -> String {
    format!("{n} file{}", plural(n as f64))
}

/// The preview's note (CC 2.1.311).
pub const PREVIEW_NOTE: &str = "Restores the files Claude edited to their state at this message, removing any it created since. Later changes to them are overwritten, including your own edits and Bash's; files changed only by you or by Bash commands are left as they are.";

/// The empty preview's text (CC 2.1.326: "Code changes unknown").
pub const UNKNOWN_NOTE: &str = "The files Claude edited already match this message, so there's nothing to restore here. Changes made by Bash commands or outside Claude aren't tracked and can't be restored this way.";

/// `RewindDone`'s heading.
pub fn done_title(r: &RewindResult) -> &'static str {
    if r.files_changed.is_empty() {
        "Nothing restored"
    } else {
        "Files restored"
    }
}

fn failed_backup_copy(n: f64, preview: bool) -> String {
    let count = js::number_to_string(n);
    let files = format!("{count} file{}", plural(n));
    let verb = if preview { "will be left" } else { "left" };
    let pronoun = if n == 1.0 { "it is" } else { "they are" };
    let demo = if n == 1.0 { "that file" } else { "those files" };
    format!(
        "{files} {verb} as {pronoun} because a backup failed — {demo}, and any created since, can't be restored safely."
    )
}

/// SDK 0.3.347 — amber note shown in `RewindPreview` when
/// `skippedForFailedBackup > 0`.
pub fn failed_backup_preview_note(r: &RewindResult) -> Option<String> {
    let n = r.skipped_for_failed_backup.filter(|s| *s > 0.0)?;
    Some(failed_backup_copy(n, true))
}

/// SDK 0.3.347 — amber warning shown in `RewindDone` when
/// `skippedForFailedBackup > 0`.
pub fn failed_backup_done_warning(r: &RewindResult) -> Option<String> {
    let n = r.skipped_for_failed_backup.filter(|s| *s > 0.0)?;
    let them = if n == 1.0 { "it" } else { "them" };
    Some(format!(
        "{} Restore {them} by hand if needed.",
        failed_backup_copy(n, false)
    ))
}

/// `RewindDone`'s line, shown unless only files were skipped.
pub fn done_note(r: &RewindResult) -> Option<String> {
    let n = r.files_changed.len();
    let failed_backup = r.skipped_for_failed_backup.unwrap_or(0.0).max(0.0);
    let skipped = (r.skipped_links.unwrap_or(0.0) - failed_backup).max(0.0);
    if n == 0 && (skipped > 0.0 || failed_backup > 0.0) {
        return None;
    }
    Some(if n > 0 {
        format!(
            "Restored {n} file{} to this message's state.",
            plural(n as f64)
        )
    } else {
        "The files Claude edited already matched this message.".into()
    })
}

/// `RewindDone`'s skipped-files warning (`skipped > 0`, subtracting
/// `skipped_for_failed_backup` per SDK 0.3.347 so they don't double-count).
pub fn skipped_warning(r: &RewindResult) -> Option<String> {
    let failed_backup = r.skipped_for_failed_backup.unwrap_or(0.0).max(0.0);
    let skipped = (r.skipped_links.unwrap_or(0.0) - failed_backup).max(0.0);
    if skipped <= 0.0 {
        return None;
    }
    let n = js::number_to_string(skipped);
    let them = if skipped == 1.0 { "it" } else { "them" };
    Some(format!(
        "Skipped {n} file{} the safety guard refused to restore — a symlink, hard link, or other non-regular file was tracked at that path, or the file sits behind a link in a folder sandboxed commands can write. Restore {them} by hand if needed.",
        plural(skipped)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res(status: u16, body: &str) -> FetchOutcome {
        FetchOutcome::Response {
            status,
            body: body.into(),
        }
    }

    #[test]
    fn the_forkable_uuid_drops_only_a_trailing_suffix() {
        // tests/unit/forkable-uuid.test.ts's cases.
        assert_eq!(forkable_uuid("abc"), "abc");
        assert_eq!(forkable_uuid("abc:trailing"), "abc");
        assert_eq!(forkable_uuid("abc:trailing:trailing"), "abc:trailing");
        assert_eq!(forkable_uuid("abc:trailing-x"), "abc:trailing-x");
        assert_eq!(forkable_uuid(":trailing"), "");
        assert_eq!(forkable_uuid("a:trailing:b"), "a:trailing:b");
        assert_eq!(forkable_uuid("u-resumed"), "u-resumed");
        let minted = claudius_client::messages::trailing_bubble_uuid("rec");
        assert_eq!(forkable_uuid(&minted), "rec", "round trip");
        assert_eq!(forkable_uuid(forkable_uuid(&minted)), "rec", "idempotent");
        assert_eq!(
            fork_failed_message("Message not found in session"),
            "Couldn't fork from here: Message not found in session"
        );
    }

    #[test]
    fn the_requests_are_the_tss() {
        let r = rewind_request("s/1 é", "u1", true);
        assert_eq!(r.method, "POST");
        assert_eq!(r.url, "/api/sessions/s%2F1%20%C3%A9/rewind");
        assert_eq!(r.headers, [("Content-Type", "application/json")]);
        assert_eq!(
            r.body.as_deref(),
            Some(r#"{"userMessageId":"u1","dryRun":true}"#)
        );
        assert_eq!(
            rewind_request("a-b_c.d!~*'()", "u", false).url,
            "/api/sessions/a-b_c.d!~*'()/rewind"
        );
        let f = fork_request("s1", "u1");
        assert_eq!((f.method, f.url.as_str()), ("POST", "/api/sessions/fork"));
        assert_eq!(
            f.body.as_deref(),
            Some(r#"{"sessionId":"s1","upToMessageId":"u1"}"#)
        );
        assert_eq!(fork_href("abc"), "/?session=abc");
    }

    #[test]
    fn a_rewind_reply_is_its_result() {
        let r = rewind_reply(&res(
            200,
            r#"{"result":{"canRewind":true,"filesChanged":["a.ts",3],"insertions":2,"deletions":"x","skippedLinks":1}}"#,
        ))
        .unwrap();
        assert!(r.can_rewind);
        assert_eq!(r.files_changed, ["a.ts", "3"]);
        assert_eq!((r.insertions, r.deletions), (Some(2.0), None));
        assert_eq!(r.skipped_links, Some(1.0));
        let r = rewind_reply(&res(
            200,
            "\u{feff}{\"result\":{\"canRewind\":false,\"error\":\"No checkpoint\"}}",
        ))
        .unwrap();
        assert!(!r.can_rewind);
        assert_eq!(r.error.as_deref(), Some("No checkpoint"));
    }

    #[test]
    fn a_rewind_failure_says_why() {
        assert_eq!(
            rewind_reply(&res(503, r#"{"error":"session not active"}"#)),
            Err("session not active".into())
        );
        assert_eq!(
            rewind_reply(&res(404, "not json")),
            Err("rewind failed: 404".into())
        );
        assert_eq!(
            rewind_reply(&res(500, r#"{"error":null}"#)),
            Err("rewind failed: 500".into())
        );
        assert_eq!(
            rewind_reply(&res(500, r#"{"error":7}"#)),
            Err("7".into()),
            "new Error(7)"
        );
        assert_eq!(
            rewind_reply(&res(500, "null")),
            Err("Cannot read properties of null (reading 'error')".into())
        );
        assert_eq!(
            rewind_reply(&res(200, "{}")),
            Err("malformed rewind response".into())
        );
        assert_eq!(
            rewind_reply(&res(200, r#"{"result":0}"#)),
            Err("malformed rewind response".into())
        );
        assert_eq!(
            rewind_reply(&res(200, "nope")),
            Err("malformed rewind response".into()),
            "the catch's {{}}"
        );
        assert_eq!(
            rewind_reply(&res(200, "null")),
            Err("Cannot read properties of null (reading 'result')".into())
        );
        assert_eq!(
            rewind_reply(&FetchOutcome::Failed("Failed to fetch".into())),
            Err("Failed to fetch".into())
        );
    }

    #[test]
    fn a_fork_reply_is_the_new_session_or_the_toasts_reason() {
        assert_eq!(
            fork_reply(&res(200, r#"{"sessionId":"new","worktree":null}"#)),
            Ok(Some("new".into()))
        );
        assert_eq!(fork_reply(&res(200, r#"{"sessionId":""}"#)), Ok(None));
        assert_eq!(fork_reply(&res(200, "{}")), Ok(None));
        assert_eq!(
            fork_reply(&res(500, r#"{"error":"Message not found in session"}"#)),
            Err("Message not found in session".into())
        );
        assert_eq!(fork_reply(&res(502, "<html>")), Err("HTTP 502".into()));
        assert!(
            fork_reply(&res(200, "<html>")).is_err(),
            "res.json() throws"
        );
        assert_eq!(
            fork_reply(&FetchOutcome::Failed("offline".into())),
            Err("offline".into())
        );
    }

    #[test]
    fn the_preview_phase_needs_a_rewindable_result() {
        let ok = RewindResult {
            can_rewind: true,
            ..RewindResult::default()
        };
        assert_eq!(
            preview_phase(Ok(ok.clone())),
            RewindPhase::Preview(ok.clone())
        );
        assert_eq!(
            preview_phase(Ok(RewindResult::default())),
            RewindPhase::Error("Nothing to restore to this message.".into())
        );
        let why = RewindResult {
            error: Some("No file checkpoint found for this message.".into()),
            ..RewindResult::default()
        };
        assert_eq!(
            preview_phase(Ok(why)),
            RewindPhase::Error("No file checkpoint found for this message.".into())
        );
        assert_eq!(
            preview_phase(Err("x".into())),
            RewindPhase::Error("x".into())
        );
        assert_eq!(done_phase(Ok(ok.clone())), RewindPhase::Done(ok));
        assert_eq!(done_phase(Err("y".into())), RewindPhase::Error("y".into()));
        assert!(!RewindPhase::Loading.dialog_open());
        assert!(RewindPhase::Error(String::new()).dialog_open());
    }

    #[test]
    fn the_dialogs_copy_counts_its_files() {
        assert_eq!(files_label(0), "0 files");
        assert_eq!(files_label(1), "1 file");
        assert_eq!(files_label(2), "2 files");
        let some = |n: usize, skipped: Option<f64>| RewindResult {
            files_changed: (0..n).map(|i| format!("f{i}")).collect(),
            skipped_links: skipped,
            ..RewindResult::default()
        };
        assert_eq!(done_title(&some(0, None)), "Nothing restored");
        assert_eq!(done_title(&some(2, None)), "Files restored");
        assert_eq!(
            done_note(&some(1, None)).as_deref(),
            Some("Restored 1 file to this message's state.")
        );
        assert_eq!(
            done_note(&some(3, Some(2.0))).as_deref(),
            Some("Restored 3 files to this message's state.")
        );
        assert_eq!(
            done_note(&some(0, Some(0.0))).as_deref(),
            Some("The files Claude edited already matched this message.")
        );
        assert_eq!(done_note(&some(0, Some(1.0))), None);
        assert_eq!(skipped_warning(&some(0, None)), None);
        assert_eq!(skipped_warning(&some(0, Some(0.0))), None);
        let one = skipped_warning(&some(0, Some(1.0))).unwrap();
        assert!(one.starts_with("Skipped 1 file the safety guard"), "{one}");
        assert!(one.ends_with("Restore it by hand if needed."));
        let two = skipped_warning(&some(0, Some(2.0))).unwrap();
        assert!(two.starts_with("Skipped 2 files the safety guard"));
        assert!(two.ends_with("Restore them by hand if needed."));
    }
}
