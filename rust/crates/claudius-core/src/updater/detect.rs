//! `lib/server/updater/detect.ts`: the background check behind
//! `POST /api/updater/check`, the apply and the scheduler.
//!
//! Single flight: two callers racing (the boot tick, the daily timer, a UI
//! click) share one run, so they can't fetch twice and clobber each other's
//! state writes. Another process's check on this checkout, or its apply's,
//! is joined the same way ([`super::lock`]).

use std::panic::AssertUnwindSafe;
use std::sync::{Mutex, MutexGuard, PoisonError};

use claudius_agent::js;
use futures::future::{BoxFuture, FutureExt, Shared};
use serde_json::{Map, Value};

use crate::now_ms;
use crate::updater::git::{self, AheadBehind, RECENT_COMMITS_LIMIT};
use crate::updater::lock::{self, Kind, Turn};
use crate::updater::root;
use crate::updater::settings::{self, StatePatch, UpdaterSettings};

/// `CheckResult`.
#[derive(Clone, Debug, PartialEq)]
pub enum CheckResult {
    UpToDate { sha: String, branch: String },
    UpdateAvailable { pending: Value },
    Skipped { reason: String },
    Error { message: String },
}

impl CheckResult {
    /// The answer `POST /api/updater/check` sends.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        match self {
            CheckResult::UpToDate { sha, branch } => {
                m.insert("kind".into(), "up-to-date".into());
                m.insert("sha".into(), Value::String(sha.clone()));
                m.insert("branch".into(), Value::String(branch.clone()));
            }
            CheckResult::UpdateAvailable { pending } => {
                m.insert("kind".into(), "update-available".into());
                m.insert("pending".into(), pending.clone());
            }
            CheckResult::Skipped { reason } => {
                m.insert("kind".into(), "skipped".into());
                m.insert("reason".into(), Value::String(reason.clone()));
            }
            CheckResult::Error { message } => {
                m.insert("kind".into(), "error".into());
                m.insert("message".into(), Value::String(message.clone()));
            }
        }
        Value::Object(m)
    }

    /// [`Self::to_json`] read back: a check another process published.
    fn from_json(v: &Value) -> Option<CheckResult> {
        let text = |k: &str| Some(v.get(k)?.as_str()?.to_owned());
        Some(match v.get("kind")?.as_str()? {
            "up-to-date" => CheckResult::UpToDate {
                sha: text("sha")?,
                branch: text("branch")?,
            },
            "update-available" => CheckResult::UpdateAvailable {
                pending: v.get("pending")?.clone(),
            },
            "skipped" => CheckResult::Skipped {
                reason: text("reason")?,
            },
            "error" => CheckResult::Error {
                message: text("message")?,
            },
            _ => return None,
        })
    }
}

/// `UpdaterPending` as the check writes it.
fn pending_value(
    remote_sha: &str,
    ab: AheadBehind,
    dirty: bool,
    branch: &str,
    upstream_branch: &str,
    recent: &[String],
) -> Value {
    let mut m = Map::new();
    m.insert("remoteSha".into(), Value::String(remote_sha.to_owned()));
    m.insert("ahead".into(), crate::js_num(ab.ahead));
    m.insert("behind".into(), crate::js_num(ab.behind));
    m.insert("dirty".into(), Value::Bool(dirty));
    m.insert("branch".into(), Value::String(branch.to_owned()));
    m.insert(
        "upstreamBranch".into(),
        Value::String(upstream_branch.to_owned()),
    );
    if !recent.is_empty() {
        m.insert(
            "recentCommits".into(),
            Value::Array(recent.iter().map(|s| Value::String(s.clone())).collect()),
        );
    }
    Value::Object(m)
}

type SharedCheck = Shared<BoxFuture<'static, Result<CheckResult, String>>>;

/// The run in flight, if any (`inflight` in the TS).
static INFLIGHT: Mutex<Option<SharedCheck>> = Mutex::new(None);

/// What a run that panicked answers (GF871).
const GONE: &str = "the check task went away";

fn inflight() -> MutexGuard<'static, Option<SharedCheck>> {
    INFLIGHT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Make the next run of `what` (`apply` or `check`) panic. Tests only, in
/// debug builds: a release build has no such switch.
#[doc(hidden)]
#[cfg(debug_assertions)]
pub fn panic_next(what: &'static str) {
    *PANIC_NEXT.lock().unwrap_or_else(PoisonError::into_inner) = Some(what);
}

#[cfg(debug_assertions)]
static PANIC_NEXT: Mutex<Option<&str>> = Mutex::new(None);

pub(super) fn test_panic(what: &str) {
    #[cfg(debug_assertions)]
    {
        let mut next = PANIC_NEXT.lock().unwrap_or_else(PoisonError::into_inner);
        if next.take_if(|n| *n == what).is_some() {
            drop(next);
            panic!("asked for by a test");
        }
    }
    let _ = what;
}

/// `checkForUpdates()`: the run in flight, or a new one. `Err` is a throw
/// that escapes it (the route answers Next's empty 500).
pub fn check_for_updates() -> SharedCheck {
    let mut slot = inflight();
    if let Some(shared) = slot.as_ref() {
        return shared.clone();
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    // Own task, so a client that hangs up doesn't stop the check (the TS
    // promise runs on regardless of who awaits it).
    tokio::spawn(async move {
        let run = AssertUnwindSafe(run_check()).catch_unwind().await;
        let result = run.unwrap_or_else(|_| {
            // Before the slot is free, or it could overwrite the next run's
            // "checking". Best effort.
            let _ = settings::patch_updater_state(&StatePatch {
                last_error: Some(Some(GONE.to_owned())),
                status: Some(settings::idle()),
                ..Default::default()
            });
            Err(GONE.to_owned())
        });
        inflight().take();
        let _ = tx.send(result);
    });
    let fut: BoxFuture<'static, Result<CheckResult, String>> =
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err(GONE.to_owned())) });
    let shared = fut.shared();
    *slot = Some(shared.clone());
    shared
}

