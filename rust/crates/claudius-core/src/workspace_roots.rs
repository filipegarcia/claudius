//! `lib/server/workspace-roots.ts`: the root directories the Files browser
//! shows for a workspace (`listWorkspaceRoots`) and the `?root=` selector
//! lookup (`resolveWorkspaceRoot`) behind `GET /api/workspaces/:id/roots`
//! and `POST …/reveal` (and the files routes, D03).
//!
//! A workspace is the store entry as JSON ([`crate::workspaces::get_raw`]),
//! so its fields have whatever type the file holds. The roots are
//! `primary` (`resolve(ws.rootPath)`), then each non-blank string of the
//! workspace's `defaults.additionalDirectories` (`path.resolve`d against the
//! process cwd), then of the project `settings.json` and local
//! `settings.local.json`'s `permissions.additionalDirectories` (relative
//! entries resolved against `primary`), deduped (the first source wins),
//! with ids `extra:<hash of the path>`. The TS numbers them by position, so a
//! page left open would save into another folder once an earlier one is
//! removed (GF497); a position still resolves ([`find_root`]). Replayed
//! against the TS through the routes: `claudius-server/tests/workspace_roots.rs`
//! (`roots` and `reveal`, D02) and `workspaces.rs` (D01's `roots` requests).
//!
//! CC 2.1.352's repos (`listWorkspaceRepos`, behind `GET …/git/repos`,
//! R14z3) and the `?repo=<id>` lookup on `git/status` / `git/diff`
//! (`resolveWorkspaceRepo`, R14t4) sit below, built over the same
//! [`list_workspace_roots`].

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::bail;
use futures::future::join_all;
use serde_json::{Value, json};

use crate::js_string::{self, lossy};
use crate::{
    collate, customizations, git, node_fs, node_path, outside_files, paths, project_grants,
    real_place, sessions_list, workspaces,
};

/// Where a root came from (`WorkspaceRoot.source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootSource {
    /// `ws.rootPath` (or a customization's mirror).
    Primary,
    /// The workspace's `defaults.additionalDirectories`.
    Workspace,
    /// The project-scope `settings.json`'s `permissions.additionalDirectories`.
    Settings,
    /// The local-scope `.claude/settings.local.json`'s `permissions.additionalDirectories`.
    LocalSettings,
}

impl RootSource {
    pub fn as_str(self) -> &'static str {
        match self {
            RootSource::Primary => "primary",
            RootSource::Workspace => "workspace",
            RootSource::Settings => "settings",
            RootSource::LocalSettings => "local-settings",
        }
    }
}

/// One `WorkspaceRoot`: `id` is `primary` or [`extra_id`], `abs_path` the
/// resolved path (lone surrogates as [`js_string`] stand-ins).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceRoot {
    pub id: String,
    pub abs_path: String,
    pub source: RootSource,
}

impl WorkspaceRoot {
    /// `{id, absPath, source}`, the TS object in its key order.
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "absPath": self.abs_path, "source": self.source.as_str()})
    }
}

/// An additional root's id, the same wherever it stands in the list.
pub fn extra_id(abs_path: &str) -> String {
    let hash = crate::save_guard::text_hash(abs_path);
    format!("extra:{}", &hash[..12])
}

/// The root `id` names: by its id, or by the TS's `extra:<n>`, the n-th
/// additional one (an address or a last-opened file from before).
pub fn find_root(roots: Vec<WorkspaceRoot>, id: &str) -> Option<WorkspaceRoot> {
    let at = roots.iter().position(|r| r.id == id).or_else(|| {
        let n = id.strip_prefix("extra:")?;
        let i: usize = n.parse().ok()?;
        (i.to_string() == n).then_some(i.checked_add(1)?)
    })?;
    roots.into_iter().nth(at)
}

