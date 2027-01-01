//! Moving a workspace where the TS loses something: under another name of the
//! same folder (GF250), from where the SDK keeps the transcripts (GF953),
//! again after a stop (GF741), and with its caps, jobs and forks (GF500).
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use claudius_core::db::{self, Mode};
use claudius_core::paths::sdk_project_dir_name;
use claudius_core::workspace_relocate::{
    RelocateResult, gather_misplaced, half_moved, list_workspace_session_ids,
    relocate_workspace_sessions,
};
use claudius_core::{fork_worktrees, limits_store, paths, scheduler, workspace_carry};
use serde_json::{Value, json};

const ID: &str = "11111111-1111-4111-8111-111111111111";

/// The state home of this program's tests; each has its own folders.
fn home() -> &'static Path {
    static HOME: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    let (_, path) = HOME.get_or_init(|| {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().canonicalize().unwrap();
        assert!(paths::set_home_override(path.clone()));
        (tmp, path)
    });
    path
}

fn folder(rel: &str) -> String {
    let dir = home().join(rel);
    fs::create_dir_all(&dir).unwrap();
    dir.to_str().unwrap().to_owned()
}

fn projects() -> PathBuf {
    home().join(".claude/projects")
}

fn own_dir(root: &str) -> PathBuf {
    projects().join(paths::encode_project_dir(root))
}

fn write_chat(dir: &Path, cwd: &str) {
    fs::create_dir_all(dir.join(ID).join("subagents")).unwrap();
    fs::write(dir.join(ID).join("subagents/agent-a.jsonl"), "{}\n").unwrap();
    let line = json!({"type": "user", "cwd": cwd, "sessionId": ID, "uuid": "u",
        "message": {"role": "user", "content": "hi"}});
    fs::write(dir.join(format!("{ID}.jsonl")), format!("{line}\n")).unwrap();
}

fn write_rows(root: &str) {
    let db = db::open_db(root, Mode::ReadWrite).unwrap();
    db.with(|c| {
        c.execute(
            "INSERT INTO sessions(id, cwd, title, created_at, updated_at, last_seen_at) VALUES (?, ?, 'T', 1, 1, 1)",
            [ID, root],
        )?;
        c.execute(
            "INSERT INTO prompt_drafts(session_id, text, updated_at) VALUES (?, 'draft', 1)",
            [ID],
        )
    })
    .unwrap();
    db::close_db(root);
}

fn draft(root: &str) -> Option<String> {
    let db = db::open_db(root, Mode::ReadOnly).ok()?;
    let sql = "SELECT text FROM prompt_drafts WHERE session_id = ?";
    db.with(|c| c.query_row(sql, [ID], |r| r.get(0))).ok()
}

fn moved(from: &str, to: &str) -> RelocateResult {
    let r = relocate_workspace_sessions(from, to).unwrap();
    assert_eq!((&r.failed, &r.data_error), (&vec![], &None));
    r
}

fn stamped(dir: &Path, root: &str) -> bool {
    let text = fs::read_to_string(dir.join(format!("{ID}.jsonl"))).unwrap();
    let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    last["relocatedCwd"] == root
}

#[test]
fn another_name_of_the_same_data_folder_keeps_the_database() {
    let (from, to) = (folder("same/App"), folder("same/to"));
    let _ = home();
    write_chat(&own_dir(&from), &from);
    write_rows(&from);
    // What a disk that ignores letter case does to `App` and `app`.
    std::os::unix::fs::symlink(own_dir(&from), own_dir(&to)).unwrap();
    assert_eq!(moved(&from, &to).moved, 1);
    assert_eq!(draft(&to).as_deref(), Some("draft"));
    assert!(stamped(&own_dir(&to), &to));
    assert!(
        own_dir(&to)
            .join(ID)
            .join("subagents/agent-a.jsonl")
            .exists()
    );

    let from = folder("case/App");
    write_chat(&own_dir(&from), &from);
    write_rows(&from);
    let to = from.replace("/App", "/app");
    if fs::metadata(&to).is_ok() {
        fs::rename(&from, &to).unwrap();
        moved(&from, &to);
        assert_eq!(draft(&to).as_deref(), Some("draft"));
    }
}

