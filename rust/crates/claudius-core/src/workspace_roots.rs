//! `lib/server/workspace-roots.ts`: the root directories the Files browser
//! shows for a workspace (`listWorkspaceRoots`) and the `?root=` selector
//! lookup (`resolveWorkspaceRoot`) behind `GET /api/workspaces/:id/roots`
//! and `POST …/reveal` (and the files routes, D03).
//!
//! A workspace is the store entry as JSON ([`crate::workspaces::get_raw`]),
//! so its fields have whatever type the file holds. The roots are
//! `primary` (`resolve(ws.rootPath)`), then each non-blank string of the
//! workspace's `defaults.additionalDirectories`, then of the project
//! `settings.json`'s `permissions.additionalDirectories`, each
//! `path.resolve`d against the process cwd and deduped (the first source
//! wins), with ids `extra:<n>` by position. Replayed against the TS
//! through the routes: `claudius-server/tests/workspace_roots.rs` (`roots`
//! and `reveal`, D02) and `workspaces.rs` (D01's `roots` requests).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::bail;
use futures::future::join_all;
use serde_json::{Value, json};

use crate::js_string::{self, lossy};
use crate::{collate, customizations, git, node_path, workspaces};

/// Where a root came from (`WorkspaceRoot.source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootSource {
    /// `ws.rootPath` (or a customization's mirror).
    Primary,
    /// The workspace's `defaults.additionalDirectories`.
    Workspace,
    /// The project-scope `settings.json`'s `permissions.additionalDirectories`.
    Settings,
}

impl RootSource {
    pub fn as_str(self) -> &'static str {
        match self {
            RootSource::Primary => "primary",
            RootSource::Workspace => "workspace",
            RootSource::Settings => "settings",
        }
    }
}

/// One `WorkspaceRoot`: `id` is `primary` or `extra:<n>`, `abs_path` the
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

/// `listWorkspaceRoots(ws)`. A `rootPath` that isn't a string throws
/// (`path.resolve`'s TypeError), and so does a workspace list that isn't
/// iterable: `defaults.additionalDirectories` is walked when it is an
/// array, or a string's code points, and anything else but `null` throws.
/// The settings list counts only as an array, and any failure reading it
/// (no file is `{}`; a directory, bad JSON, a `null` file, a primary `"/"`
/// or one with a NUL that `assertWithin` rejects) just skips it.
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
    let mut seen = vec![primary.clone()];
    let mut add = |raw: &Value, source: RootSource, out: &mut Vec<WorkspaceRoot>| {
        // `typeof raw !== "string" || !raw.trim()`.
        let Some(raw) = raw
            .as_str()
            .filter(|s| !claudius_agent::js::trim(s).is_empty())
        else {
            return;
        };
        let abs = node_path::resolve(&[raw]);
        if seen.contains(&abs) {
            return;
        }
        seen.push(abs.clone());
        out.push(WorkspaceRoot {
            id: format!("extra:{}", out.len() - 1),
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
                add(raw, RootSource::Workspace, &mut out);
            }
        }
        Some(Value::String(s)) => {
            for raw in js_string::code_points(s) {
                add(&Value::String(raw), RootSource::Workspace, &mut out);
            }
        }
        Some(_) => bail!("fromWorkspace is not iterable"),
    }
    for raw in &project_additional_dirs(&primary) {
        add(raw, RootSource::Settings, &mut out);
    }
    Ok(out)
}