/// `listWorkspaceRoots(ws)`. A `rootPath` that isn't a string throws
/// (`path.resolve`'s TypeError), and so does a workspace list that isn't
/// iterable: `defaults.additionalDirectories` is walked when it is an
/// array, or a string's code points, and anything else but `null` throws.
/// The settings lists (`.claude/settings.json`, then
/// `.claude/settings.local.json`) count only as arrays, resolve relative
/// entries against `primary`, and any failure reading either file (no file
/// is `{}`; a directory, bad JSON, a `null` file, a primary `"/"` or one
/// with a NUL that `assertWithin` rejects) just skips that file without
/// dropping the other.
pub fn list_workspace_roots(ws: &Value) -> anyhow::Result<Vec<WorkspaceRoot>> {
    let Some(root_path) = ws.get("rootPath").and_then(Value::as_str) else {
        bail!("The \"paths[0]\" argument must be of type string");
    };
    let primary = node_path::resolve(&[root_path]);
    let mut out = vec![WorkspaceRoot {
        id: "primary".into(),
        abs_path: primary.clone(),
        source: RootSource::Primary,
    }];
    let mut seen = HashSet::new();
    seen.insert(primary.clone());
    let mut add = |raw: &Value,
                   resolve_base: Option<&str>,
                   source: RootSource,
                   out: &mut Vec<WorkspaceRoot>| {
        // `typeof raw !== "string" || !raw.trim()`.
        let Some(raw) = raw
            .as_str()
            .filter(|s| !claudius_agent::js::trim(s).is_empty())
        else {
            return;
        };
        let abs = match resolve_base {
            Some(base) => node_path::resolve(&[base, raw]),
            None => node_path::resolve(&[raw]),
        };
        if !seen.insert(abs.clone()) {
            return;
        }
        out.push(WorkspaceRoot {
            id: extra_id(&abs),
            abs_path: abs,
            source,
        });
    };
    // `ws.defaults?.additionalDirectories ?? []`: only an object has the
    // key (a string, array or number default reads `undefined`).
    let from_workspace = match ws.get("defaults") {
        Some(Value::Object(d)) => d.get("additionalDirectories").filter(|v| !v.is_null()),
        _ => None,
    };
    match from_workspace {
        None => {}
        Some(Value::Array(items)) => {
            for raw in items {
                add(raw, None, RootSource::Workspace, &mut out);
            }
        }
        Some(Value::String(s)) => {
            for raw in js_string::code_points(s) {
                add(&Value::String(raw), None, RootSource::Workspace, &mut out);
            }
        }
        Some(_) => bail!("fromWorkspace is not iterable"),
    }
    // Project-scope settings.json (what `/add-dir` writes), then local-scope
    // settings.local.json. Local comes last so existing `extra:<n>` ids stay
    // put. Each file is read on its own: a malformed or missing one is skipped
    // without dropping the roots the other file contributes.
    for (rel, source) in [
        (".claude/settings.json", RootSource::Settings),
        (".claude/settings.local.json", RootSource::LocalSettings),
    ] {
        for raw in &agreed(&primary, rel, settings_additional_dirs(&primary, rel)) {
            add(raw, Some(&primary), source, &mut out);
        }
    }
    Ok(out)
}

/// Those of `dirs`, the project's own list in `rel`, that someone here agreed
/// to. Claude Code doesn't use a project's list before its folder is trusted
/// (GF465). One inside the project needs no answer, and a
/// file that isn't in the repository was written here.
fn agreed(primary: &str, rel: &str, dirs: Vec<Value>) -> Vec<Value> {
    let outside = |raw: &str| {
        let abs = node_path::resolve(&[primary, raw]);
        real_place::outside(&[primary], &abs, real_place::Change::Content).is_some()
            || !format!("{abs}/").starts_with(&format!("{}/", primary.trim_end_matches('/')))
    };
    let mut all = None;
    dirs.into_iter()
        .filter(|raw| {
            let Some(raw) = raw.as_str().filter(|r| outside(r)) else {
                return true;
            };
            if project_grants::has_folder(primary, raw) {
                return true;
            }
            let agreed = *all.get_or_insert_with(|| {
                let home = paths::home_dir().to_string_lossy().into_owned();
                outside_files::trusted(&home, primary)
                    || !in_repository(&node_path::resolve(&[primary, rel]))
            });
            if !agreed {
                tracing::debug!(target: crate::log::API,
                    "[workspace-roots] {raw}, from {rel} of {primary}, isn't opened: add it with /add-dir");
            }
            agreed
        })
        .collect()
}

/// [`sessions_list::is_tracked`], asked again after 5 s.
fn in_repository(file: &str) -> bool {
    static ASKED: LazyLock<Mutex<HashMap<String, (bool, Instant)>>> =
        LazyLock::new(Default::default);
    let asked = || ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    let known = asked().get(file).copied();
    if let Some((tracked, at)) = known
        && at.elapsed() < Duration::from_secs(5)
    {
        return tracked;
    }
    let tracked = sessions_list::is_tracked(file);
    asked().insert(file.to_owned(), (tracked, Instant::now()));
    tracked
}

