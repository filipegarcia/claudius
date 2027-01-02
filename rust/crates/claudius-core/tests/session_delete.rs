//! CC 2.1.314 (R14p): a deleted session stays deleted
//! (`tests/unit/sessions-db-delete.test.ts`). `/api/sessions/all` lists
//! every titled `.claudius.db` row the SDK no longer returns, a legacy
//! title is copied back into a row on the next title read, and the next
//! chat boot resumes a saved active tab; the delete route drops all three
//! ([`sessions_db::delete_legacy_title`], [`sessions_db::delete_indexed_session`],
//! [`open_tabs::remove_session_from_saved_tabs`]). The route itself replays
//! the recorded TS in `claudius-server/tests/sessions_all.rs`.
//!
//! `homedir()` can be pinned once per process: one test, run in steps.
#![cfg(unix)]

use std::path::PathBuf;

use claudius_core::asset_list::Cell;
use claudius_core::db::{self, Mode};
use claudius_core::session_history::{self, HistoryTitle};
use claudius_core::{open_tabs, paths, sessions_db, sessions_store};
use serde_json::{Value, json};

struct World {
    _dir: tempfile::TempDir,
    root: String,
}

impl World {
    fn new() -> World {
        let dir = tempfile::Builder::new()
            .prefix("session-delete-")
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap().display().to_string();
        std::fs::create_dir_all(format!("{root}/home/.claude/.claudius")).unwrap();
        std::fs::create_dir_all(format!("{root}/config")).unwrap();
        assert!(paths::set_home_override(PathBuf::from(format!(
            "{root}/home"
        ))));
        assert!(paths::set_config_dir_override(PathBuf::from(format!(
            "{root}/config"
        ))));
        World { _dir: dir, root }
    }

    fn cwd(&self, name: &str) -> String {
        format!("{}/{name}", self.root)
    }

    fn workspaces(&self, list: Value) {
        std::fs::write(
            paths::claudius_root().join("workspaces.json"),
            json!({"version": 1, "workspaces": list}).to_string(),
        )
        .unwrap();
    }

    fn ws(&self, name: &str) -> Value {
        json!({"id": format!("wks_{name}"), "name": name, "rootPath": self.cwd(name), "createdAt": 1, "updatedAt": 1, "lastOpenedAt": 1})
    }

    fn db_file(&self, cwd: &str) -> PathBuf {
        paths::claude_home()
            .join("projects")
            .join(paths::encode_project_dir(cwd))
            .join(".claudius.db")
    }

    /// A clean slate: no store, no databases, no legacy file.
    fn reset(&self, cwds: &[&str]) {
        for c in cwds {
            db::close_db(&self.cwd(c));
        }
        let _ = std::fs::remove_dir_all(paths::claude_home().join("projects"));
        let _ = std::fs::remove_file(paths::claudius_root().join("workspaces.json"));
        let _ = std::fs::remove_file(sessions_db::legacy_titles_path());
    }
}

fn ids(cwd: &str) -> Vec<String> {
    sessions_db::list_all_indexed_sessions(Some(cwd))
        .unwrap()
        .into_iter()
        .filter_map(|r| match r.id {
            Cell::Text(t) => Some(t),
            _ => None,
        })
        .collect()
}

fn legacy(text: &str) {
    std::fs::write(sessions_db::legacy_titles_path(), text).unwrap();
}

fn legacy_text() -> Option<String> {
    std::fs::read_to_string(sessions_db::legacy_titles_path()).ok()
}

