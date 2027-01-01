//! The workspace a chat belongs to, and the options its defaults give a
//! session, the same for every way a chat starts.

use serde_json::{Map, Value, json};

use crate::same_folder::Spellings;
use crate::session::{SessionOptions, create_options};
use crate::workspaces::{self, Workspace};
use crate::{sessions_store, trusted_cwd};

/// The workspace of a chat that runs in `cwd`. `source` is the folder a
/// fork's worktree was made from, `home` the one the transcript starts in.
/// A folder is found under any spelling, and a worktree through the
/// workspace that has it, wherever that one is now. `Err`: the list of
/// workspaces can't be read, so their settings aren't known. It can block.
pub fn workspace_of(
    cwd: &str,
    source: Option<&str>,
    home: Option<&str>,
) -> Result<Option<Workspace>, String> {
    let all = workspaces::list().map_err(|e| {
        format!("The workspaces' settings can't be read, so nothing was started: {e}")
    })?;
    let spellings = Spellings::read();
    let named = |folder: &str| {
        let stored = spellings.of(folder);
        all.iter().find(|w| w.root_path == stored).cloned()
    };
    let known = [source, Some(cwd), home]
        .into_iter()
        .flatten()
        .find_map(named);
    if known.is_some() {
        return Ok(known);
    }
    // Also a worktree of a repository that holds the workspace's folder, or
    // that was moved.
    let roots: Vec<String> = all.iter().map(|w| w.root_path.clone()).collect();
    let root = [Some(cwd), home]
        .into_iter()
        .flatten()
        .find_map(|folder| trusted_cwd::folder_of_worktree(&roots, folder));
    Ok(root.and_then(|r| all.into_iter().find(|w| w.root_path == r)))
}

/// The options for a chat that goes on from disk in `cwd`, by its
/// workspace's `defaults`: as the create route reads them, with the chat's
/// own model over the workspace's. The mode and the agent are the caller's.
pub fn resume_options(id: &str, cwd: &str, defaults: &Map<String, Value>) -> SessionOptions {
    let none = Map::new();
    let mut merged = create_options::merge_defaults(&none, defaults);
    own_model(&mut merged, id, cwd);
    let mut opts = create_options::from_create_body(&merged, &none);
    keep_saving(&mut opts, id);
    opts.resume = Some(id.to_owned());
    opts.cwd = Some(cwd.to_owned());
    opts
}

/// The chat's own pick, which the TS loses when its process ends (GF551).
pub fn own_model(merged: &mut Map<String, Value>, id: &str, cwd: &str) {
    let Some(model) = crate::session::picked_model(cwd, id) else {
        return;
    };
    // The CLI doesn't start with the two alike.
    if merged.get("fallbackModel") == Some(&json!(model)) {
        merged.remove("fallbackModel");
    }
    merged.insert("model".into(), json!(model));
}

/// "Ephemeral sessions" is for new chats: one with a transcript goes on
/// being saved (GF674).
pub fn keep_saving(opts: &mut SessionOptions, id: &str) {
    if opts.persist_session == Some(false) && sessions_store::transcript_file(id, None).is_some() {
        opts.persist_session = None;
    }
}