/// `(await readSettings(scope, primary)).permissions?.additionalDirectories`
/// when it is an array; none where it isn't or the TS `try` catches. The
/// file is parsed with [`js_string::parse`], so a lone-surrogate escape in
/// an entry stays the lone surrogate TS resolves (`settings::read_settings`
/// would make it U+FFFD).
fn settings_additional_dirs(primary: &str, rel_settings: &str) -> Vec<Value> {
    // `pathFor` → `assertWithin(primary, rel_settings)`.
    if primary.contains('\0') {
        return Vec::new();
    }
    let target = node_path::resolve(&[primary, rel_settings]);
    if !target.starts_with(&format!("{primary}/")) {
        return Vec::new();
    }
    let Ok(bytes) = node_fs::read(lossy(&target).as_ref()) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let Ok(settings) = js_string::parse(text) else {
        return Vec::new();
    };
    match settings
        .get("permissions")
        .and_then(|p| p.get("additionalDirectories"))
    {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

/// What `resolveWorkspaceRoot` resolves to: the workspace entry (`None` for
/// a customization) and the root the selector names.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedRoot {
    pub ws: Option<Value>,
    pub root: WorkspaceRoot,
}

/// `resolveWorkspaceRoot(workspaceId, selector)`. A missing or empty
/// selector is `primary`. A `cust_…` id is a customization: when
/// `getCustomization` finds it (any failure reading the index counts as
/// not found) only `primary` resolves, to `resolve(customizationSrcDir(id))`
/// (a `path.join`, so `..` in the id climbs). Otherwise the workspace's
/// roots are listed and the one with that id is picked. `Ok(None)` is TS's
/// `null` (the routes' 404); `Err` is what TS lets throw (the store's
/// errors, [`list_workspace_roots`]'s TypeErrors).
pub fn resolve_workspace_root(
    workspace_id: &str,
    selector: Option<&str>,
) -> anyhow::Result<Option<ResolvedRoot>> {
    let id = selector.filter(|s| !s.is_empty()).unwrap_or("primary");
    if workspace_id.starts_with("cust_") {
        if !matches!(customizations::get_customization(workspace_id), Ok(Some(_))) {
            return Ok(None);
        }
        if id != "primary" {
            return Ok(None);
        }
        let src = customizations::customization_src_dir(workspace_id);
        return Ok(Some(ResolvedRoot {
            ws: None,
            root: WorkspaceRoot {
                id: "primary".into(),
                abs_path: node_path::resolve(&[&src]),
                source: RootSource::Primary,
            },
        }));
    }
    let Some(ws) = workspaces::get_raw(workspace_id)? else {
        return Ok(None);
    };
    let roots = list_workspace_roots(&ws)?;
    Ok(find_root(roots, id).map(|root| ResolvedRoot { ws: Some(ws), root }))
}

// ─── CC 2.1.352: workspace git repos (`GET /api/workspaces/[id]/git/repos`) ──

/// Cap on nested repos surfaced for a multi-repo parent folder.
pub const MAX_NESTED_REPOS: usize = 20;
/// Cap on child directories probed for a `.git` (bounds a huge parent dir).
const MAX_NESTED_PROBES: usize = 500;

/// Where a [`WorkspaceRepo`] came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoSource {
    Primary,
    Workspace,
    Settings,
    LocalSettings,
    Nested,
}

impl RepoSource {
    pub fn as_str(self) -> &'static str {
        match self {
            RepoSource::Primary => "primary",
            RepoSource::Workspace => "workspace",
            RepoSource::Settings => "settings",
            RepoSource::LocalSettings => "local-settings",
            RepoSource::Nested => "nested",
        }
    }
}

impl From<RootSource> for RepoSource {
    fn from(source: RootSource) -> Self {
        match source {
            RootSource::Primary => RepoSource::Primary,
            RootSource::Workspace => RepoSource::Workspace,
            RootSource::Settings => RepoSource::Settings,
            RootSource::LocalSettings => RepoSource::LocalSettings,
        }
    }
}

/// One git work tree visible to a workspace session (`WorkspaceRepo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceRepo {
    pub id: String,
    pub label: String,
    pub source: RepoSource,
    /// Absolute git toplevel. Never sent to the client.
    pub abs_path: String,
}

