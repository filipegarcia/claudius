//! The workspace a chat belongs to, and the options its defaults give a
//! session, the same for every way a chat starts.

use claudius_agent::folder;
use serde_json::{Map, Value, json};

use crate::same_folder::Spellings;
use crate::session::{SessionOptions, create_options};
use crate::workspaces::{self, Workspace};
use crate::{sessions_db, sessions_list, sessions_store, trusted_cwd};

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

/// The key of a session's state bag for the workspace it was started in.
const WORKSPACE_ID: &str = "workspaceId";

/// The workspaces that have the folder `root`, under any spelling, in the
/// list's order. It can block, a second for a folder that doesn't answer.
fn on_folder(root: &str) -> Vec<Workspace> {
    let all = workspaces::list().unwrap_or_default();
    if all.len() < 2 {
        return all;
    }
    let roots: Vec<String> = all.iter().map(|w| w.root_path.clone()).collect();
    let asked = || folder::real_paths_at_a_glance(&roots);
    let real: Vec<String> = crate::blocking::wait(asked)
        .into_iter()
        .zip(&roots)
        .map(|(real, stored)| match real {
            Ok(path) => sessions_list::ke(&path.to_string_lossy()),
            Err(_) => stored.clone(),
        })
        .collect();
    let Some(wanted) = roots.iter().position(|r| r == root) else {
        return Vec::new();
    };
    let wanted = real[wanted].clone();
    let found = all.into_iter().zip(real);
    found
        .filter(|(_, r)| *r == wanted)
        .map(|(w, _)| w)
        .collect()
}

/// Which workspace a chat belongs to when several have the folder of
/// `found`: the one it was started in (`chat`: its id and folder), else the
/// first of `asked` (the request's own, the window's) that has the folder,
/// else a restricted one. It can block.
pub fn one_of_folder(
    found: Workspace,
    chat: Option<(&str, &str)>,
    asked: &[Option<&str>],
) -> Workspace {
    let same = on_folder(&found.root_path);
    if same.len() < 2 {
        return found;
    }
    let started_in = chat.and_then(|(id, cwd)| {
        let state = sessions_db::get_session_state(cwd, id);
        Some(state.get(WORKSPACE_ID)?.as_str()?.to_owned())
    });
    let named = [started_in.as_deref()]
        .into_iter()
        .chain(asked.iter().copied());
    for id in named.flatten() {
        if let Some(w) = same.iter().find(|w| w.id == id) {
            return w.clone();
        }
    }
    let restricted = |w: &&Workspace| w.default_value("restrictedMode") == Some(&json!(true));
    same.iter().find(restricted).cloned().unwrap_or(found)
}

/// Records the workspace `id` was started in, where its folder alone doesn't
/// say it. It can block.
pub fn remember(id: &str, cwd: &str, workspace: &Workspace) {
    if on_folder(&workspace.root_path).len() < 2 {
        return;
    }
    let patch = Map::from_iter([(WORKSPACE_ID.to_owned(), json!(workspace.id))]);
    if let Err(e) = sessions_db::merge_session_state(cwd, id, patch) {
        tracing::warn!("the workspace of chat {id} wasn't saved: {e}");
    }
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