/// Only for tests: forget the run in flight.
pub fn reset_inflight() {
    inflight().take();
}

async fn run_check() -> Result<CheckResult, String> {
    let root = root::install_root();
    if !git::is_git_checkout(&root).await {
        return Ok(CheckResult::Skipped {
            reason: "install is not a git checkout".to_owned(),
        });
    }
    match lock::enter(&root, Kind::Check).await {
        Turn::Joined(theirs) => {
            let v = theirs?;
            CheckResult::from_json(&v).ok_or_else(|| format!("not a check result: {v}"))
        }
        Turn::Ours(lease) => {
            let result = check_checkout(&root).await;
            lease.publish(result.as_ref().map(CheckResult::to_json));
            result
        }
    }
}

async fn check_checkout(root: &str) -> Result<CheckResult, String> {
    // Outside the `try`: a file that can't be read escapes.
    let settings = settings::get_updater_settings().map_err(|e| e.message)?;
    if settings.mode == "disabled" {
        return Ok(CheckResult::Skipped {
            reason: "updater disabled in settings".to_owned(),
        });
    }
    // Outside the `try`: a write that fails here escapes the handler.
    settings::set_updater_status(settings::checking(now_ms())).map_err(|e| e.message)?;
    test_panic("check");
    match check_body(root, &settings).await {
        Ok(result) => Ok(result),
        Err(message) => {
            settings::patch_updater_state(&StatePatch {
                last_check_at: Some(Some(now_ms() as f64)),
                last_error: Some(Some(message.clone())),
                status: Some(settings::idle()),
                ..Default::default()
            })
            .map_err(|e| e.message)?;
            Ok(CheckResult::Error { message })
        }
    }
}

/// The `try` block: `Err` is what it throws, which the caller's `catch`
/// records as `lastError` and answers as `{kind: "error"}`.
async fn check_body(root: &str, settings: &UpdaterSettings) -> Result<CheckResult, String> {
    let local_branch = match git::current_branch(root).await.map_err(|e| e.message)? {
        Some(b) => b,
        None => {
            let reason = "HEAD is detached — manual checkout needed".to_owned();
            settings::patch_updater_state(&StatePatch {
                last_check_at: Some(Some(now_ms() as f64)),
                last_error: Some(Some(reason.clone())),
                status: Some(settings::idle()),
                ..Default::default()
            })
            .map_err(|e| e.message)?;
            return Ok(CheckResult::Skipped { reason });
        }
    };

    if let Err(e) = git::fetch(root, &settings.remote, &settings.branch).await {
        // `err.stderr || err.message`.
        let msg = if e.stderr.is_empty() {
            e.message
        } else {
            e.stderr
        };
        settings::patch_updater_state(&StatePatch {
            last_check_at: Some(Some(now_ms() as f64)),
            last_error: Some(Some(format!("fetch failed: {}", js::trim(&msg)))),
            status: Some(settings::idle()),
            ..Default::default()
        })
        .map_err(|e| e.message)?;
        return Ok(CheckResult::Error { message: msg });
    }

    let upstream_ref = format!("{}/{}", settings.remote, settings.branch);
    let local_sha = git::head_sha(root).await.map_err(|e| e.message)?;
    let remote_sha = git::rev_parse(root, &upstream_ref)
        .await
        .map_err(|e| e.message)?;
    let dirty = git::is_dirty(root).await.map_err(|e| e.message)?;
    // The conflict-clear signal: unmerged index entries OR marker residue
    // in tracked content. `true` on any error, so a genuine conflict is
    // never cleared by accident.
    let has_conflict = git::has_conflicts(root).await;

    if local_sha == remote_sha {
        // `recovery` is deliberately NOT cleared here: after an install or
        // build failure HEAD is already at upstream, so up-to-date is the
        // normal state while the build is still broken.
        settings::patch_updater_state(&StatePatch {
            last_check_at: Some(Some(now_ms() as f64)),
            last_error: Some(None),
            pending: Some(None),
            conflicts: (!has_conflict).then_some(None),
            status: Some(settings::idle()),
            ..Default::default()
        })
        .map_err(|e| e.message)?;
        return Ok(CheckResult::UpToDate {
            sha: local_sha,
            branch: local_branch,
        });
    }

    let ab = git::ahead_behind(root, "HEAD", &upstream_ref)
        .await
        .map_err(|e| e.message)?;
    let commits = git::recent_commits(root, "HEAD", &upstream_ref, RECENT_COMMITS_LIMIT).await;
    let pending = pending_value(
        &remote_sha,
        ab,
        dirty,
        &local_branch,
        &upstream_ref,
        &commits,
    );

    settings::patch_updater_state(&StatePatch {
        last_check_at: Some(Some(now_ms() as f64)),
        last_error: Some(None),
        pending: Some(Some(pending.clone())),
        conflicts: (!has_conflict).then_some(None),
        status: Some(settings::idle()),
        ..Default::default()
    })
    .map_err(|e| e.message)?;

    if ab.behind == 0.0 {
        // Ahead-only, or diverged with nothing incoming: nothing to pull.
        return Ok(CheckResult::UpToDate {
            sha: local_sha,
            branch: local_branch,
        });
    }
    Ok(CheckResult::UpdateAvailable { pending })
}