impl WorkspaceRepo {
    /// `toPublicRepo`: `{ id, label, source }` — `abs_path` is stripped.
    pub fn to_public_json(&self) -> Value {
        json!({
            "id": self.id,
            "label": self.label,
            "source": self.source.as_str(),
        })
    }
}

/// `nestedRepoDirs(parent)`: the immediate child directories holding a
/// `.git` entry, in name order. Lazy like the TS generator, so a per-id
/// lookup ([`resolve_repo_by_id`]) stops probing once it has its repo;
/// yields at most [`MAX_NESTED_REPOS`].
fn nested_repo_dirs(parent: &str) -> impl Iterator<Item = String> + '_ {
    let mut names: Vec<String> = match std::fs::read_dir(lossy(parent).as_ref()) {
        Ok(rd) => rd
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.'))
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort_by(|a, b| collate::locale_compare(a, b));
    names.truncate(MAX_NESTED_PROBES);
    names
        .into_iter()
        .map(move |name| node_path::resolve(&[parent, &name]))
        .filter(|child| std::fs::metadata(Path::new(lossy(child).as_ref()).join(".git")).is_ok())
        .take(MAX_NESTED_REPOS)
}

/// `repoIdForRoot`: the root at `index` of the list → `root:<n>`, so an
/// additional root's repo keeps the root's index.
fn repo_id_for_root(index: usize) -> String {
    match index {
        0 => "primary".to_owned(),
        n => format!("root:{}", n - 1),
    }
}

fn make_repo(id: String, source: RepoSource, top: &str) -> WorkspaceRepo {
    let abs = node_path::resolve(&[top]);
    let base = node_path::basename(&abs);
    let label = if base.is_empty() { abs.clone() } else { base };
    WorkspaceRepo {
        id,
        label,
        source,
        abs_path: abs,
    }
}

/// `listWorkspaceRepos(ws)`: distinct git work trees for `ws` (primary or
/// immediate nested child repos, plus additional roots' repos), deduped by
/// toplevel and disambiguated by parent folder name on label collisions.
pub async fn list_workspace_repos(ws: &Value) -> anyhow::Result<Vec<WorkspaceRepo>> {
    let roots = list_workspace_roots(ws)?;
    let tops: Vec<Option<String>> =
        join_all(roots.iter().map(|r| git::get_repo_root(&r.abs_path))).await;

    let mut out: Vec<WorkspaceRepo> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |id: String, source: RepoSource, top: &str| -> bool {
        let repo = make_repo(id, source, top);
        if seen.insert(repo.abs_path.clone()) {
            out.push(repo);
            true
        } else {
            false
        }
    };

    if let Some(primary_top) = tops[0].as_deref() {
        add("primary".into(), RepoSource::Primary, primary_top);
    } else {
        let dirs: Vec<String> = nested_repo_dirs(&roots[0].abs_path).collect();
        let nested_tops: Vec<Option<String>> =
            join_all(dirs.iter().map(|d| git::get_repo_root(d))).await;
        let mut n = 0usize;
        for top in nested_tops.into_iter().flatten() {
            if add(format!("nested:{n}"), RepoSource::Nested, &top) {
                n += 1;
            }
        }
    }

    for (i, (root, top)) in roots.iter().zip(tops.iter()).enumerate().skip(1) {
        let Some(top) = top.as_deref() else {
            continue;
        };
        add(repo_id_for_root(i), root.source.into(), top);
    }

    // Disambiguate colliding labels by prefixing the parent folder name.
    let mut counts: HashMap<String, usize> = HashMap::new();
    for r in &out {
        *counts.entry(r.label.clone()).or_insert(0) += 1;
    }
    for r in &mut out {
        if counts.get(&r.label).copied().unwrap_or(0) > 1 {
            let parent = node_path::basename(&node_path::dirname(&r.abs_path));
            r.label = format!("{parent}{}{}", std::path::MAIN_SEPARATOR, r.label);
        }
    }

    Ok(out)
}

/// `NESTED_ID` (`/^nested:(0|[1-9]\d*)$/`) and the `MAX_NESTED_REPOS`
/// bound, by hand: the index of a `nested:<n>` id whose `<n>` is a
/// canonical ASCII decimal (no sign, no leading zero) below the cap, else
/// `None`. Only the digits are read, never a path.
fn nested_index(id: &str) -> Option<usize> {
    let digits = id.strip_prefix("nested:")?;
    let canonical = digits == "0"
        || (digits.starts_with(|c: char| matches!(c, '1'..='9'))
            && digits.bytes().all(|b| b.is_ascii_digit()));
    if !canonical {
        return None;
    }
    // An index past `usize` is past the cap too (`Number(m[1]) >= 20`).
    digits
        .parse::<usize>()
        .ok()
        .filter(|&n| n < MAX_NESTED_REPOS)
}