/// The CLI's folder: by the real path, and cut where it is long.
#[test]
fn transcripts_move_between_the_folders_the_sdk_uses() {
    let real = folder("sdk/real");
    let link = home().join("sdk/link").to_str().unwrap().to_owned();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    // Over 200 characters, and still a name for Claudius's own folder.
    let long = home().to_str().unwrap().len() + "/sdk//".len();
    let long = folder(&format!(
        "sdk/{}/{}",
        "a".repeat(100),
        "b".repeat(120 - long)
    ));
    let from_dir = projects().join(sdk_project_dir_name(&real));
    write_chat(&from_dir, &real);
    fs::create_dir_all(from_dir.join("memory")).unwrap();
    fs::write(from_dir.join("memory/MEMORY.md"), "kept").unwrap();
    write_rows(&link);

    assert_eq!(list_workspace_session_ids(&link, None).unwrap().len(), 1);
    assert_eq!(moved(&link, &long).moved, 1);
    let to_dir = projects().join(sdk_project_dir_name(&long));
    assert_ne!(to_dir, own_dir(&long));
    assert!(stamped(&to_dir, &long));
    assert!(to_dir.join(ID).join("subagents/agent-a.jsonl").exists());
    for dir in [&from_dir, &to_dir] {
        let memory = fs::read_to_string(dir.join("memory/MEMORY.md"));
        assert_eq!(memory.unwrap(), "kept");
    }
    assert_eq!(draft(&long).as_deref(), Some("draft"));

    // As an older version left it.
    fs::create_dir_all(own_dir(&long)).unwrap();
    for name in [format!("{ID}.jsonl"), ID.to_owned()] {
        fs::rename(to_dir.join(&name), own_dir(&long).join(&name)).unwrap();
    }
    assert_eq!(gather_misplaced(&long).unwrap(), 1);
    assert!(stamped(&to_dir, &long));
    assert!(to_dir.join(ID).join("subagents/agent-a.jsonl").exists());
    assert_eq!(gather_misplaced(&long).unwrap(), 0);
}

/// Stopped right after a transcript's rename: the page still asks, and the
/// repeat brings the rest.
#[test]
fn a_move_that_was_stopped_is_finished_by_the_next() {
    let (from, to) = (folder("stop/from"), folder("stop/to"));
    write_chat(&own_dir(&from), &from);
    write_rows(&from);
    fs::create_dir_all(own_dir(&to)).unwrap();
    let name = format!("{ID}.jsonl");
    fs::rename(own_dir(&from).join(&name), own_dir(&to).join(&name)).unwrap();

    assert_eq!(half_moved(&from), [ID]);
    assert_eq!(moved(&from, &to).moved, 1);
    assert!(stamped(&own_dir(&to), &to));
    assert!(
        own_dir(&to)
            .join(ID)
            .join("subagents/agent-a.jsonl")
            .exists()
    );
    assert_eq!(draft(&to).as_deref(), Some("draft"));
    assert_eq!(half_moved(&from), [""; 0]);
}

#[test]
fn caps_jobs_and_forks_go_with_the_workspace() {
    let (from, to) = (folder("carry/from"), folder("carry/to"));
    let h = home().to_str().unwrap();
    limits_store::write_limits(h, &from, json!({"sessionUsd": 5, "dailyUsd": 9})).unwrap();
    limits_store::write_limits(h, &to, json!({"dailyUsd": 1})).unwrap();
    let store = scheduler::scheduler().store();
    fs::create_dir_all(store.root()).unwrap();
    let job = |id: &str, cwd: &str| json!({"id": id, "cwd": cwd, "enabled": false});
    let jobs = json!({"jobs": [job("a", &from), job("b", "/elsewhere")]});
    fs::write(store.root().join("jobs.json"), jobs.to_string()).unwrap();
    let index = PathBuf::from(fork_worktrees::index_file());
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    let forks = json!({"forks": {ID: {"cwd": "/wt", "branch": "b", "sourceCwd": from}}});
    fs::write(&index, forks.to_string()).unwrap();

    let mut result = RelocateResult::default();
    workspace_carry::carry("wks_x", &from, &to, &mut result);
    assert_eq!(result.data_error, None);
    let caps = limits_store::read_limits(h, &to).unwrap();
    assert_eq!(caps["limits"], json!({"sessionUsd": 5, "dailyUsd": 1}));
    let jobs = store.list_jobs().unwrap();
    assert_eq!(
        (&jobs[0]["cwd"], &jobs[1]["cwd"]),
        (&json!(to), &json!("/elsewhere"))
    );
    let forks = fork_worktrees::read_index().unwrap();
    assert_eq!(
        forks[ID],
        json!({"cwd": "/wt", "branch": "b", "sourceCwd": to})
    );
}
