//! What else follows a workspace whose root folder moves (GF500): its cost
//! caps, its scheduled jobs, and the folder its forks were made from. The TS
//! moves the chats only and doesn't say so, and spending no longer stops at
//! the cap.
//!
//! What the new folder has stays. Nothing leaves the old one while another
//! workspace is still open on it. Each step's failure is reported, and the
//! rest goes on.

use serde_json::{Value, json};

use crate::same_folder::same_folder;
use crate::scheduler_lock::LockState;
use crate::workspace_relocate::RelocateResult;
use crate::{fork_worktrees, limits_store, paths, scheduler, workspaces};

/// Carries it all from `from_root` to `to_root` for the workspace `id`, and
/// notes in `result` what failed.
pub fn carry(id: &str, from_root: &str, to_root: &str, result: &mut RelocateResult) {
    let shared = match workspaces::list_raw() {
        Ok(all) => all.iter().any(|w| {
            let root = w.get("rootPath").and_then(Value::as_str);
            w["id"] != id && root.is_some_and(|r| same_folder(r, from_root))
        }),
        Err(_) => true,
    };
    let home = paths::home_dir().to_string_lossy().into_owned();
    if let Err(e) = limits_store::carry(&home, from_root, to_root, shared) {
        result.note(format!("cost limits: {}", limits_store::error_message(&e)));
    }
    if shared {
        return;
    }
    if let Err(e) = move_jobs(scheduler::scheduler(), from_root, to_root) {
        result.note(format!("scheduled jobs: {e}"));
    }
    if let Err(e) = fork_worktrees::source_moved(from_root, to_root) {
        result.note(format!("forks: {}", e.message));
    }
}

fn move_jobs(
    scheduler: &std::sync::Arc<scheduler::Scheduler>,
    from_root: &str,
    to_root: &str,
) -> Result<(), String> {
    let store = scheduler.store();
    for job in store.list_jobs().map_err(|e| e.message())? {
        let cwd = job.get("cwd").and_then(Value::as_str);
        if !cwd.is_some_and(|c| c != to_root && same_folder(c, from_root)) {
            continue;
        }
        let id = job.get("id").cloned();
        let patch = vec![("cwd".to_owned(), Some(json!(to_root)))];
        store.patch_job(&id, &patch).map_err(|e| e.message())?;
        // The process that runs the jobs reads each one again as it is due.
        if scheduler::enabled() && scheduler.lock().state() == LockState::Held {
            scheduler.sync_timer(&id).map_err(|e| e.message())?;
        }
    }
    Ok(())
}
