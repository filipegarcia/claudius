//! CC 2.1.352's `?repo=<id>` on `GET /api/workspaces/:id/git/status` and
//! `GET …/git/diff` (R14t4), against the real binary on real repos: an id
//! from `GET git/repos` (`primary`, `root:<n>`, `nested:<n>`) runs the
//! route in that repo's toplevel, anything else is 404
//! `{"error":"repository not found"}` (`resolveWorkspaceRepo` in
//! `lib/server/workspace-roots.ts`), and a missing or empty `repo` keeps
//! the primary root (for `status`, also a customization's mirror). The
//! unit spec it follows is W's `tests/unit/cc-parity-2.1.352-diff-repos.test.ts`.
#![cfg(unix)]

mod common;

use std::path::Path;
use std::process::Command;

use common::{Server, World, fake_bin, http};
use serde_json::{Value, json};

const NOT_FOUND: &str = r#"{"error":"repository not found"}"#;
const NOT_A_REPO: &str = r#"{"isRepo":false,"files":[]}"#;

fn get(port: u16, path: &str) -> (u16, String) {
    http(port, "GET", path, "")
}

fn get_json(port: u16, path: &str) -> (u16, Value) {
    let (status, body) = get(port, path);
    let v: Value = serde_json::from_str(&body)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}) for {path} (status {status}): {body}"));
    (status, v)
}