#[test]
fn deleted_sessions_stay_deleted() {
    let w = World::new();
    let (a, b) = (w.cwd("a"), w.cwd("b"));

    // A renamed session's index row is a history-worthy stub until deleted.
    w.reset(&["a", "b"]);
    w.workspaces(json!([w.ws("a")]));
    sessions_db::set_session_title(&a, "sess-1", "Release prep").unwrap();
    let rows = sessions_db::list_all_indexed_sessions(Some(&a)).unwrap();
    let row = rows
        .iter()
        .find(|r| r.id == Cell::Text("sess-1".into()))
        .unwrap();
    let Cell::Text(title) = &row.title else {
        panic!("no title")
    };
    // The stub `/api/sessions/all` would rebuild after the JSONL is gone.
    assert_eq!(
        session_history::is_history_worthy_db_row(HistoryTitle::Text(title), || false),
        Ok(true)
    );
    assert_eq!(sessions_db::delete_indexed_session("sess-1"), Ok(1));
    assert!(!ids(&a).contains(&"sess-1".to_owned()));

    // Leaves other sessions alone.
    sessions_db::set_session_title(&a, "sess-1", "Gone").unwrap();
    sessions_db::set_session_title(&a, "sess-2", "Stays").unwrap();
    assert_eq!(sessions_db::delete_indexed_session("sess-1"), Ok(1));
    assert_eq!(
        sessions_db::get_session_title(&a, "sess-2")
            .unwrap()
            .as_deref(),
        Some("Stays")
    );
    assert_eq!(sessions_db::delete_indexed_session(""), Ok(0));

    // Never creates a database for a workspace that has none.
    w.workspaces(json!([w.ws("a"), w.ws("b"), w.ws("b")]));
    assert_eq!(sessions_db::delete_indexed_session("sess-unknown"), Ok(0));
    assert!(db::open_db(&b, Mode::ReadOnly).is_err());
    assert!(!w.db_file(&b).exists());

    // A row in two workspaces goes from both; a `null` store entry throws
    // after the deletes before it.
    sessions_db::set_session_title(&a, "sess-3", "Here").unwrap();
    sessions_db::set_session_title(&b, "sess-3", "And here").unwrap();
    assert_eq!(sessions_db::delete_indexed_session("sess-3"), Ok(2));
    sessions_db::set_session_title(&a, "sess-4", "Before null").unwrap();
    sessions_db::set_session_title(&b, "sess-4", "After null").unwrap();
    w.workspaces(json!([w.ws("a"), null, w.ws("b")]));
    assert_eq!(
        sessions_db::delete_indexed_session("sess-4"),
        Err("Cannot read properties of null (reading 'rootPath')".into())
    );
    assert!(!ids(&a).contains(&"sess-4".to_owned()));
    assert!(ids(&b).contains(&"sess-4".to_owned()));
    // Odd entries and roots are passed over.
    w.workspaces(json!([5, "x", {"rootPath": ""}, {"rootPath": 7}, w.ws("b")]));
    assert_eq!(sessions_db::delete_indexed_session("sess-4"), Ok(1));

    // With the legacy title also dropped, a later title read can't
    // re-insert the row.
    w.reset(&["a", "b"]);
    w.workspaces(json!([w.ws("a")]));
    sessions_db::set_session_title(&a, "sess-1", "Legacy named").unwrap();
    legacy(r#"{"version":1,"titles":{"sess-1":"Legacy named","sess-2":"Other"},"extra":[1,2.5]}"#);
    assert_eq!(sessions_db::delete_legacy_title("sess-1"), Ok(()));
    assert_eq!(sessions_db::delete_indexed_session("sess-1"), Ok(1));
    assert_eq!(sessions_db::read_legacy_title("sess-1"), None);
    // getSessionTitle's legacy-migration branch would have re-inserted it.
    assert_eq!(sessions_db::get_session_title(&a, "sess-1").unwrap(), None);
    assert!(!ids(&a).contains(&"sess-1".to_owned()));
    // The rest of the store is written back as `JSON.stringify(s, null, 2)`.
    assert_eq!(
        legacy_text().unwrap(),
        "{\n  \"version\": 1,\n  \"titles\": {\n    \"sess-2\": \"Other\"\n  },\n  \"extra\": [\n    1,\n    2.5\n  ]\n}"
    );
    // No temp file is left.
    let left: Vec<String> = std::fs::read_dir(paths::claudius_root())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // A store the TS reads as empty, or without the id, is left as it is.
    for text in [
        r#"{"version":2,"titles":{"sess-2":"x"}}"#,
        r#"{"version":1,"titles":["sess-2"]}"#,
        r#"{"version":1,"titles":null}"#,
        r#"{"version":1,"titles":{"other":"x"}}"#,
        "\u{feff}{\"version\":1,\"titles\":{\"sess-2\":\"x\"}}",
        "not json",
        r#"[{"version":1}]"#,
    ] {
        legacy(text);
        assert_eq!(sessions_db::delete_legacy_title("sess-2"), Ok(()), "{text}");
        assert_eq!(legacy_text().as_deref(), Some(text));
    }
    std::fs::remove_file(sessions_db::legacy_titles_path()).unwrap();
    assert_eq!(sessions_db::delete_legacy_title("sess-2"), Ok(()));
    assert_eq!(legacy_text(), None);
    // `version` 1.0 is 1; a lone-surrogate title survives the rewrite.
    legacy(r#"{"titles":{"sess-2":"x","b":"\ud800"},"version":1.0}"#);
    assert_eq!(sessions_db::delete_legacy_title("sess-2"), Ok(()));
    assert_eq!(
        legacy_text().unwrap(),
        "{\n  \"titles\": {\n    \"b\": \"\\ud800\"\n  },\n  \"version\": 1\n}"
    );

    // Twenty at once: each title is gone, and the others are still there.
    for _ in 0..10 {
        let titles: serde_json::Map<String, Value> =
            (0..21).map(|i| (format!("t{i}"), json!("x"))).collect();
        legacy(&json!({"version": 1, "titles": titles}).to_string());
        let gate = std::sync::Barrier::new(20);
        std::thread::scope(|s| {
            for i in 0..20 {
                let gate = &gate;
                s.spawn(move || {
                    gate.wait();
                    assert_eq!(sessions_db::delete_legacy_title(&format!("t{i}")), Ok(()));
                });
            }
        });
        let left: Value = serde_json::from_str(&legacy_text().unwrap()).unwrap();
        assert_eq!(left["titles"], json!({"t20": "x"}));
    }

    // Saved tabs: the id leaves the open, pinned and active tabs, the rest
    // stays.
    w.reset(&["a", "b"]);
    w.workspaces(json!([w.ws("a"), w.ws("b")]));
    open_tabs::set_open_tabs(&a, &["sess-1", "sess-2"]).unwrap();
    open_tabs::set_pinned_tabs(&a, &["sess-1"]).unwrap();
    open_tabs::set_active_tab(&a, Some("sess-1")).unwrap();
    assert_eq!(open_tabs::remove_session_from_saved_tabs("sess-1"), Ok(1));
    assert_eq!(open_tabs::get_open_tabs(&a), ["sess-2"]);
    assert!(open_tabs::get_pinned_tabs(&a).is_empty());
    assert_eq!(open_tabs::get_active_tab(&a), None);
    // Touches nothing when the id isn't in any saved strip, and never
    // creates a database.
    open_tabs::set_active_tab(&a, Some("sess-2")).unwrap();
    assert_eq!(open_tabs::remove_session_from_saved_tabs("sess-1"), Ok(0));
    assert_eq!(open_tabs::get_open_tabs(&a), ["sess-2"]);
    assert_eq!(open_tabs::get_active_tab(&a).as_deref(), Some("sess-2"));
    assert!(!w.db_file(&b).exists());
    // Only the active tab, in two workspaces: both change.
    open_tabs::set_active_tab(&b, Some("sess-2")).unwrap();
    assert_eq!(open_tabs::remove_session_from_saved_tabs("sess-2"), Ok(2));
    assert_eq!(open_tabs::get_open_tabs(&a), Vec::<String>::new());
    assert_eq!(open_tabs::get_active_tab(&b), None);
    w.workspaces(json!([null]));
    assert_eq!(
        open_tabs::remove_session_from_saved_tabs("sess-2"),
        Err("Cannot read properties of null (reading 'rootPath')".into())
    );

    // The whole disk half, for a session renamed before its first message:
    // no transcript anywhere, so the SDK's "not found" lets the cleanup run.
    w.reset(&["a", "b"]);
    w.workspaces(json!([w.ws("a")]));
    let id = "00000000-0000-4000-8000-000000000001";
    sessions_db::set_session_title(&a, id, "Draft").unwrap();
    legacy(&format!(r#"{{"version":1,"titles":{{"{id}":"Draft"}}}}"#));
    open_tabs::set_open_tabs(&a, &[id]).unwrap();
    open_tabs::set_active_tab(&a, Some(id)).unwrap();
    assert_eq!(sessions_store::delete_session(id, Some(&a)), Ok(()));
    assert!(ids(&a).is_empty());
    assert_eq!(sessions_db::read_legacy_title(id), None);
    assert!(open_tabs::get_open_tabs(&a).is_empty());
    assert_eq!(open_tabs::get_active_tab(&a), None);
    // A transcript in another project: the stale `dir` still fails, and
    // nothing is dropped.
    let other = paths::sdk_projects_dir().join("-elsewhere");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(
        other.join(format!("{id}.jsonl")),
        format!(
            "{}\n",
            json!({"type": "user", "uuid": "u1", "parentUuid": null, "sessionId": id, "message": {"role": "user", "content": "hi"}})
        ),
    )
    .unwrap();
    sessions_db::set_session_title(&a, id, "Kept").unwrap();
    assert_eq!(
        sessions_store::delete_session(id, Some(&a)),
        Err(format!(
            "Session {id} not found in project directory for {a}"
        ))
    );
    assert_eq!(ids(&a), [id]);
    // Without the `dir` the transcript goes, then the row.
    assert_eq!(sessions_store::delete_session(id, None), Ok(()));
    assert!(ids(&a).is_empty());
    assert!(!other.join(format!("{id}.jsonl")).exists());
    // Its marks are the owner's alone, and a second deletion renews them.
    let marks = || {
        use std::os::unix::fs::PermissionsExt;
        let dir = paths::sdk_projects_dir().with_file_name("state/deleted-transcripts");
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        let files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert!(files.iter().all(|f| mode(f) == 0o600));
        files
    };
    let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    assert_eq!(marks().len(), 2);
    for mark in marks() {
        let file = std::fs::File::options().append(true).open(mark).unwrap();
        file.set_modified(long_ago).unwrap();
    }
    let line = json!({"type": "user", "uuid": "u1", "parentUuid": null, "sessionId": id, "message": {"role": "user", "content": "hi"}});
    std::fs::write(other.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    assert_eq!(sessions_store::delete_session(id, None), Ok(()));
    for mark in marks() {
        assert!(std::fs::metadata(mark).unwrap().modified().unwrap() > long_ago);
    }
    // Any other failure is the error, nothing dropped.
    assert_eq!(
        sessions_store::delete_session("nope", None),
        Err("Invalid sessionId: nope".into())
    );
}

#[test]
fn not_found_is_a_whole_word_any_case() {
    for (msg, want) in [
        ("Session x not found in any project directory", true),
        ("NOT FOUND", true),
        ("x: Not Found.", true),
        ("not found", true),
        ("not_found", false),
        ("notfound", false),
        ("cannot found", false),
        ("not foundation", false),
        ("is not found_", false),
        ("1not found", false),
        ("\u{e9}not found\u{e9}", true),
        ("not  found", false),
        ("Invalid sessionId: nope", false),
        ("EACCES: permission denied, open '/x/not found'", true),
    ] {
        assert_eq!(sessions_store::is_transcript_not_found(msg), want, "{msg}");
    }
}
