//! `GET /api/workspaces/:id/git/{status,diff,show}`: ports of
//! `app/api/workspaces/[id]/git/{status,diff,show}/route.ts` over
//! [`claudius_core::git`] (D06).
//!
//! The id names a workspace (`workspaces.json`, a missing one is 404
//! `workspace not found`). `status` also takes a customization id
//! (`cust_…`): the Git pane runs it on the customization's mirror,
//! `<customizations>/<id>/src`, or answers 404 `customization not found`.
//! A store that can't be read throws in TS (Next's empty 500).
//!
//! CC 2.1.352: `status` and `diff` take `?repo=<id>`, an id from
//! `git/repos` (`primary`, `root:<n>`, `nested:<n>`) that
//! [`workspace_roots::resolve_workspace_repo`] matches against the
//! server-built candidates; the route runs in that repo's toplevel. An
//! unknown workspace, customization or id is 404 `repository not found`
//! (for `diff` too, a `cust_…` id with `repo=primary` reaches the mirror).
//! A missing or empty `repo` keeps the behaviour above.
//!
//! Query parameters are read like `searchParams.get` (the first one wins,
//! form-decoded). Every body is `JSON.stringify` text:
//! * `status`: the status, or `{isRepo: false, files: []}` outside a work
//!   tree; git missing or failing is 500 `{error, code}`.
//! * `diff?path&mode`: 400 without a path or with a mode other than
//!   `worktree` / `staged` / `untracked`, checked before the workspace is
//!   looked up (CC 2.1.352's route order); `{diff, binary}`, or 500
//!   `{error, code}` (outside a work tree too).
//! * `show?path&ref`: 400 without a path, without a ref (`ref=` is the
//!   index), or for a path starting with `..` or holding a NUL;
//!   `{content}`, or 500 `{error, code}`.

use axum::Router;
use axum::extract::{Path, RawQuery, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use claudius_agent::js;
use claudius_core::git::{self, DiffMode, GitError, GitErrorCode};
use claudius_core::workspace_roots::{self, ResolvedRepo};
use claudius_core::workspaces::{self, Workspace};
use claudius_core::{customizations, log};
use serde_json::{Value, json};

use crate::AppState;
use crate::body::thrown;
use crate::chat_folder;
use crate::session_transcript::search_param;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/workspaces/{id}/git/repos", get(repos))
        .route("/api/workspaces/{id}/git/status", get(status))
        .route("/api/workspaces/{id}/git/diff", get(diff))
        .route("/api/workspaces/{id}/git/show", get(show))
}

pub(crate) fn json_text(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        js::stringify(body),
    )
        .into_response()
}

pub(crate) fn error(status: StatusCode, msg: &str) -> Response {
    json_text(status, &json!({"error": msg}))
}

/// `{ error: result.message, code: result.code }` with a 500.
fn git_error(e: &GitError) -> Response {
    json_text(
        StatusCode::INTERNAL_SERVER_ERROR,
        &json!({"error": e.message, "code": e.code.as_str()}),
    )
}

/// `getWorkspace(id)`: `Err` is the 404 or the store's throw.
pub(crate) fn workspace(id: &str, route: &str) -> Result<Workspace, Box<Response>> {
    match workspaces::get(id) {
        Ok(Some(ws)) => Ok(ws),
        Ok(None) => Err(Box::new(error(
            StatusCode::NOT_FOUND,
            "workspace not found",
        ))),
        Err(e) => {
            tracing::error!(target: log::API, "[api/workspaces/git/{route}] {e}");
            Err(Box::new(thrown()))
        }
    }
}

async fn repos(Path(id): Path<String>) -> Response {
    if id.starts_with("cust_") {
        return json_text(StatusCode::OK, &json!({"repos": []}));
    }
    let ws = match workspaces::get_raw(&id) {
        Ok(Some(ws)) => ws,
        Ok(None) => return error(StatusCode::NOT_FOUND, "workspace not found"),
        Err(e) => {
            tracing::error!(target: log::API, "[api/workspaces/git/repos] {e}");
            return thrown();
        }
    };
    match workspace_roots::list_workspace_repos(&ws).await {
        Ok(list) => {
            let repos: Vec<Value> = list.iter().map(|r| r.to_public_json()).collect();
            json_text(StatusCode::OK, &json!({"repos": repos}))
        }
        Err(e) => {
            tracing::error!(target: log::API, "[api/workspaces/git/repos] {e:#}");
            thrown()
        }
    }
}

