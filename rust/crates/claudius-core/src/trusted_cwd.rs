//! Which working directories a client may start a session in — port of
//! `lib/server/trusted-cwd.ts`, plus the fork-worktree lookup and the
//! `isCustomizationCwd` check `POST /api/sessions` needs (the customization
//! store itself is [`crate::customizations`]).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use claudius_agent::folder;
use serde_json::Value;

use crate::{customizations, fork_worktrees, node_path, sessions_list, workspaces};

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
    let accepted = || ACCEPTED.lock().unwrap_or_else(PoisonError::into_inner);
    let known = accepted().get(&wanted).cloned();
    if let Some((stored, at)) = known
        && at.elapsed() < CACHE_TTL
        && stored_roots(false).contains(&stored)
    {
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
        .or_else(|| root_of_worktree(&roots, &wanted).0)?;
    // The folders may have taken a while: only if it is still registered.
    if !stored_roots(false).contains(&root.stored) {
        return None;
    }
    let mut kept = accepted();
    kept.retain(|_, (_, at)| at.elapsed() < CACHE_TTL);
    kept.insert(wanted.clone(), (root.stored.clone(), Instant::now()));
    Some(wanted)
}

/// [`resolve_trusted_cwd`] for an async caller.
pub async fn trust(input: Option<&str>) -> Option<String> {
    let input = input.map(str::to_owned);
    crate::off_workers(move || resolve_trusted_cwd(input.as_deref())).await
}

/// The worktrees of a root, and when git listed them. `None`: it didn't
/// answer.
type Listed = Option<(Option<Vec<String>>, Instant)>;

/// Each root's list, kept for [`CACHE_TTL`]. A list is read under its own
/// lock, so that whoever asks meanwhile gets the same one.
static WORKTREES: LazyLock<Mutex<HashMap<String, Arc<Mutex<Listed>>>>> =
    LazyLock::new(Default::default);

/// Whether `wanted` is a worktree of `root`, by a list that was read at
/// `since` or later; `None` when git doesn't say.
fn has_worktree(root: &str, wanted: &str, since: Option<Instant>) -> Option<bool> {
    let list = {
        let mut all = WORKTREES.lock().unwrap_or_else(PoisonError::into_inner);
        all.entry(root.to_owned()).or_default().clone()
    };
    let mut list = list.lock().unwrap_or_else(PoisonError::into_inner);
    let good = |at: &Instant| since.map_or(at.elapsed() < CACHE_TTL, |since| *at >= since);
    if !matches!(&*list, Some((_, at)) if good(at)) {
        // Only what is known already was asked for.
        since?;
        let read = sessions_list::worktrees_as_listed(root).ok();
        let paths = read.map(|all| all.iter().map(|w| resolve(w)).collect());
        *list = Some((paths, Instant::now()));
    }
    let paths = list.as_ref()?.0.as_ref()?;
    Some(paths.iter().any(|w| w == wanted))
}

/// The one of `roots` that has the worktree `wanted`, and whether git said so
/// of each. A list up to 5 s old is enough to find it, and never to say that
/// it isn't there: it may be new.
fn root_of_worktree<'a>(roots: &'a [Root], wanted: &str) -> (Option<&'a Root>, Vec<String>) {
    let since = Instant::now();
    let mut silent = Vec::new();
    for since in [None, Some(since)] {
        for root in roots {
            match has_worktree(&root.path, wanted, since) {
                Some(true) => return (Some(root), vec![]),
                None if since.is_some() => silent.push(root.stored.clone()),
                _ => {}
            }
        }
    }
    (None, silent)
}

/// The folders accepted in the last 5 s, each with the registered folder it
/// was accepted for. No refusal is kept.
static ACCEPTED: LazyLock<Mutex<HashMap<String, (String, Instant)>>> =
    LazyLock::new(Default::default);

/// The one of `folders` that has the worktree `cwd`, as it is given. It
/// blocks as [`resolve_trusted_cwd`] does.
pub fn folder_of_worktree(folders: &[String], cwd: &str) -> Option<String> {
    let roots = with_realpaths(folders, folder::ALIAS).known;
    let names = with_real_name(resolve(cwd));
    let root = names.iter().find_map(|n| root_of_worktree(&roots, n).0)?;
    Some(root.stored.clone())
}

/// A worktree's path, then its real one if that is another: git can list it
/// by that, and `~/.claude`, where the forks' are, can be a link (GF812).
fn with_real_name(path: String) -> Vec<String> {
    let mut names = vec![path];
    for real in folder::real_paths(&names, folder::ALIAS)
        .into_iter()
        .flatten()
    {
        let real = real.display().to_string();
        if !names.contains(&real) {
            names.push(real);
        }
    }
    names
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
    let mut unsaid = Vec::new();
    if ask.contains(&wanted) {
        return Ok(None);
    }
    let names = with_real_name(wanted);
    for limit in [folder::ALIAS, folder::ANSWER] {
        let roots = with_realpaths(&ask, limit);
        if roots.known.iter().any(|r| names.contains(&r.path)) {
            return Ok(None);
        }
        for name in &names {
            let (root, silent) = root_of_worktree(&roots.known, name);
            if let Some(root) = root {
                return Ok(Some(root.path.clone()));
            }
            unsaid.extend(silent);
        }
        ask = roots.silent;
        if ask.is_empty() {
            break;
        }
    }
    unsaid.extend(ask);
    unsaid.into_iter().next().map_or(Ok(None), Err)
}
