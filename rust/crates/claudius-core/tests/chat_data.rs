//! GF159: a deleted chat takes along what Claudius and Claude Code keep of it,
//! and nothing of another chat. `homedir()` can be pinned once per process:
//! one test, run in steps.
#![cfg(unix)]

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use claudius_core::chat_data::{self, Pictures};
use claudius_core::db::{self, Mode};
use claudius_core::sessions_list::ListEnv;
use claudius_core::{asset_ingest, asset_store, paths, session_file, sessions_store};
use rusqlite::types::Value as Cell;
use serde_json::{Value, json};

const A: &str = "11111111-1111-4111-8111-111111111111";
const B: &str = "22222222-2222-4222-8222-222222222222";
const C: &str = "33333333-3333-4333-8333-333333333333";
const TABLES: [&str; 9] = [
    "session_tasks",
    "prompt_drafts",
    "queued_messages",
    "notifications",
    "suggested_messages",
    "goal_messages",
    "loop_ticks",
    "session_notification_prefs",
    "session_usage",
];

fn put(file: &Path, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// A picture: enough of a PNG to be told from another.
fn base64(n: u8) -> String {
    format!(
        "iVBORw0KGgoA{}",
        char::from(b'a' + n).to_string().repeat(40)
    )
}

fn picture(n: u8) -> Vec<u8> {
    asset_ingest::buffer_from_base64(&base64(n))
}

/// A transcript of `id` in `cwd`, with these pictures.
fn transcript(cwd: &str, id: &str, pictures: &[u8]) -> String {
    let mut content = vec![json!({ "type": "text", "text": "hello" })];
    content.extend(pictures.iter().map(|n| {
        json!({ "type": "image",
            "source": { "type": "base64", "media_type": "image/png", "data": base64(*n) } })
    }));
    let line = json!({ "type": "user", "sessionId": id, "cwd": cwd, "uuid": format!("u-{id}"),
        "timestamp": "2026-01-01T00:00:00.000Z",
        "message": { "role": "user", "content": content } });
    format!("{line}\n")
}

/// One row of `id` in every table, with `mark` in each text.
fn fill(cwd: &str, id: &str, mark: &str) {
    let db = db::open_db(cwd, Mode::ReadWrite).unwrap();
    for table in TABLES {
        db.with(|c| {
            let columns: Vec<(String, String)> = c
                .prepare(&format!("PRAGMA table_info({table})"))?
                .query_map([], |r| Ok((r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            let names: Vec<&str> = columns.iter().map(|(n, _)| n.as_str()).collect();
            let values = columns.iter().map(|(name, kind)| match &name[..] {
                "session_id" => Cell::Text(id.into()),
                _ if kind == "TEXT" => Cell::Text(format!("{mark}-{id}")),
                "id" => Cell::Null,
                _ => Cell::Integer(1),
            });
            let marks = vec!["?"; names.len()].join(", ");
            let sql = format!("INSERT INTO {table}({}) VALUES({marks})", names.join(", "));
            c.execute(&sql, rusqlite::params_from_iter(values))
        })
        .unwrap_or_else(|e| panic!("{table}: {e}"));
    }
    claudius_core::sessions_db::set_session_title(cwd, id, &format!("{mark} title")).unwrap();
}

/// The tables with a row of `id`.
fn held(cwd: &str, id: &str) -> Vec<&'static str> {
    let db = db::open_db(cwd, Mode::ReadOnly).unwrap();
    let all = TABLES.into_iter().chain(["asset_uses"]);
    all.filter(|t| {
        let sql = format!("SELECT count(*) FROM {t} WHERE session_id = ?");
        let n: i64 = db.with(|c| c.query_row(&sql, [id], |r| r.get(0))).unwrap();
        n > 0
    })
    .collect()
}

/// Whether the database's files hold `text`.
fn on_disk(cwd: &str, text: &str) -> bool {
    let file = paths::db_path(cwd).display().to_string();
    ["", "-wal"].iter().any(|end| {
        let bytes = std::fs::read(format!("{file}{end}")).unwrap_or_default();
        bytes.windows(text.len()).any(|w| w == text.as_bytes())
    })
}

#[test]
fn a_deleted_chat_takes_its_data_along() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join("home");
    assert!(paths::set_home_override(home.clone()));
    assert!(paths::set_config_dir_override(home.join(".claude")));
    let projects = home.join(".claude/projects");
    let cwd = |name: &str| root.join(name).display().to_string();
    let (a, b) = (cwd("a"), cwd("b"));
    let folder = |cwd: &str| projects.join(paths::encode_project_dir(cwd));
    for dir in [&a, &b] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let ws = |id: &str, root: &str| {
        json!({ "id": id, "name": id, "rootPath": root,
            "createdAt": 1, "updatedAt": 1, "lastOpenedAt": 1 })
    };
    put(
        &home.join(".claude/.claudius/workspaces.json"),
        &json!({ "version": 1, "workspaces": [ws("a", &a), ws("b", &b)] }).to_string(),
    );
    let of = |cwd: &str, id: &str| folder(cwd).join(format!("{id}.jsonl"));

    // ── The rows, and the pictures: 1 is A's, 2 is also in B's transcript
    // and nowhere else, 3 was also sent in C.
    put(&of(&a, A), &transcript(&a, A, &[1, 2, 3]));
    put(&of(&a, B), &transcript(&a, B, &[2]));
    fill(&a, A, "secret");
    fill(&a, B, "other");
    let send = |id: &str, all: &[u8]| {
        let images: Vec<Value> = all
            .iter()
            .map(|n| json!({ "data": base64(*n), "mediaType": "image/png" }))
            .collect();
        let uses = asset_ingest::record_send_uses(&a, id, &json!("m"), 1.0, &images);
        assert_eq!(uses.len(), all.len());
    };
    send(A, &[1, 2, 3]);
    send(C, &[3]);
    let hash = |n: u8| asset_store::sha256_hex(&picture(n));
    let kept = |n: u8| asset_store::read_asset(&a, &hash(n), "image/png").is_some();
    assert!(kept(1) && kept(2) && kept(3));
    assert!(on_disk(&a, "secret"));

    sessions_store::delete_session(A, Some(&a)).unwrap();
    // What it cost stays.
    assert_eq!(held(&a, A), ["session_usage"]);
    assert_eq!(held(&a, B)[..TABLES.len()], TABLES);
    let since = Instant::now();
    while kept(1) && since.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!kept(1), "a picture of the deleted chat only");
    let all = [2, 3].map(|n| (hash(n), "image/png".to_owned())).to_vec();
    let pictures = Pictures {
        cwd: a.clone(),
        all,
    };
    assert_eq!(chat_data::remove_pictures(&pictures).unwrap(), 0);
    assert!(kept(2) && kept(3), "pictures of other chats");

    // `session_usage` names models only; the mark there is this test's.
    db::open_db(&a, Mode::ReadWrite)
        .unwrap()
        .with(|c| {
            c.execute("DELETE FROM session_usage WHERE session_id = ?", [A])?;
            c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        })
        .unwrap();
    assert!(!on_disk(&a, "secret"));
    assert!(on_disk(&a, "other"));

    // While a transcript can't be read, pictures stay.
    std::fs::create_dir(of(&a, C)).unwrap();
    sessions_store::delete_session(B, Some(&a)).unwrap();
    let only_2 = Pictures {
        cwd: a.clone(),
        all: vec![(hash(2), "image/png".into())],
    };
    assert_eq!(chat_data::remove_pictures(&only_2).unwrap(), 0);
    assert!(kept(2));
    std::fs::remove_dir(of(&a, C)).unwrap();
    assert_eq!(chat_data::remove_pictures(&only_2).unwrap(), 1);
    assert!(!kept(2) && kept(3));

    // ── A copy in another project keeps the data.
    for dir in [&a, &b] {
        put(&of(dir, C), &transcript(dir, C, &[]));
    }
    fill(&b, C, "copy");
    sessions_store::delete_session(C, Some(&a)).unwrap();
    assert_eq!(held(&b, C), TABLES);
    sessions_store::delete_session(C, None).unwrap();
    assert_eq!(held(&b, C), ["session_usage"]);

    // ── Claude Code's leftovers, by the SDK's rules.
    let env = ListEnv::from_process();
    let leave = |cwd: &str, chat: bool| {
        if chat {
            put(&of(cwd, A), &transcript(cwd, A, &[]));
        }
        let dir = folder(cwd);
        put(&dir.join(format!("{A}.jsonl.superseded-rc-1")), "x");
        put(&dir.join(A).join("subagents/x.jsonl"), "x");
        put(&dir.join(format!("{A}.superseded-2/x")), "x");
    };
    let left = |cwd: &str| {
        let names = claudius_core::node_fs::readdir(&folder(cwd).display().to_string()).unwrap();
        names.iter().filter(|n| n.starts_with(A)).count()
    };
    leave(&a, true);
    leave(&b, false);
    // Not through a link.
    let outside: PathBuf = root.join("outside");
    put(&outside.join(A).join("x"), "x");
    symlink(&outside, projects.join("-linked")).unwrap();
    session_file::delete(A, None, &env).unwrap();
    assert_eq!((left(&a), left(&b)), (0, 0));
    assert!(outside.join(A).join("x").exists());

    // Another project's stay, and so do a chat's folders while it has one.
    std::fs::remove_file(projects.join("-linked")).unwrap();
    leave(&a, true);
    leave(&b, true);
    session_file::delete(A, Some(&a), &env).unwrap();
    assert_eq!(left(&b), 4);
    assert_eq!(left(&a), 1, "{A}.superseded-2");
}