/// `?repo=<id>` (CC 2.1.352): the toplevel `resolveWorkspaceRepo` picks,
/// or `Err` with the route's 404 `repository not found` (an unknown
/// workspace, customization or id) or Next's empty 500 (a throw).
async fn repo_root(
    app: &AppState,
    id: &str,
    repo: &str,
    route: &str,
) -> Result<String, Box<Response>> {
    if chat_folder::is(repo) {
        let missing = || Box::new(error(StatusCode::NOT_FOUND, "repository not found"));
        let cwd = chat_folder::of(app, repo).ok_or_else(missing)?;
        return Ok(git::get_repo_root(&cwd).await.unwrap_or(cwd));
    }
    match workspace_roots::resolve_workspace_repo(id, Some(repo)).await {
        Ok(Some(ResolvedRepo {
            repo: Some(repo), ..
        })) => Ok(repo.abs_path),
        Ok(_) => Err(Box::new(error(
            StatusCode::NOT_FOUND,
            "repository not found",
        ))),
        Err(e) => {
            tracing::error!(target: log::API, "[api/workspaces/git/{route}] {e:#}");
            Err(Box::new(thrown()))
        }
    }
}

async fn status(
    State(app): State<AppState>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    // `if (repoParam)`: an empty `repo=` is no selector.
    let repo = search_param(query.as_deref(), "repo").filter(|r| !r.is_empty());
    let root_path = if let Some(repo) = repo {
        match repo_root(&app, &id, &repo, "status").await {
            Ok(top) => top,
            Err(r) => return *r,
        }
    } else if id.starts_with("cust_") {
        // The Git pane passes a customization's `cust_<id>`: its mirror dir.
        // `getCustomization(id).catch(() => null)`.
        if !matches!(customizations::get_customization(&id), Ok(Some(_))) {
            return error(StatusCode::NOT_FOUND, "customization not found");
        }
        customizations::customization_src_dir(&id)
    } else {
        match workspace(&id, "status") {
            Ok(ws) => ws.root_path,
            Err(r) => return *r,
        }
    };
    match git::get_status(&root_path).await {
        Ok(st) => json_text(StatusCode::OK, &st.to_json()),
        Err(e) if e.code == GitErrorCode::NotARepo => {
            json_text(StatusCode::OK, &json!({"isRepo": false, "files": []}))
        }
        Err(e) => git_error(&e),
    }
}

async fn diff(
    State(app): State<AppState>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let q = query.as_deref();
    let path = search_param(q, "path").unwrap_or_default();
    let mode = search_param(q, "mode");
    if path.is_empty() {
        return error(StatusCode::BAD_REQUEST, "path required");
    }
    let Some(mode) = mode.as_deref().and_then(DiffMode::parse) else {
        let modes: Vec<&str> = DiffMode::ALL.iter().map(|m| m.as_str()).collect();
        return error(
            StatusCode::BAD_REQUEST,
            &format!("mode must be one of {}", modes.join(", ")),
        );
    };
    let repo = search_param(q, "repo").filter(|r| !r.is_empty());
    let root_path = if let Some(repo) = repo {
        match repo_root(&app, &id, &repo, "diff").await {
            Ok(top) => top,
            Err(r) => return *r,
        }
    } else {
        match workspace(&id, "diff") {
            Ok(ws) => ws.root_path,
            Err(r) => return *r,
        }
    };
    match git::get_diff(&root_path, &path, mode).await {
        Ok(d) => json_text(StatusCode::OK, &d.to_json()),
        Err(e) => git_error(&e),
    }
}

async fn show(Path(id): Path<String>, RawQuery(query): RawQuery) -> Response {
    let ws = match workspace(&id, "show") {
        Ok(ws) => ws,
        Err(r) => return *r,
    };
    let q = query.as_deref();
    let path = search_param(q, "path").unwrap_or_default();
    let rev = search_param(q, "ref");
    if path.is_empty() {
        return error(StatusCode::BAD_REQUEST, "path required");
    }
    let Some(rev) = rev else {
        return error(StatusCode::BAD_REQUEST, "ref required");
    };
    // An obvious traversal is a 400 rather than git's 500.
    if path.starts_with("..") || path.contains('\0') {
        return error(StatusCode::BAD_REQUEST, "invalid path");
    }
    match git::git_show(&ws.root_path, &rev, &path).await {
        Ok(content) => json_text(StatusCode::OK, &json!({"content": content})),
        Err(e) => git_error(&e),
    }
}

#[cfg(test)]
mod tests {
    use claudius_core::node_path;

    /// The mirror `status` runs on is `customizationSrcDir(id)`, a
    /// `path.join`: the id is normalized in.
    #[test]
    fn src_dir_joins_like_path_join() {
        let src = |root: &str, id: &str| node_path::join(&[root, id, "src"]);
        assert_eq!(src("/h/c", "cust_a"), "/h/c/cust_a/src");
        assert_eq!(src("/h/c", "cust_a/../b"), "/h/c/b/src");
        assert_eq!(src("/h/c", "cust_..//./x"), "/h/c/cust_../x/src");
        assert_eq!(src("/h/c", "cust_a/../../../../.."), "/src");
        assert_eq!(src("/h//c/", "cust_"), "/h/c/cust_/src");
    }
}
