//! Which working directories a client may start a session in — port of
//! `lib/server/trusted-cwd.ts`, plus the fork-worktree lookup and the
//! `isCustomizationCwd` check `POST /api/sessions` needs (the customization
//! store itself is [`crate::customizations`]).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use claudius_agent::folder;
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
/// is under the lock, so an older one can't replace a newer one. No
/// workspace folder may be asked under it (GF887).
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

/// One spelling of a registered folder.
struct Root {
    path: String,
    /// The folder as registered.
    stored: String,
}

/// The registered folders in both spellings, as far as they answered.
struct Roots {
    known: Vec<Root>,
    /// The ones that didn't answer. Their realpath and worktrees aren't
    /// known, and nothing may be run in them.
    silent: Vec<String>,
}

/// `stored`, then the realpaths that aren't in it, as the TS lists them,
/// each folder asked for `limit` at most.
fn with_realpaths(stored: &[String], limit: Duration) -> Roots {
    let (mut known, mut silent, mut real) = (Vec::new(), Vec::new(), Vec::<Root>::new());
    for (dir, asked) in stored.iter().zip(folder::real_paths(stored, limit)) {
        let root = |path: String| Root {
            path,
            stored: dir.clone(),
        };
        match asked {
            Err(e) if folder::is_silent(&e) => {
                silent.push(dir.clone());
                continue;
            }
            Err(_) => {}
            Ok(path) => {
                let path = path.display().to_string();
                if !stored.contains(&path) && !real.iter().any(|r| r.path == path) {
                    real.push(root(path));
                }
            }
        }
        known.push(root(dir.clone()));
    }
    known.append(&mut real);
    Roots { known, silent }
}

/// `resolveTrustedCwd(input)` — a configured root, its realpath, or a git
/// worktree of one; `None` otherwise. Empty input → the first root. A root
/// named as it is stored is accepted without asking any folder, where the
/// TS resolves every root first, to the same answer. For any other path the
/// roots are asked for their realpath, [`folder::ALIAS`] at most; of one
/// that doesn't answer, only the stored spelling is accepted. It blocks.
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
    let roots = with_realpaths(&fresh, folder::ALIAS).known;
    let root = roots
        .iter()
        .find(|r| r.path == wanted)
        .or_else(|| roots.iter().find(|r| has_worktree(&r.path, &wanted)))?;
    // The folders may have taken a while: only if it is still registered.
    stored_roots(false).contains(&root.stored).then_some(wanted)
}

/// [`resolve_trusted_cwd`] for an async caller.
pub async fn trust(input: Option<&str>) -> Option<String> {
    let input = input.map(str::to_owned);
    crate::off_workers(move || resolve_trusted_cwd(input.as_deref())).await
}

/// Whether `wanted` is among `git worktree list`'s folders for `root`.
fn has_worktree(root: &str, wanted: &str) -> bool {
    sessions_store::git_worktrees(root)
        .iter()
        .any(|w| resolve(w) == wanted)
}

/// `projectConfigRootFor(cwd)` — the trusted root a worktree belongs to.
/// `Err` is a root that doesn't answer when no other one has `cwd`: it may
/// be a worktree of that root, and then mustn't run on the settings and
/// hooks its own branch carries. The TS waits for the root.
///
/// It blocks: up to [`folder::ALIAS`], and up to [`folder::ANSWER`] for the
/// roots the answer turns out to depend on.
pub fn project_config_root_for(cwd: &str) -> Result<Option<String>, String> {
    if claudius_agent::js::trim(cwd).is_empty() {
        return Ok(None);
    }
    let wanted = resolve(cwd);
    let mut ask = stored_roots(false);
    if ask.contains(&wanted) {
        return Ok(None);
    }
    for limit in [folder::ALIAS, folder::ANSWER] {
        let roots = with_realpaths(&ask, limit);
        if roots.known.iter().any(|r| r.path == wanted) {
            return Ok(None);
        }
        let mut known = roots.known.into_iter();
        if let Some(root) = known.find(|r| has_worktree(&r.path, &wanted)) {
            return Ok(Some(root.path));
        }
        ask = roots.silent;
        if ask.is_empty() {
            return Ok(None);
        }
    }
    Err(ask.swap_remove(0))
}
