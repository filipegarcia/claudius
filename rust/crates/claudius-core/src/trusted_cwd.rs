//! Which working directories a client may start a session in — port of
//! `lib/server/trusted-cwd.ts`, plus the fork-worktree lookup and the
//! `isCustomizationCwd` check `POST /api/sessions` needs (the customization
//! store itself is [`crate::customizations`]).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{customizations, fork_worktrees, node_path, sessions_store, workspaces};

const CACHE_TTL: Duration = Duration::from_secs(5);

/// `isCustomizationCwd` (`app/api/sessions/route.ts`): `<root>/<id>/src`.
pub fn is_customization_cwd(cwd: &str) -> bool {
    let root = customizations::customizations_root();
    let sep = std::path::MAIN_SEPARATOR;
    (cwd == root || cwd.starts_with(&format!("{root}{sep}"))) && cwd.ends_with(&format!("{sep}src"))
}

/// The `id`s of the stored customizations that are strings (an unreadable
/// store has none, as `listCustomizations().catch(() => [])`).
fn list_customization_ids() -> Vec<String> {
    customizations::list_customizations()
        .unwrap_or_default()
        .iter()
        .filter_map(|c| c.get("id")?.as_str().map(str::to_owned))
        .collect()
}

/// `forkWorktreeCwd(sessionId).catch(() => null)` → `(cwd, sourceCwd)` when
/// the fork's worktree still exists (`sourceCwd` is `None` when not a
/// string); an index that can't be read is none
/// ([`fork_worktrees::fork_worktree_cwd`], which also moves a corrupt index
/// aside, as the TS read does).
pub fn fork_worktree_cwd(session_id: &str) -> Option<(String, Option<String>)> {
    fork_worktrees::fork_worktree_cwd(session_id).ok().flatten()
}

/// `path.resolve(p)` against the process cwd ([`node_path::resolve`]).
fn resolve(p: &str) -> String {
    node_path::resolve(&[p])
}

/// The registered folders as they are stored, resolved, the server's own
/// first. Read from files under `~/.claude` only.
fn read_stored_roots() -> Vec<String> {
    let mut stored: Vec<String> = vec![resolve(".")];
    let add = |v: &mut Vec<String>, p: String| {
        if !v.contains(&p) {
            v.push(p);
        }
    };
    for ws in workspaces::list().unwrap_or_default() {
        if !claudius_agent::js::trim(&ws.root_path).is_empty() {
            add(&mut stored, resolve(&ws.root_path));
        }
        if let Some(dirs) = ws
            .default_value("additionalDirectories")
            .and_then(Value::as_array)
        {
            for d in dirs
                .iter()
                .filter_map(Value::as_str)
                .filter(|d| !claudius_agent::js::trim(d).is_empty())
            {
                add(&mut stored, resolve(d));
            }
        }
    }
    for id in list_customization_ids() {
        add(
            &mut stored,
            resolve(&customizations::customization_src_dir(&id)),
        );
    }
    stored
}

/// The registered folders, read again after 5 s or when `force`d. The read
/// is under the lock, so an older one can't replace a newer one, and nothing
/// that asks a workspace's folder may be: one that doesn't answer would hold
/// up the requests of all the others (GF887).
static ROOTS: Mutex<Option<(Vec<String>, Instant)>> = Mutex::new(None);

fn stored_roots(force: bool) -> Vec<String> {
    let mut g = ROOTS.lock().unwrap();
    if !force
        && let Some((r, at)) = g.as_ref()
        && at.elapsed() < CACHE_TTL
    {
        return r.clone();
    }
    let r = read_stored_roots();
    *g = Some((r.clone(), Instant::now()));
    r
}

/// `stored`, then the realpaths that aren't in it, as the TS lists them. It
/// asks every folder, so only what `stored` doesn't answer comes here.
fn with_realpaths(stored: Vec<String>) -> Vec<String> {
    let mut out = stored.clone();
    for d in &stored {
        claudius_agent::folder::test_hang(d.as_ref());
        if let Ok(real) = std::fs::canonicalize(d) {
            let real = real.display().to_string();
            if !out.contains(&real) {
                out.push(real);
            }
        }
    }
    out
}

/// `resolveTrustedCwd(input)` — a configured root, its realpath, or a git
/// worktree of one; `None` otherwise. Empty input → the first root. The
/// stored spelling, which the app's own requests use, is accepted without
/// asking any folder; the TS resolves every root first, to the same answer.
pub fn resolve_trusted_cwd(input: Option<&str>) -> Option<String> {
    let Some(input) = input.filter(|s| !claudius_agent::js::trim(s).is_empty()) else {
        return stored_roots(false).into_iter().next();
    };
    let wanted = resolve(input);
    if stored_roots(false).contains(&wanted) {
        return Some(wanted);
    }
    let fresh = stored_roots(true);
    if fresh.contains(&wanted) {
        return Some(wanted);
    }
    let roots = with_realpaths(fresh);
    if roots.contains(&wanted) || roots.iter().any(|r| has_worktree(r, &wanted)) {
        return Some(wanted);
    }
    None
}

/// Whether `wanted` is among `git worktree list`'s folders for `root`.
fn has_worktree(root: &str, wanted: &str) -> bool {
    sessions_store::git_worktrees(root)
        .iter()
        .any(|w| resolve(w) == wanted)
}

/// `projectConfigRootFor(cwd)` — the trusted root a worktree belongs to.
pub fn project_config_root_for(cwd: &str) -> Option<String> {
    if claudius_agent::js::trim(cwd).is_empty() {
        return None;
    }
    let wanted = resolve(cwd);
    let stored = stored_roots(false);
    if stored.contains(&wanted) {
        return None;
    }
    let roots = with_realpaths(stored);
    if roots.contains(&wanted) {
        return None;
    }
    roots.into_iter().find(|root| has_worktree(root, &wanted))
}
