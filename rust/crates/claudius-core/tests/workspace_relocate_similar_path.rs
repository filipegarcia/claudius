//! CC 2.1.352 parity tests for `workspace_relocate` — port of
//! `tests/unit/cc-parity-2.1.352-relocate-similar-path.test.ts`.
//!
//! `/x/my-app` and `/x/my_app` encode to the same `~/.claude/projects/<encoded>/`
//! folder, so moving one workspace's sessions must check each transcript's
//! recorded cwd (tail `relocated` stamp, else first `cwd` line, else
//! `sessions.cwd`) and leave the sibling's transcripts, DB rows, and assets
//! intact. Also covers case-insensitive ownership on macOS/Windows vs
//! case-sensitive on Linux.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};

use claudius_core::db::{self, Mode};
use claudius_core::paths;
use claudius_core::workspace_relocate::{
    RelocatePlatform, RelocateResult, SessionKey, list_workspace_session_ids,
    relocate_workspace_sessions, set_relocate_platform_for_test,
};
use serde_json::{Value, json};

const MINE: &str = "11111111-1111-4111-8111-111111111111";
const THEIRS: &str = "22222222-2222-4222-8222-222222222222";
const ADOPTED: &str = "33333333-3333-4333-8333-333333333333";
const MINE_DB_ONLY: &str = "44444444-4444-4444-8444-444444444444";
const THEIRS_DB_ONLY: &str = "55555555-5555-4555-8555-555555555555";
const CASE_ID: &str = "66666666-6666-4666-8666-666666666666";

struct Fixture {
    home: PathBuf,
    my_app: String,
    my_underscore_app: String,
    new_root: String,
}