/// `resolveRepoById(ws, id)`: one repo id resolved without building the
/// whole list, running only the git calls that id needs.
///
/// * `primary` → the workspace folder's toplevel.
/// * `root:<n>` → matched against the ids built from the server's own
///   root list ([`list_workspace_roots`], so they are the ids `GET
///   git/repos` hands out), then that root's toplevel. A `root:<n>` the
///   list folded into an earlier tab still resolves, to the same toplevel.
/// * `nested:<n>` → only when the workspace folder isn't a repo: its child
///   repos in order ([`nested_repo_dirs`]), a `.git` git rejects or a
///   repeated toplevel taking no index, as in [`list_workspace_repos`].
///
/// Anything else is `None`. A `rootPath` that isn't a string throws
/// (`path.resolve`'s TypeError), whatever the id.
async fn resolve_repo_by_id(ws: &Value, id: &str) -> anyhow::Result<Option<WorkspaceRepo>> {
    let Some(root_path) = ws.get("rootPath").and_then(Value::as_str) else {
        bail!("The \"paths[0]\" argument must be of type string");
    };
    let primary = node_path::resolve(&[root_path]);
    if id == "primary" {
        let top = git::get_repo_root(&primary).await;
        return Ok(top.map(|top| make_repo("primary".into(), RepoSource::Primary, &top)));
    }
    if id.starts_with("root:") {
        // The request value is only ever compared, never parsed.
        let roots = list_workspace_roots(ws)?;
        let Some((_, root)) = roots
            .iter()
            .enumerate()
            .skip(1)
            .find(|(i, _)| repo_id_for_root(*i) == id)
        else {
            return Ok(None);
        };
        let top = git::get_repo_root(&root.abs_path).await;
        return Ok(top.map(|top| make_repo(id.to_owned(), root.source.into(), &top)));
    }
    let Some(want) = nested_index(id) else {
        return Ok(None);
    };
    if git::get_repo_root(&primary).await.is_some() {
        return Ok(None);
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut n = 0usize;
    for dir in nested_repo_dirs(&primary) {
        let Some(top) = git::get_repo_root(&dir).await else {
            continue;
        };
        let abs = node_path::resolve(&[&top]);
        if !seen.insert(abs.clone()) {
            continue;
        }
        if n == want {
            return Ok(Some(make_repo(id.to_owned(), RepoSource::Nested, &abs)));
        }
        n += 1;
    }
    Ok(None)
}

/// What `resolveWorkspaceRepo` resolves to: the workspace entry (`None` for
/// a customization) and the repo (`None` only when no selector was given
/// and there is no repo at all).
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedRepo {
    pub ws: Option<Value>,
    pub repo: Option<WorkspaceRepo>,
}

/// `resolveWorkspaceRepo(workspaceId, selector)` (CC 2.1.352): a `?repo=`
/// selector to its git toplevel. A missing or empty selector picks the
/// default, `listWorkspaceRepos(ws)[0]` (`repo: None` when there is none);
/// any other is resolved on its own by [`resolve_repo_by_id`]. A `cust_…`
/// id is single-root: when `getCustomization` finds it (a failure reading
/// the index counts as not found), only `primary` resolves, to the
/// toplevel of `resolve(customizationSrcDir(id))`. `Ok(None)` is TS's
/// `null` (an unknown workspace, customization or selector: the routes'
/// 404); `Err` is what TS lets throw (the workspace store's errors, the
/// root list's TypeErrors).
pub async fn resolve_workspace_repo(
    workspace_id: &str,
    selector: Option<&str>,
) -> anyhow::Result<Option<ResolvedRepo>> {
    let selector = selector.filter(|s| !s.is_empty());
    if workspace_id.starts_with("cust_") {
        if !matches!(customizations::get_customization(workspace_id), Ok(Some(_))) {
            return Ok(None);
        }
        if selector.is_some_and(|s| s != "primary") {
            return Ok(None);
        }
        let src = node_path::resolve(&[&customizations::customization_src_dir(workspace_id)]);
        let repo = git::get_repo_root(&src).await.map(|top| WorkspaceRepo {
            id: "primary".into(),
            label: node_path::basename(&top),
            source: RepoSource::Primary,
            abs_path: node_path::resolve(&[&top]),
        });
        return Ok(Some(ResolvedRepo { ws: None, repo }));
    }
    let Some(ws) = workspaces::get_raw(workspace_id)? else {
        return Ok(None);
    };
    let Some(selector) = selector else {
        let repo = list_workspace_repos(&ws).await?.into_iter().next();
        return Ok(Some(ResolvedRepo { ws: Some(ws), repo }));
    };
    Ok(resolve_repo_by_id(&ws, selector)
        .await?
        .map(|repo| ResolvedRepo {
            ws: Some(ws),
            repo: Some(repo),
        }))
}

#[cfg(test)]
mod repos_tests {
    use super::*;
    use std::process::Command;

    fn git_init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let st = Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir)
            .status()
            .expect("git init");
        assert!(st.success());
    }

    #[tokio::test]
    async fn primary_and_additional_repos_dedup_and_disambiguate() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let repo_a = root.join("a/app");
        let repo_b = root.join("b/app");
        let non_repo = root.join("plain");
        let sub_in_a = repo_a.join("sub");
        git_init(&repo_a);
        git_init(&repo_b);
        std::fs::create_dir_all(&non_repo).unwrap();
        std::fs::create_dir_all(&sub_in_a).unwrap();

        // Add repo_b via settings.local.json (relative path) and non_repo + sub_in_a via workspace defaults.
        std::fs::create_dir_all(repo_a.join(".claude")).unwrap();
        std::fs::write(
            repo_a.join(".claude/settings.local.json"),
            r#"{"permissions":{"additionalDirectories":["../../b/app"]}}"#,
        )
        .unwrap();

        let ws = json!({
            "rootPath": repo_a.to_str().unwrap(),
            "defaults": {
                "additionalDirectories": [
                    non_repo.to_str().unwrap(),
                    sub_in_a.to_str().unwrap(),
                ]
            }
        });
        let repos = list_workspace_repos(&ws).await.unwrap();
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].id, "primary");
        assert_eq!(repos[0].source, RepoSource::Primary);
        assert_eq!(repos[0].label, format!("a{}app", std::path::MAIN_SEPARATOR));
        // extra:0 is non_repo, extra:1 is sub_in_a (folded into primary), extra:2 is repo_b
        assert_eq!(repos[1].id, "root:2");
        assert_eq!(repos[1].source, RepoSource::LocalSettings);
        assert_eq!(repos[1].label, format!("b{}app", std::path::MAIN_SEPARATOR));
    }

    #[tokio::test]
    async fn nested_repos_when_primary_is_not_a_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        git_init(&root.join("beta"));
        git_init(&root.join("alpha"));
        git_init(&root.join(".hidden"));
        std::fs::create_dir_all(root.join("not-a-repo")).unwrap();

        let ws = json!({ "rootPath": root.to_str().unwrap() });
        let repos = list_workspace_repos(&ws).await.unwrap();
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].id, "nested:0");
        assert_eq!(repos[0].label, "alpha");
        assert_eq!(repos[0].source, RepoSource::Nested);
        assert_eq!(repos[1].id, "nested:1");
        assert_eq!(repos[1].label, "beta");
        assert_eq!(repos[1].source, RepoSource::Nested);
    }

    /// `listWorkspaceRepos` and the per-id lookup agree on every listed id
    /// (the TS unit spec's `expectListAndPerIdAgree`).
    async fn list_and_per_id_agree(ws: &Value) -> Vec<WorkspaceRepo> {
        let repos = list_workspace_repos(ws).await.unwrap();
        for r in &repos {
            let got = resolve_repo_by_id(ws, &r.id).await.unwrap();
            assert_eq!(
                got.map(|g| g.abs_path),
                Some(r.abs_path.clone()),
                "{}",
                r.id
            );
        }
        repos
    }

    async fn resolves(ws: &Value, id: &str) -> Option<WorkspaceRepo> {
        resolve_repo_by_id(ws, id).await.unwrap()
    }

    #[test]
    fn nested_index_is_the_nested_id_pattern_under_the_cap() {
        assert_eq!(nested_index("nested:0"), Some(0));
        assert_eq!(nested_index("nested:7"), Some(7));
        assert_eq!(nested_index("nested:19"), Some(19));
        for bad in [
            "nested:20",
            "nested:99999999999999999999999999",
            "nested:01",
            "nested:00",
            "nested:1e0",
            "nested:-1",
            "nested:+1",
            "nested:",
            "nested:1 ",
            "nested:1\n",
            "nested: 1",
            "nested:\u{0661}",
            " nested:1",
            "Nested:1",
            "nested",
            "root:0",
            "primary",
        ] {
            assert_eq!(nested_index(bad), None, "{bad:?}");
        }
    }

    #[tokio::test]
    async fn per_id_primary_and_root_match_the_list() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let proj = home.join("proj");
        let plain = home.join("plain");
        let a = home.join("lib-a");
        let b = home.join("lib-b");
        git_init(&proj);
        git_init(&a);
        git_init(&b);
        std::fs::create_dir_all(&plain).unwrap();
        let ws = json!({
            "rootPath": proj.to_str().unwrap(),
            // A non-repo root between repo roots keeps its index slot.
            "defaults": {"additionalDirectories": [
                a.to_str().unwrap(), plain.to_str().unwrap(), b.to_str().unwrap(),
            ]},
        });
        let repos = list_and_per_id_agree(&ws).await;
        let ids: Vec<&str> = repos.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["primary", "root:0", "root:2"]);

        let p = resolves(&ws, "primary").await.unwrap();
        assert_eq!((p.id.as_str(), p.source), ("primary", RepoSource::Primary));
        assert_eq!(p.abs_path, proj.to_str().unwrap());
        let r2 = resolves(&ws, "root:2").await.unwrap();
        assert_eq!(
            (r2.id.as_str(), r2.source),
            ("root:2", RepoSource::Workspace)
        );
        assert_eq!(
            (r2.label.as_str(), r2.abs_path.as_str()),
            ("lib-b", b.to_str().unwrap())
        );

        // The non-repo root, a missing index, nested ids (the primary IS a
        // repo) and anything that isn't a server-built id are unknown.
        for bad in [
            "root:1",
            "root:9",
            "root:",
            "root:02",
            "nested:0",
            "extra:0",
            "Primary",
            "../lib-a",
            a.to_str().unwrap(),
        ] {
            assert_eq!(resolves(&ws, bad).await, None, "{bad}");
        }
    }

    #[tokio::test]
    async fn per_id_root_folded_into_the_primary_still_resolves() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().canonicalize().unwrap().join("proj");
        let inside = proj.join("packages/core");
        git_init(&proj);
        std::fs::create_dir_all(&inside).unwrap();
        let ws = json!({
            "rootPath": proj.to_str().unwrap(),
            "defaults": {"additionalDirectories": [inside.to_str().unwrap()]},
        });
        let repos = list_and_per_id_agree(&ws).await;
        assert_eq!(repos.len(), 1);
        let r0 = resolves(&ws, "root:0").await.unwrap();
        assert_eq!(
            (r0.id.as_str(), r0.source),
            ("root:0", RepoSource::Workspace)
        );
        assert_eq!(r0.abs_path, proj.to_str().unwrap());
    }

    #[tokio::test]
    async fn per_id_nested_skips_a_broken_git_and_matches_the_list() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().canonicalize().unwrap().join("projects");
        git_init(&parent.join("a-api"));
        // A `.git` file that points nowhere: probed, but rev-parse rejects
        // it, so it takes no index in either the list or the lookup.
        std::fs::create_dir_all(parent.join("b-broken")).unwrap();
        std::fs::write(parent.join("b-broken/.git"), "gitdir: /nonexistent\n").unwrap();
        git_init(&parent.join("c-web"));
        git_init(&parent.join("d-docs"));
        let ws = json!({"rootPath": parent.to_str().unwrap()});
        let repos = list_and_per_id_agree(&ws).await;
        let ids: Vec<(&str, &str)> = repos
            .iter()
            .map(|r| (r.id.as_str(), r.label.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                ("nested:0", "a-api"),
                ("nested:1", "c-web"),
                ("nested:2", "d-docs")
            ]
        );
        let n1 = resolves(&ws, "nested:1").await.unwrap();
        assert_eq!(
            (n1.label.as_str(), n1.source),
            ("c-web", RepoSource::Nested)
        );
        assert_eq!(n1.abs_path, parent.join("c-web").to_str().unwrap());

        // `primary` isn't a repo here; out-of-range and non-canonical ids miss.
        for bad in [
            "primary",
            "nested:3",
            "nested:01",
            "nested:1e0",
            "nested:-1",
            "nested:",
            "root:",
            "root:0",
            "extra:0",
            "../a-api",
            "a-api",
        ] {
            assert_eq!(resolves(&ws, bad).await, None, "{bad}");
        }
    }

    #[tokio::test]
    async fn per_id_with_a_non_string_root_path_throws() {
        let ws = json!({"rootPath": 3});
        for id in ["primary", "root:0", "nested:0", "bogus"] {
            assert!(resolve_repo_by_id(&ws, id).await.is_err(), "{id}");
        }
    }
}

