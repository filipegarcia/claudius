//! Who is using a chat, a folder or an account (GF422, GF423, GF440).
//!
//! Moving a workspace, deleting a chat and removing an account take files
//! away that a running `claude` writes to. The TS looks at the chats of its
//! own process only; another Claudius on the same home folder says what it
//! runs in its session locks ([`crate::session_locks`]), and which folder and
//! account those chats have is in their transcripts and database rows.

use std::collections::HashMap;
use std::sync::Arc;

use crate::session::{Session, TurnStatus};
use crate::session_locks::{self, LockIdentity, SessionLock, SessionOwner};
use crate::workspace_relocate::{SessionKey, list_workspace_session_ids};
use crate::{scheduler, session_accounts};

/// A chat that another Claudius runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Elsewhere {
    pub session_id: String,
    pub owner: SessionOwner,
}

impl Elsewhere {
    /// For the user: `what` can't be done, and what to do about it.
    pub fn refusal(&self, what: &str) -> String {
        let (pid, host) = (self.owner.pid, &self.owner.host);
        format!(
            "A chat is open in another Claudius (process {pid} on {host}), so {what}. Close it there, then try again."
        )
    }
}

/// Whether `lock`'s process runs. A lock under another host name counts only
/// if that very process is here too: macOS renames the host as networks
/// change, and one left by a crash before that would otherwise block for good.
/// (Two computers can't share the databases beside it either.)
fn is_live(lock: &SessionLock, started: &mut HashMap<i64, Option<f64>>) -> bool {
    let pid = lock.who.pid;
    if !scheduler::pid_alive(pid as f64) {
        return false;
    }
    let same_host = lock.who.host == crate::settings_export::hostname();
    match lock.who.pid_started_at {
        None => same_host,
        Some(recorded) => started
            .entry(pid)
            .or_insert_with(|| session_locks::pid_start_time(pid))
            .map_or(same_host, |s| s == recorded),
    }
}

/// Who else runs `session_id`.
pub fn chat(session_id: &str, me: &LockIdentity) -> Option<Elsewhere> {
    let lock = session_locks::read_session_lock(session_id)?;
    let live = !lock.who.same_process(me) && is_live(&lock, &mut HashMap::new());
    live.then(|| Elsewhere {
        session_id: session_id.to_owned(),
        owner: session_locks::owner_of(&lock),
    })
}

/// Every chat that another Claudius runs.
fn all(me: &LockIdentity) -> Vec<Elsewhere> {
    let mut started = HashMap::new();
    crate::node_fs::readdir(&session_locks::session_locks_dir())
        .unwrap_or_default()
        .iter()
        .filter_map(|name| name.strip_suffix(".json"))
        .filter_map(|id| Some((id, session_locks::read_session_lock(id)?)))
        .filter(|(_, lock)| !lock.who.same_process(me) && is_live(lock, &mut started))
        .map(|(id, lock)| Elsewhere {
            session_id: id.to_owned(),
            owner: session_locks::owner_of(&lock),
        })
        .collect()
}

/// A chat of the workspace at `root` that another Claudius runs.
pub fn folder(root: &str, me: &LockIdentity) -> Option<Elsewhere> {
    let others = all(me);
    if others.is_empty() {
        return None;
    }
    let ids = list_workspace_session_ids(root, None).unwrap_or_default();
    others
        .into_iter()
        .find(|e| ids.contains(&SessionKey::Str(e.session_id.clone())))
}

/// A chat on the account `profile_id` that another Claudius runs.
pub fn account(profile_id: &str, me: &LockIdentity) -> Option<Elsewhere> {
    let others = all(me);
    let pairs: Vec<_> = others
        .iter()
        .map(|e| (None, e.session_id.as_str()))
        .collect();
    let pins = session_accounts::get_session_accounts_by_cwd(&pairs).unwrap_or_default();
    let of = |e: &Elsewhere| pins.get(&format!("*:{}", e.session_id)).cloned();
    others
        .iter()
        .find(|e| of(e).as_deref() == Some(profile_id))
        .cloned()
}

/// Whether ending `session` would cut something off: a turn, a prompt that
/// waits for an answer, or an agent in the background.
pub fn is_working(session: &Arc<Session>) -> bool {
    session.status() != TurnStatus::Idle || session.has_live_background_agents()
}
