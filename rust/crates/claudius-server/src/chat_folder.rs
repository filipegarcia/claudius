//! The folder a chat works in, where a route takes a workspace's (GF513). A
//! worktree fork's files and changes are in its worktree, and the TS pages
//! show the main checkout's. The native app names it `chat_<session id>`:
//! as the `root` or `repo` of a request, or in place of the workspace's id.

use claudius_core::{node_path, trusted_cwd};

use crate::AppState;

const PREFIX: &str = "chat_";

pub fn is(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// The folder of the chat that `name` has: a running one's, or the worktree
/// a fork was given. Never one the request names.
pub fn of(app: &AppState, name: &str) -> Option<String> {
    let id = name.strip_prefix(PREFIX)?;
    let cwd = match app.mgr.get(id) {
        Some(chat) => chat.cwd.clone(),
        None => trusted_cwd::fork_worktree_cwd(id)?.0,
    };
    Some(node_path::resolve(&[&cwd]))
}