#[cfg(test)]
mod roots_tests {
    use super::*;

    #[test]
    fn local_settings_appended_last_and_deduped() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let proj = home.join("project");
        let a = home.join("a");
        let b = home.join("b");
        let c = home.join("c");
        let d = home.join("d");
        std::fs::create_dir_all(proj.join(".claude")).unwrap();
        std::fs::write(
            proj.join(".claude/settings.json"),
            json!({"permissions": {"additionalDirectories": [b.to_str().unwrap(), a.to_str().unwrap()]}})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            proj.join(".claude/settings.local.json"),
            json!({"permissions": {"additionalDirectories": [c.to_str().unwrap(), b.to_str().unwrap(), d.to_str().unwrap()]}})
                .to_string(),
        )
        .unwrap();

        let ws = json!({
            "rootPath": proj.to_str().unwrap(),
            "defaults": { "additionalDirectories": [a.to_str().unwrap()] }
        });
        let roots = list_workspace_roots(&ws).unwrap();
        let summary: Vec<(&str, &str, &str)> = roots
            .iter()
            .map(|r| (r.id.as_str(), r.source.as_str(), r.abs_path.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                ("primary", "primary", proj.to_str().unwrap()),
                (
                    extra_id(a.to_str().unwrap()).as_str(),
                    "workspace",
                    a.to_str().unwrap()
                ),
                (
                    extra_id(b.to_str().unwrap()).as_str(),
                    "settings",
                    b.to_str().unwrap()
                ),
                (
                    extra_id(c.to_str().unwrap()).as_str(),
                    "local-settings",
                    c.to_str().unwrap()
                ),
                (
                    extra_id(d.to_str().unwrap()).as_str(),
                    "local-settings",
                    d.to_str().unwrap()
                ),
            ]
        );
    }

    #[test]
    fn relative_settings_entries_resolve_against_primary() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let proj = home.join("project");
        std::fs::create_dir_all(proj.join(".claude")).unwrap();
        std::fs::write(
            proj.join(".claude/settings.json"),
            json!({"permissions": {"additionalDirectories": ["../shared-proj"]}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            proj.join(".claude/settings.local.json"),
            json!({"permissions": {"additionalDirectories": ["../shared-local"]}}).to_string(),
        )
        .unwrap();

        let ws = json!({ "rootPath": proj.to_str().unwrap() });
        let roots = list_workspace_roots(&ws).unwrap();
        assert_eq!(roots.len(), 3);
        assert_eq!(roots[1].source, RootSource::Settings);
        assert_eq!(
            roots[1].abs_path,
            home.join("shared-proj").to_str().unwrap()
        );
        assert_eq!(roots[2].source, RootSource::LocalSettings);
        assert_eq!(
            roots[2].abs_path,
            home.join("shared-local").to_str().unwrap()
        );
    }

    #[test]
    fn malformed_project_settings_does_not_drop_local_settings_and_bom_is_accepted() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let proj = home.join("project");
        let b = home.join("b");
        std::fs::create_dir_all(proj.join(".claude")).unwrap();
        std::fs::write(proj.join(".claude/settings.json"), "{ nope").unwrap();
        std::fs::write(
            proj.join(".claude/settings.local.json"),
            format!(
                "\u{FEFF}{}",
                json!({"permissions": {"additionalDirectories": [b.to_str().unwrap()]}})
            ),
        )
        .unwrap();

        let ws = json!({ "rootPath": proj.to_str().unwrap() });
        let roots = list_workspace_roots(&ws).unwrap();
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].source, RootSource::Primary);
        assert_eq!(roots[1].id, extra_id(b.to_str().unwrap()));
        assert_eq!(roots[1].source, RootSource::LocalSettings);
        assert_eq!(roots[1].abs_path, b.to_str().unwrap());
    }
}