/// `(await readSettings("project", primary)).permissions?.additionalDirectories`
/// when it is an array; none where it isn't or the TS `try` catches. The
/// file is parsed with [`js_string::parse`], so a lone-surrogate escape in
/// an entry stays the lone surrogate TS resolves (`settings::read_settings`
/// would make it U+FFFD).
fn project_additional_dirs(primary: &str) -> Vec<Value> {
    // `pathFor` → `assertWithin(primary, ".claude/settings.json")`.
    if primary.contains('\0') {
        return Vec::new();
    }
    let target = node_path::resolve(&[primary, ".claude/settings.json"]);
    if !target.starts_with(&format!("{primary}/")) {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(lossy(&target).as_ref()) else {
        return Vec::new();
    };
    let Ok(settings) = js_string::parse(&String::from_utf8_lossy(&bytes)) else {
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
    Ok(roots
        .into_iter()
        .find(|r| r.id == id)
        .map(|root| ResolvedRoot { ws: Some(ws), root }))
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

fn settings_additional_dirs(primary: &str, rel_settings: &str) -> Vec<Value> {
    if primary.contains('\0') {
        return Vec::new();
    }
    let target = node_path::resolve(&[primary, rel_settings]);
    if !target.starts_with(&format!("{primary}/")) {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(lossy(&target).as_ref()) else {
        return Vec::new();
    };
    let Ok(settings) = js_string::parse(&String::from_utf8_lossy(&bytes)) else {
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

/// Roots list for repo discovery: primary → workspace defaults → project
/// settings (`.claude/settings.json`) → local settings
/// (`.claude/settings.local.json`), with relative settings entries resolved
/// against `primary`, matching main's `listWorkspaceRoots`.
fn list_roots_for_repos(ws: &Value) -> anyhow::Result<Vec<(String, String, RepoSource)>> {
    let Some(root_path) = ws.get("rootPath").and_then(Value::as_str) else {
        bail!("The \"paths[0]\" argument must be of type string");
    };
    let primary = node_path::resolve(&[root_path]);
    let mut out = vec![("primary".to_owned(), primary.clone(), RepoSource::Primary)];
    let mut seen = HashSet::new();
    seen.insert(primary.clone());

    let mut add = |raw: &Value, resolve_base: Option<&str>, source: RepoSource| {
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
        let id = format!("extra:{}", out.len() - 1);
        out.push((id, abs, source));
    };

    let from_workspace = match ws.get("defaults") {
        Some(Value::Object(d)) => d.get("additionalDirectories").filter(|v| !v.is_null()),
        _ => None,
    };
    match from_workspace {
        None => {}
        Some(Value::Array(items)) => {
            for raw in items {
                add(raw, None, RepoSource::Workspace);
            }
        }
        Some(Value::String(s)) => {
            for raw in js_string::code_points(s) {
                add(&Value::String(raw), None, RepoSource::Workspace);
            }
        }
        Some(_) => bail!("fromWorkspace is not iterable"),
    }

    for (rel, source) in [
        (".claude/settings.json", RepoSource::Settings),
        (".claude/settings.local.json", RepoSource::LocalSettings),
    ] {
        for raw in &settings_additional_dirs(&primary, rel) {
            add(raw, Some(&primary), source);
        }
    }

    Ok(out)
}

fn nested_repo_dirs(parent: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(lossy(parent).as_ref()) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort_by(|a, b| collate::locale_compare(a, b));
    names.truncate(MAX_NESTED_PROBES);

    let mut out = Vec::new();
    for name in names {
        if out.len() >= MAX_NESTED_REPOS {
            break;
        }
        let child = node_path::resolve(&[parent, &name]);
        if std::fs::metadata(Path::new(lossy(&child).as_ref()).join(".git")).is_ok() {
            out.push(child);
        }
    }
    out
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
    let roots = list_roots_for_repos(ws)?;
    let tops: Vec<Option<String>> =
        join_all(roots.iter().map(|(_, abs, _)| git::get_repo_root(abs))).await;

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
        let dirs = nested_repo_dirs(&roots[0].1);
        let nested_tops: Vec<Option<String>> =
            join_all(dirs.iter().map(|d| git::get_repo_root(d))).await;
        let mut n = 0usize;
        for top in nested_tops.into_iter().flatten() {
            if add(format!("nested:{n}"), RepoSource::Nested, &top) {
                n += 1;
            }
        }
    }

    for ((id, _, source), top) in roots.iter().zip(tops.iter()).skip(1) {
        let Some(top) = top.as_deref() else {
            continue;
        };
        let repo_id = id
            .strip_prefix("extra:")
            .map(|rest| format!("root:{rest}"))
            .unwrap_or_else(|| id.clone());
        add(repo_id, *source, top);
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
}
