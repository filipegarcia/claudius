//! What a tab strip asks for, beside its own workspace: one git run for all
//! tabs whose chat file is missing (GP31), and the other workspaces'
//! databases side by side, off the async workers (GP26).
#![cfg(unix)]

use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::Request;
use claudius_core::db::{Mode, open_db};
use claudius_core::{open_tabs, paths, sessions_db, workspaces};
use claudius_server::AppState;
use serde_json::{Value, json};
use tower::ServiceExt;

/// How long something else holds a database: less than SQLite waits for it.
const HELD: Duration = Duration::from_secs(2);

async fn strip(app: &axum::Router, ws: &str) -> Value {
    let req = Request::get(format!("/api/sessions/open-tabs?workspaceId={ws}"))
        .header("host", "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn id(n: usize) -> String {
    format!("a31a0000-0000-4000-8000-{n:012}")
}

/// `foreignTabIds` as the TS reads it: every row of every other workspace.
fn by_all_rows(roots: &[String], ids: &[String]) -> HashSet<String> {
    let rows = roots
        .iter()
        .flat_map(|root| sessions_db::list_indexed_sessions(root).unwrap());
    rows.filter_map(|r| match r.id {
        claudius_core::asset_list::Cell::Text(id) if ids.contains(&id) => Some(id),
        _ => None,
    })
    .collect()
}

#[test]
fn a_strip_runs_git_once_and_reads_the_databases_side_by_side() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let config = tmp.path().join("config");
    assert!(paths::set_home_override(home));
    assert!(paths::set_config_dir_override(config.clone()));
    // A git that counts its runs.
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let runs = tmp.path().join("runs");
    let git = bin.join("git");
    let script = format!("#!/bin/sh\necho run >> '{}'\nexit 128\n", runs.display());
    std::fs::write(&git, script).unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    // SAFETY: nothing else runs in this process yet.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", bin.display())) };

    let mut roots = Vec::new();
    let mut mine = String::new();
    for n in 0..31 {
        let root = tmp.path().join(format!("w{n}"));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap().display().to_string();
        let ws = workspaces::create(workspaces::NewWorkspace {
            name: format!("w{n}"),
            root_path: root.clone(),
            icon: None,
            defaults: None,
        })
        .unwrap();
        if n == 0 {
            mine = ws.id;
        }
        roots.push(root);
    }
    let (own, others) = (roots[0].clone(), &roots[1..]);
    for (n, root) in others.iter().enumerate() {
        open_db(root, Mode::ReadWrite)
            .unwrap()
            .with_mut(|c| {
                let tx = c.transaction()?;
                for i in 0..1000 {
                    tx.execute(
                        "INSERT INTO sessions(id, cwd, title, created_at, updated_at, last_seen_at)
                         VALUES (?, ?, 'x', 1, 1, 1)",
                        [&format!("other-{n}-{i}"), root],
                    )?;
                }
                tx.commit()
            })
            .unwrap();
    }

    // 50 tabs without stored titles: 40 with a file, 10 without one.
    let dir = config
        .join("projects")
        .join(paths::sdk_project_dir_name(&own));
    std::fs::create_dir_all(&dir).unwrap();
    let mut tabs: Vec<String> = (0..50).map(id).collect();
    for (n, id) in tabs.iter().take(40).enumerate() {
        let lines = [
            json!({"type": "user", "uuid": id, "sessionId": id, "cwd": own,
                   "message": {"role": "user", "content": "hello"}}),
            json!({"type": "custom-title", "customTitle": format!("Chat {n}"), "sessionId": id}),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
    }
    // And two of other workspaces.
    tabs.extend(["other-3-7".to_owned(), "other-29-999".to_owned()]);
    open_tabs::set_open_tabs(&own, &tabs).unwrap();
    assert_eq!(
        open_tabs::foreign_tab_ids(&own, &tabs),
        by_all_rows(others, &tabs)
    );

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let mgr = claudius_core::session_manager::session_manager().clone();
    let app = claudius_server::app(AppState::new(mgr, None, false));
    let git_runs = || std::fs::read_to_string(&runs).map_or(0, |s| s.lines().count());
    let before = git_runs();
    let begun = Instant::now();
    let answer = rt.block_on(strip(&app, &mine));
    let took = begun.elapsed();
    let git_runs = git_runs() - before;
    assert_eq!(
        answer["tabs"],
        json!(tabs[..50]),
        "without the other workspaces'"
    );
    let titles: serde_json::Map<String, Value> = (0..40)
        .map(|n| (id(n), json!(format!("Chat {n}"))))
        .collect();
    assert_eq!(answer["titles"], Value::Object(titles));

    // Something else holds a database nobody here has opened yet: the others
    // open meanwhile.
    let held = tmp.path().join("held").display().to_string();
    let file = paths::db_path(&held);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let other = rusqlite::Connection::open(&file).unwrap();
    other.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let opening = std::thread::spawn(move || open_db(&held, Mode::ReadWrite).is_ok());
    std::thread::sleep(Duration::from_millis(100));
    let begun = Instant::now();
    let (done, is_done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        open_db("/not-held", Mode::ReadWrite).unwrap();
        done.send(()).unwrap();
    });
    let opened = is_done.recv_timeout(HELD).is_ok();
    let waited = begun.elapsed();
    assert!(!opening.is_finished(), "the held one still waits");
    other.execute_batch("ROLLBACK").unwrap();
    assert!(opening.join().unwrap());
    eprintln!(
        "git runs: {git_runs}; the strip: {took:?}; a first open beside a held one: {waited:?}"
    );
    assert_eq!(git_runs, 1);
    assert!(opened, "it waited for the held one");
}