fn create_workspace(port: u16, body: &Value) -> String {
    let (st, text) = http(port, "POST", "/api/workspaces", &body.to_string());
    assert_eq!(st, 201, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    v["id"].as_str().unwrap().to_owned()
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let st = cmd
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .stdin(std::process::Stdio::null())
        .status()
        .expect("git");
    assert!(st.success(), "git {args:?} in {}", dir.display());
}

fn git_init(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
}

/// A repo with one untracked file `name` holding `text`.
fn repo_with(dir: &Path, name: &str, text: &str) {
    git_init(dir);
    std::fs::write(dir.join(name), text).unwrap();
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// `status` → `(repoRoot, [file paths])`, asserting a 200.
fn status_of(port: u16, url: &str) -> (String, Vec<String>) {
    let (st, body) = get_json(port, url);
    assert_eq!(st, 200, "{url}: {body}");
    assert_eq!(body["isRepo"], true, "{url}: {body}");
    let files = body["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_owned())
        .collect();
    (body["repoRoot"].as_str().unwrap().to_owned(), files)
}

fn repo_ids(port: u16, ws: &str) -> Vec<String> {
    let (st, body) = get_json(port, &format!("/api/workspaces/{ws}/git/repos"));
    assert_eq!(st, 200, "{body}");
    body["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect()
}

/// `?repo=` values (already query-encoded) that no `git/repos` id matches.
fn assert_unknown(port: u16, ws: &str, repos: &[&str]) {
    for repo in repos {
        let url = format!("/api/workspaces/{ws}/git/status?repo={repo}");
        assert_eq!(get(port, &url), (404, NOT_FOUND.into()), "{url}");
        let url = format!("/api/workspaces/{ws}/git/diff?path=x.txt&mode=worktree&repo={repo}");
        assert_eq!(get(port, &url), (404, NOT_FOUND.into()), "{url}");
    }
}

#[test]
fn repo_picks_the_primary_or_an_add_dir_repo() {
    let world = World::new();
    let srv = Server::spawn_with(&world, &fake_bin(), &[]);
    let port = srv.port;
    let root = world.root.path().canonicalize().unwrap();
    let proj = root.join("proj");
    let a = root.join("lib-a");
    let plain = root.join("plain");
    let b = root.join("lib-b");
    repo_with(&proj, "p.txt", "pee\n");
    repo_with(&a, "a.txt", "ay\n");
    std::fs::create_dir_all(&plain).unwrap();
    repo_with(&b, "b.txt", "bee\n");
    git(&b, &["add", "b.txt"]);

    let ws = create_workspace(
        port,
        &json!({
            "name": "Proj",
            "rootPath": s(&proj),
            // A non-repo root between repo roots keeps its index slot.
            "defaults": {"additionalDirectories": [s(&a), s(&plain), s(&b)]},
        }),
    );
    assert_eq!(repo_ids(port, &ws), ["primary", "root:0", "root:2"]);
    let st = |q: &str| format!("/api/workspaces/{ws}/git/status{q}");
    let df = |q: &str| format!("/api/workspaces/{ws}/git/diff{q}");

    // No repo (or an empty one) is the primary root, as before; `primary`
    // names the same repo.
    let plain_status = get(port, &st(""));
    assert_eq!(plain_status.0, 200);
    assert_eq!(
        status_of(port, &st("")),
        (s(&proj).into(), vec!["p.txt".into()])
    );
    assert_eq!(get(port, &st("?repo=")), plain_status);
    assert_eq!(get(port, &st("?repo=primary")), plain_status);

    // `root:<n>` is that add-dir's repo (encoded or not).
    assert_eq!(
        status_of(port, &st("?repo=root:0")),
        (s(&a).into(), vec!["a.txt".into()])
    );
    assert_eq!(
        status_of(port, &st("?repo=root%3A2")),
        (s(&b).into(), vec!["b.txt".into()])
    );
    // `searchParams.get`: the first `repo` wins.
    assert_eq!(status_of(port, &st("?repo=root:0&repo=primary")).0, s(&a));
    assert_eq!(
        get(port, &st("?repo=bogus&repo=root:0")),
        (404, NOT_FOUND.into())
    );

    // The diff runs in the picked repo too.
    let (code, body) = get_json(port, &df("?path=a.txt&mode=untracked&repo=root:0"));
    assert_eq!(code, 200, "{body}");
    assert!(body["diff"].as_str().unwrap().contains("+ay"), "{body}");
    let (code, body) = get_json(port, &df("?path=b.txt&mode=staged&repo=root:2"));
    assert_eq!(code, 200, "{body}");
    assert!(body["diff"].as_str().unwrap().contains("+bee"), "{body}");
    let plain_diff = get(port, &df("?path=p.txt&mode=untracked"));
    assert_eq!(plain_diff.0, 200);
    assert!(plain_diff.1.contains("+pee"), "{}", plain_diff.1);
    assert_eq!(
        get(port, &df("?path=p.txt&mode=untracked&repo=")),
        plain_diff
    );
    assert_eq!(
        get(port, &df("?path=p.txt&mode=untracked&repo=primary")),
        plain_diff
    );
    // Without `repo`, `a.txt` isn't in the primary repo: no `+ay`.
    let (code, body) = get(port, &df("?path=a.txt&mode=staged"));
    assert_eq!(code, 200, "{body}");
    assert!(!body.contains("+ay"), "{body}");

    // The non-repo root, a missing index, nested ids (the primary IS a
    // repo), the root's own `extra:` id, and paths are all unknown.
    let a_enc = s(&a).replace('/', "%2F");
    assert_unknown(
        port,
        &ws,
        &[
            "root:1",
            "root:9",
            "root:",
            "root:02",
            "nested:0",
            "extra:0",
            "Primary",
            "..%2Flib-a",
            &a_enc,
        ],
    );

    // `diff` still checks `path` and `mode` first.
    assert_eq!(
        get(port, &df("?mode=worktree&repo=bogus")),
        (400, r#"{"error":"path required"}"#.into())
    );
    assert_eq!(
        get(port, &df("?path=a.txt&mode=nope&repo=bogus")),
        (
            400,
            r#"{"error":"mode must be one of worktree, staged, untracked"}"#.into()
        )
    );

    // An unknown workspace with a repo is the repo's 404, not the
    // workspace's.
    assert_eq!(
        get(port, "/api/workspaces/nope/git/status?repo=primary"),
        (404, NOT_FOUND.into())
    );
    assert_eq!(
        get(
            port,
            "/api/workspaces/nope/git/diff?path=a.txt&mode=worktree&repo=primary"
        ),
        (404, NOT_FOUND.into())
    );
    assert_eq!(
        get(port, "/api/workspaces/nope/git/status"),
        (404, r#"{"error":"workspace not found"}"#.into())
    );
}

#[test]
fn repo_picks_a_nested_repo_in_a_parent_folder() {
    let world = World::new();
    let srv = Server::spawn_with(&world, &fake_bin(), &[]);
    let port = srv.port;
    let parent = world.root.path().canonicalize().unwrap().join("projects");
    repo_with(&parent.join("a-api"), "api.txt", "api\n");
    // A `.git` file that points nowhere takes no index.
    std::fs::create_dir_all(parent.join("b-broken")).unwrap();
    std::fs::write(parent.join("b-broken/.git"), "gitdir: /nonexistent\n").unwrap();
    repo_with(&parent.join("c-web"), "web.txt", "web\n");
    repo_with(&parent.join("d-docs"), "docs.txt", "docs\n");
    // Not scanned: a plain dir and a dot-dir.
    std::fs::create_dir_all(parent.join("notes")).unwrap();
    git_init(&parent.join(".hidden"));

    let ws = create_workspace(port, &json!({"name": "Multi", "rootPath": s(&parent)}));
    assert_eq!(repo_ids(port, &ws), ["nested:0", "nested:1", "nested:2"]);
    let st = |q: &str| format!("/api/workspaces/{ws}/git/status{q}");

    // No repo: the parent folder itself, still not a repository.
    assert_eq!(get(port, &st("")), (200, NOT_A_REPO.into()));
    assert_eq!(get(port, &st("?repo=")), (200, NOT_A_REPO.into()));

    for (id, dir, file) in [
        ("nested:0", "a-api", "api.txt"),
        ("nested:1", "c-web", "web.txt"),
        ("nested:2", "d-docs", "docs.txt"),
    ] {
        assert_eq!(
            status_of(port, &st(&format!("?repo={id}"))),
            (s(&parent.join(dir)).into(), vec![file.into()]),
            "{id}"
        );
    }
    let (code, body) = get_json(
        port,
        &format!("/api/workspaces/{ws}/git/diff?path=web.txt&mode=untracked&repo=nested%3A1"),
    );
    assert_eq!(code, 200, "{body}");
    assert!(body["diff"].as_str().unwrap().contains("+web"), "{body}");

    // `primary` isn't a repo here; out-of-range and non-canonical ids miss
    // (`%2B` is a literal `+`; a bare `+` is a space).
    assert_unknown(
        port,
        &ws,
        &[
            "primary",
            "nested:3",
            "nested:20",
            "nested:99999999999999999999999",
            "nested:01",
            "nested:1e0",
            "nested:-1",
            "nested:%2B1",
            "nested:+1",
            "nested:1%20",
            "nested:",
            "root:0",
            "extra:0",
            "..%2Fc-web",
            "c-web",
        ],
    );
}

#[test]
fn repo_on_a_customization_is_its_mirror_primary_only() {
    let world = World::new();
    let custs = world.home.join(".claude/.claudius/customizations");
    std::fs::create_dir_all(&custs).unwrap();
    std::fs::write(
        custs.join("index.json"),
        json!({
            "version": 1,
            "customizations": [
                {"id": "cust_git", "name": "Git"},
                {"id": "cust_plain", "name": "Plain"},
            ],
            "publishes": [],
        })
        .to_string(),
    )
    .unwrap();
    let mirror = custs.join("cust_git/src");
    repo_with(&mirror, "c.txt", "cee\n");
    std::fs::create_dir_all(custs.join("cust_plain/src")).unwrap();
    let mirror = mirror.canonicalize().unwrap();
    let srv = Server::spawn_with(&world, &fake_bin(), &[]);
    let port = srv.port;

    // `primary` is the mirror, as with no repo.
    let plain_status = get(port, "/api/workspaces/cust_git/git/status");
    assert_eq!(plain_status.0, 200, "{}", plain_status.1);
    assert_eq!(
        status_of(port, "/api/workspaces/cust_git/git/status?repo=primary"),
        (s(&mirror).into(), vec!["c.txt".into()])
    );
    assert_eq!(
        get(port, "/api/workspaces/cust_git/git/status?repo=primary"),
        plain_status
    );
    // A customization is single-root: nothing else resolves.
    assert_unknown(port, "cust_git", &["root:0", "nested:0", "extra:0", "src"]);

    // The diff route has no customization branch of its own: only
    // `repo=primary` reaches the mirror.
    assert_eq!(
        get(
            port,
            "/api/workspaces/cust_git/git/diff?path=c.txt&mode=untracked"
        ),
        (404, r#"{"error":"workspace not found"}"#.into())
    );
    let (code, body) = get_json(
        port,
        "/api/workspaces/cust_git/git/diff?path=c.txt&mode=untracked&repo=primary",
    );
    assert_eq!(code, 200, "{body}");
    assert!(body["diff"].as_str().unwrap().contains("+cee"), "{body}");

    // A mirror that isn't a repo has no `primary` repo.
    assert_eq!(
        get(port, "/api/workspaces/cust_plain/git/status"),
        (200, NOT_A_REPO.into())
    );
    assert_unknown(port, "cust_plain", &["primary"]);

    // An unknown customization: the repo's 404 with a selector.
    assert_eq!(
        get(port, "/api/workspaces/cust_nope/git/status"),
        (404, r#"{"error":"customization not found"}"#.into())
    );
    assert_unknown(port, "cust_nope", &["primary"]);
}

/// What only the Rust server takes and says, in the words of the native page
/// (`the_rust_servers_own_fields` in claudius-git).
#[test]
fn the_native_pages_own_requests() {
    let world = World::new();
    let srv = Server::spawn_with(&world, &fake_bin(), &[]);
    let port = srv.port;
    let root = world.root.path().canonicalize().unwrap();
    let (top, bare) = (root.join("top"), root.join("bare.git"));
    repo_with(&top.join("app"), "unused", "");
    std::fs::remove_dir_all(top.join("app/.git")).unwrap();
    git_init(&top);
    let id = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    git(&top, &["checkout", "-q", "-b", "mine"]);
    git(
        &top,
        &[&id[..], &["commit", "-q", "--allow-empty", "-m", "one"]].concat(),
    );
    git(&root, &["init", "-q", "--bare", s(&bare)]);
    git(&top, &["remote", "add", "origin", s(&bare)]);
    git(&top, &["remote", "add", "other", s(&root.join("none.git"))]);
    let ws = create_workspace(
        port,
        &json!({"name": "App", "rootPath": s(&top.join("app"))}),
    );

    let (_, status) = get_json(port, &format!("/api/workspaces/{ws}/git/status"));
    assert_eq!(status["prefix"], "app/", "{status}");
    assert_eq!(status["pushRemote"], "origin", "{status}");

    // The branch the question named isn't the current one any more (GF697).
    let push = |branch: &str| {
        let body = json!({"op": "push", "branch": branch}).to_string();
        http(
            port,
            "POST",
            &format!("/api/workspaces/{ws}/git/remote"),
            &body,
        )
    };
    let pushed = bare.join("refs/heads/mine");
    let (st, body) = push("other");
    assert_ne!(st, 200, "{body}");
    assert!(body.contains("Nothing was pushed"), "{body}");
    assert!(!pushed.exists());
    let (st, body) = push("mine");
    assert_eq!(st, 200, "{body}");
    assert!(pushed.exists());

    // Nothing waits for a signature (GF998).
    let url = format!("/api/workspaces/{ws}/git/commit");
    let (st, body) = http(port, "POST", &url, r#"{"cancel":true}"#);
    assert_eq!(st, 400, "{body}");
}