impl Fixture {
    fn new(home: &Path, tag: &str) -> Self {
        let parent = home.join(tag);
        let my_app = parent.join("my-app");
        let my_underscore_app = parent.join("my_app");
        let new_root = parent.join("moved");
        for d in [&my_app, &my_underscore_app, &new_root] {
            fs::create_dir_all(d).unwrap();
        }
        let f = Self {
            home: home.to_path_buf(),
            my_app: my_app.to_str().unwrap().to_owned(),
            my_underscore_app: my_underscore_app.to_str().unwrap().to_owned(),
            new_root: new_root.to_str().unwrap().to_owned(),
        };
        assert_eq!(
            f.project_dir(&f.my_app),
            f.project_dir(&f.my_underscore_app)
        );

        let dir = f.project_dir(&f.my_app);
        fs::create_dir_all(dir.join(MINE).join("subagents")).unwrap();
        fs::create_dir_all(dir.join(THEIRS).join("subagents")).unwrap();
        fs::write(
            dir.join(format!("{MINE}.jsonl")),
            transcript(MINE, &f.my_app, "mine"),
        )
        .unwrap();
        fs::write(
            dir.join(MINE).join("subagents").join("agent-a.jsonl"),
            "{}\n",
        )
        .unwrap();
        fs::write(
            dir.join(format!("{THEIRS}.jsonl")),
            transcript(THEIRS, &f.my_underscore_app, "theirs"),
        )
        .unwrap();
        fs::write(
            dir.join(THEIRS).join("subagents").join("agent-b.jsonl"),
            "{}\n",
        )
        .unwrap();
        fs::write(
            dir.join(format!("{ADOPTED}.jsonl")),
            format!(
                "{}{}\n",
                transcript(ADOPTED, "/somewhere/else", "adopted"),
                json!({"type": "relocated", "sessionId": ADOPTED, "relocatedCwd": &f.my_app})
            ),
        )
        .unwrap();
        fs::create_dir_all(dir.join("assets").join("ab")).unwrap();
        fs::write(dir.join("assets/ab/mine.png"), "png-mine").unwrap();
        fs::write(dir.join("assets/ab/theirs.png"), "png-theirs").unwrap();

        let db = db::open_db(&f.my_app, Mode::ReadWrite).unwrap();
        db.with(|conn| {
            let mut ins = conn.prepare(
                "INSERT INTO sessions(id, cwd, title, model, created_at, updated_at, last_seen_at) VALUES (?, ?, ?, NULL, 1, 1, 1)",
            )?;
            ins.execute((MINE, &f.my_app, "My title"))?;
            ins.execute((MINE_DB_ONLY, &f.my_app, "My DB-only"))?;
            ins.execute((THEIRS, &f.my_underscore_app, "Their title"))?;
            ins.execute((THEIRS_DB_ONLY, &f.my_underscore_app, "Their DB-only"))?;

            let mut draft = conn.prepare(
                "INSERT INTO prompt_drafts(session_id, text, updated_at) VALUES (?, ?, 1)",
            )?;
            draft.execute((MINE, "my draft"))?;
            draft.execute((THEIRS, "their draft"))?;

            let mut commit = conn.prepare(
                "INSERT INTO commit_drafts(cwd, message, updated_at) VALUES (?, ?, 1)",
            )?;
            commit.execute((&f.my_app, "my commit"))?;
            commit.execute((&f.my_underscore_app, "their commit"))?;

            let mut asset = conn.prepare(
                "INSERT INTO assets(hash, media_type, size_bytes, first_seen_ms, last_seen_ms) VALUES (?, 'image/png', 3, 1, 1)",
            )?;
            asset.execute(["mine-hash"])?;
            asset.execute(["theirs-hash"])?;

            let mut use_stmt = conn.prepare(
                "INSERT INTO asset_uses(asset_hash, session_id, message_uuid, ordinal, occurred_ms) VALUES (?, ?, 'u', 0, 1)",
            )?;
            use_stmt.execute(("mine-hash", MINE))?;
            use_stmt.execute(("theirs-hash", THEIRS))?;

            conn.execute(
                "INSERT INTO loop_ticks(session_id, tool_use_id, prompt, fired_at, created_at) VALUES (?, 't', 'p', 1, 1)",
                [THEIRS],
            )?;
            conn.execute(
                "INSERT INTO ui_state(key, value) VALUES ('open_tabs', ?)",
                [json!([THEIRS]).to_string()],
            )?;
            conn.execute(
                "INSERT INTO db_agents(name, definition_json, updated_at) VALUES ('reviewer', '{}', 1)",
                [],
            )?;
            conn.execute(
                "INSERT INTO mcp_needs_auth_notified(server_name, notified_at) VALUES ('linear', 1)",
                [],
            )?;
            conn.execute(
                "INSERT INTO notifications(id, session_id, kind, title, created_at) VALUES ('n-global', NULL, 'info', 'hi', 1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        drop(db);
        f.close_dbs();
        f
    }

    fn project_dir(&self, root: &str) -> PathBuf {
        self.home
            .join(".claude")
            .join("projects")
            .join(paths::encode_project_dir(root))
    }

    fn close_dbs(&self) {
        db::close_db(&self.my_app);
        db::close_db(&self.my_underscore_app);
        db::close_db(&self.new_root);
    }
}

fn transcript(session_id: &str, cwd: &str, prompt: &str) -> String {
    let l1 = json!({"type": "file-history-snapshot", "messageId": "m0", "snapshot": {}});
    let l2 = json!({
        "parentUuid": null,
        "isSidechain": false,
        "type": "user",
        "message": {"role": "user", "content": prompt},
        "uuid": format!("{}-0000-4000-8000-000000000001", &session_id[..8]),
        "timestamp": "2026-12-01T10:00:00.000Z",
        "cwd": cwd,
        "sessionId": session_id,
    });
    format!("{l1}\n{l2}\n")
}

fn sorted_ids(root: &str) -> Vec<String> {
    let mut ids: Vec<String> = list_workspace_session_ids(root, None)
        .unwrap()
        .into_iter()
        .map(|k| match k {
            SessionKey::Str(s) => s,
            other => panic!("unexpected key: {other:?}"),
        })
        .collect();
    ids.sort();
    ids
}

#[test]
fn similar_path_and_case_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    assert!(paths::set_home_override(home.clone()));

    // 1. Counting only includes own sessions.
    {
        let f = Fixture::new(&home, "case1");
        assert_eq!(sorted_ids(&f.my_app), [MINE, ADOPTED, MINE_DB_ONLY]);
        assert_eq!(sorted_ids(&f.my_underscore_app), [THEIRS, THEIRS_DB_ONLY]);
        f.close_dbs();
    }

    // 2. Relocating my-app moves its transcripts, stamps them, copies assets, leaves my_app untouched,
    //    and splits the shared DB cleanly while keeping workspace-wide state on both sides.
    {
        let f = Fixture::new(&home, "case2");
        let old_dir = f.project_dir(&f.my_app);
        let new_dir = f.project_dir(&f.new_root);
        let theirs_before = fs::read_to_string(old_dir.join(format!("{THEIRS}.jsonl"))).unwrap();

        let res = relocate_workspace_sessions(&f.my_app, &f.new_root).unwrap();
        assert_eq!(
            res,
            RelocateResult {
                moved: 2,
                skipped: 1,
                failed: vec![],
                data_error: None,
            }
        );

        // Sibling: byte-identical, still in place, sidecar too.
        assert_eq!(
            fs::read_to_string(old_dir.join(format!("{THEIRS}.jsonl"))).unwrap(),
            theirs_before
        );
        assert_eq!(
            fs::read_to_string(old_dir.join(THEIRS).join("subagents/agent-b.jsonl")).unwrap(),
            "{}\n"
        );
        assert!(!new_dir.join(format!("{THEIRS}.jsonl")).exists());

        // Ours (including adopted) moved + stamped.
        for id in [MINE, ADOPTED] {
            assert!(!old_dir.join(format!("{id}.jsonl")).exists());
            let content = fs::read_to_string(new_dir.join(format!("{id}.jsonl"))).unwrap();
            let last: Value =
                serde_json::from_str(content.trim_end().lines().last().unwrap()).unwrap();
            assert_eq!(
                last,
                json!({"type": "relocated", "sessionId": id, "relocatedCwd": &f.new_root})
            );
        }
        assert_eq!(
            fs::read_to_string(new_dir.join(MINE).join("subagents/agent-a.jsonl")).unwrap(),
            "{}\n"
        );

        // Assets copied, not moved.
        assert_eq!(
            fs::read_to_string(new_dir.join("assets/ab/mine.png")).unwrap(),
            "png-mine"
        );
        assert_eq!(
            fs::read_to_string(old_dir.join("assets/ab/theirs.png")).unwrap(),
            "png-theirs"
        );

        // Counts after move.
        assert_eq!(sorted_ids(&f.my_underscore_app), [THEIRS, THEIRS_DB_ONLY]);
        assert!(sorted_ids(&f.my_app).is_empty());

        // Shared DB survives with sibling's rows; destination gets ours; workspace-wide state on both.
        assert!(old_dir.join(".claudius.db").exists());
        f.close_dbs();

        let src = db::open_db(&f.my_underscore_app, Mode::ReadOnly).unwrap();
        src.with(|c| {
            let sessions: Vec<(String, String, String)> = c
                .prepare("SELECT id, cwd, title FROM sessions ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            assert_eq!(
                sessions,
                vec![
                    (
                        THEIRS.into(),
                        f.my_underscore_app.clone(),
                        "Their title".into()
                    ),
                    (
                        THEIRS_DB_ONLY.into(),
                        f.my_underscore_app.clone(),
                        "Their DB-only".into()
                    ),
                ]
            );
            let drafts: Vec<(String, String)> = c
                .prepare("SELECT session_id, text FROM prompt_drafts")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            assert_eq!(drafts, vec![(THEIRS.into(), "their draft".into())]);
            let commits: Vec<(String, String)> = c
                .prepare("SELECT cwd, message FROM commit_drafts")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            assert_eq!(
                commits,
                vec![(f.my_underscore_app.clone(), "their commit".into())]
            );
            let uses: Vec<String> = c
                .prepare("SELECT asset_hash FROM asset_uses")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            assert_eq!(uses, vec!["theirs-hash"]);
            let ticks: Vec<String> = c
                .prepare("SELECT session_id FROM loop_ticks")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            assert_eq!(ticks, vec![THEIRS]);
            Ok(())
        })
        .unwrap();

        let dst = db::open_db(&f.new_root, Mode::ReadOnly).unwrap();
        dst.with(|c| {
            let sessions: Vec<(String, String, String)> = c
                .prepare("SELECT id, cwd, title FROM sessions ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            assert_eq!(
                sessions,
                vec![
                    (MINE.into(), f.new_root.clone(), "My title".into()),
                    (MINE_DB_ONLY.into(), f.new_root.clone(), "My DB-only".into()),
                ]
            );
            let drafts: Vec<(String, String)> = c
                .prepare("SELECT session_id, text FROM prompt_drafts")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            assert_eq!(drafts, vec![(MINE.into(), "my draft".into())]);
            let commits: Vec<(String, String)> = c
                .prepare("SELECT cwd, message FROM commit_drafts")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            assert_eq!(commits, vec![(f.new_root.clone(), "my commit".into())]);
            let uses: Vec<(String, String)> = c
                .prepare("SELECT asset_hash, session_id FROM asset_uses")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            assert_eq!(uses, vec![("mine-hash".into(), MINE.into())]);
            let assets: Vec<String> = c
                .prepare("SELECT hash FROM assets")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            assert_eq!(assets, vec!["mine-hash"]);
            let tick_count: i64 =
                c.query_row("SELECT COUNT(*) FROM loop_ticks", [], |r| r.get(0))?;
            assert_eq!(tick_count, 0);
            Ok(())
        })
        .unwrap();

        // Workspace-wide state copied to dst and kept in src.
        for handle in [&src, &dst] {
            handle
                .with(|c| {
                    let ui: String = c.query_row(
                        "SELECT value FROM ui_state WHERE key = 'open_tabs'",
                        [],
                        |r| r.get(0),
                    )?;
                    assert_eq!(ui, json!([THEIRS]).to_string());
                    let agent: String =
                        c.query_row("SELECT name FROM db_agents", [], |r| r.get(0))?;
                    assert_eq!(agent, "reviewer");
                    let mcp: String =
                        c.query_row("SELECT server_name FROM mcp_needs_auth_notified", [], |r| {
                            r.get(0)
                        })?;
                    assert_eq!(mcp, "linear");
                    let notif: String =
                        c.query_row("SELECT id FROM notifications", [], |r| r.get(0))?;
                    assert_eq!(notif, "n-global");
                    Ok(())
                })
                .unwrap();
        }
        drop(src);
        drop(dst);
        f.close_dbs();
    }

    // 3. A sibling with only DB state (no transcripts) keeps it.
    {
        let f = Fixture::new(&home, "case3");
        let dir = f.project_dir(&f.my_app);
        fs::remove_file(dir.join(format!("{THEIRS}.jsonl"))).unwrap();
        fs::remove_dir_all(dir.join(THEIRS)).unwrap();

        let res = relocate_workspace_sessions(&f.my_app, &f.new_root).unwrap();
        assert_eq!(res.data_error, None);
        assert!(dir.join(".claudius.db").exists());
        f.close_dbs();

        let src = db::open_db(&f.my_underscore_app, Mode::ReadOnly).unwrap();
        src.with(|c| {
            let ids: Vec<String> = c
                .prepare("SELECT id FROM sessions ORDER BY id")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            assert_eq!(ids, vec![THEIRS, THEIRS_DB_ONLY]);
            Ok(())
        })
        .unwrap();
        drop(src);
        f.close_dbs();
    }

    // 4. Relocating the sibling instead leaves my-app's sessions alone.
    {
        let f = Fixture::new(&home, "case4");
        let res = relocate_workspace_sessions(&f.my_underscore_app, &f.new_root).unwrap();
        assert_eq!(
            res,
            RelocateResult {
                moved: 1,
                skipped: 2,
                failed: vec![],
                data_error: None,
            }
        );
        assert_eq!(sorted_ids(&f.my_app), [MINE, ADOPTED, MINE_DB_ONLY]);
        assert_eq!(sorted_ids(&f.new_root), [THEIRS, THEIRS_DB_ONLY]);
        f.close_dbs();
    }

    // 5. A transcript that fails to move keeps its DB rows in the source.
    {
        let f = Fixture::new(&home, "case5");
        let new_dir = f.project_dir(&f.new_root);
        fs::create_dir_all(&new_dir).unwrap();
        fs::write(
            new_dir.join(format!("{MINE}.jsonl")),
            transcript(MINE, &f.new_root, "clash"),
        )
        .unwrap();

        let res = relocate_workspace_sessions(&f.my_app, &f.new_root).unwrap();
        assert_eq!(res.moved, 1);
        assert_eq!(res.skipped, 1);
        assert_eq!(res.failed.len(), 1);
        assert_eq!(res.failed[0].0, MINE);
        assert_eq!(res.data_error, None);
        assert!(
            f.project_dir(&f.my_app)
                .join(format!("{MINE}.jsonl"))
                .exists()
        );
        f.close_dbs();

        let src = db::open_db(&f.my_app, Mode::ReadOnly).unwrap();
        src.with(|c| {
            let cwd: String =
                c.query_row("SELECT cwd FROM sessions WHERE id = ?", [MINE], |r| {
                    r.get(0)
                })?;
            assert_eq!(cwd, f.my_app);
            let draft: String = c.query_row(
                "SELECT text FROM prompt_drafts WHERE session_id = ?",
                [MINE],
                |r| r.get(0),
            )?;
            assert_eq!(draft, "my draft");
            Ok(())
        })
        .unwrap();
        let dst = db::open_db(&f.new_root, Mode::ReadOnly).unwrap();
        dst.with(|c| {
            let mine_count: i64 =
                c.query_row("SELECT COUNT(*) FROM sessions WHERE id = ?", [MINE], |r| {
                    r.get(0)
                })?;
            assert_eq!(mine_count, 0);
            let db_only_cwd: String = c.query_row(
                "SELECT cwd FROM sessions WHERE id = ?",
                [MINE_DB_ONLY],
                |r| r.get(0),
            )?;
            assert_eq!(db_only_cwd, f.new_root);
            Ok(())
        })
        .unwrap();
        drop(src);
        drop(dst);
        f.close_dbs();
    }

    // 6. Large transcripts: cwd after a 200KB head line, stamp beyond the first 64KB.
    {
        let f = Fixture::new(&home, "case6");
        let dir = f.project_dir(&f.my_app);
        let huge = json!({
            "type": "file-history-snapshot",
            "messageId": "big",
            "blob": "x".repeat(200_000),
        })
        .to_string();
        fs::write(
            dir.join(format!("{THEIRS}.jsonl")),
            format!(
                "{huge}\n{}",
                transcript(THEIRS, &f.my_underscore_app, "theirs")
            ),
        )
        .unwrap();
        fs::write(
            dir.join(format!("{ADOPTED}.jsonl")),
            format!(
                "{}{huge}\n{}\n",
                transcript(ADOPTED, "/somewhere/else", "adopted"),
                json!({"type": "relocated", "sessionId": ADOPTED, "relocatedCwd": &f.my_app})
            ),
        )
        .unwrap();

        let res = relocate_workspace_sessions(&f.my_app, &f.new_root).unwrap();
        assert_eq!(
            res,
            RelocateResult {
                moved: 2,
                skipped: 1,
                failed: vec![],
                data_error: None,
            }
        );
        assert!(dir.join(format!("{THEIRS}.jsonl")).exists());
        assert!(
            f.project_dir(&f.new_root)
                .join(format!("{ADOPTED}.jsonl"))
                .exists()
        );
        f.close_dbs();
    }

    // 7. Transcript with no recorded cwd falls back to its sessions.cwd row.
    {
        let f = Fixture::new(&home, "case7");
        let dir = f.project_dir(&f.my_app);
        let bare = format!(
            "{}\n",
            json!({"type": "file-history-snapshot", "messageId": "m0", "snapshot": {}})
        );
        fs::write(dir.join(format!("{THEIRS}.jsonl")), &bare).unwrap();
        fs::write(dir.join(format!("{MINE}.jsonl")), &bare).unwrap();

        assert_eq!(sorted_ids(&f.my_app), [MINE, ADOPTED, MINE_DB_ONLY]);
        let res = relocate_workspace_sessions(&f.my_app, &f.new_root).unwrap();
        assert_eq!(
            res,
            RelocateResult {
                moved: 2,
                skipped: 1,
                failed: vec![],
                data_error: None,
            }
        );
        assert!(dir.join(format!("{THEIRS}.jsonl")).exists());
        assert!(
            f.project_dir(&f.new_root)
                .join(format!("{MINE}.jsonl"))
                .exists()
        );
        f.close_dbs();
    }

    // 8. Case-only path difference: macOS & Windows = same project; Linux = different project.
    for (tag, platform, expect_moved, expect_skipped) in [
        ("case_darwin", RelocatePlatform::Darwin, 1u64, 0u64),
        ("case_win32", RelocatePlatform::Win32, 1u64, 0u64),
        ("case_linux", RelocatePlatform::Linux, 0u64, 1u64),
    ] {
        set_relocate_platform_for_test(Some(platform));
        let lower = home.join(tag).join("gone/code/myapp");
        let upper = home.join(tag).join("gone/Code/MyApp");
        let dst_root = home.join(tag).join("dst");
        fs::create_dir_all(&dst_root).unwrap();
        let lower_s = lower.to_str().unwrap();
        let upper_s = upper.to_str().unwrap();
        let dst_s = dst_root.to_str().unwrap();

        let dir = home
            .join(".claude/projects")
            .join(paths::encode_project_dir(lower_s));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(format!("{CASE_ID}.jsonl")),
            transcript(CASE_ID, upper_s, "case"),
        )
        .unwrap();

        let listed = sorted_ids(lower_s);
        if expect_moved == 1 {
            assert_eq!(listed, vec![CASE_ID], "{tag}");
        } else {
            assert!(listed.is_empty(), "{tag}");
        }

        let res = relocate_workspace_sessions(lower_s, dst_s).unwrap();
        assert_eq!(
            res,
            RelocateResult {
                moved: expect_moved,
                skipped: expect_skipped,
                failed: vec![],
                data_error: None,
            },
            "{tag}"
        );
        let dst_file = home
            .join(".claude/projects")
            .join(paths::encode_project_dir(dst_s))
            .join(format!("{CASE_ID}.jsonl"));
        assert_eq!(dst_file.exists(), expect_moved == 1, "{tag}");
        assert_eq!(
            dir.join(format!("{CASE_ID}.jsonl")).exists(),
            expect_skipped == 1,
            "{tag}"
        );
    }
    set_relocate_platform_for_test(None);
}
