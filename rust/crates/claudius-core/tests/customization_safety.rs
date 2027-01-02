//! A customization never overwrites or removes work that has no copy
//! elsewhere (GF248, GF249, GF442, GF444, GF496, GF804, GF967). The TS does in
//! each of these. Temporary folders only.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use claudius_core::customization_files::{Refused, change, drop_live_handles, plan, reviewed};
use claudius_core::customization_publish::publish_customization;
use claudius_core::customization_revert::{prepare_revert, revert_publish};
use claudius_core::customization_sync::{apply_safe_sync, compute_sync_status};
use claudius_core::customizations::{Store, sha1_hex};
use claudius_core::customizations_startup::run_customizations_upgrade_check;
use claudius_core::customize_runtime::is_running_inside_customization_mirror_for;
use serde_json::{Value, json};

struct World {
    tmp: tempfile::TempDir,
    store: Store,
}

const ID: &str = "cust_1";

impl World {
    /// A live source with `files`, and a customization copied from it.
    fn new(files: &[(&str, &str)]) -> World {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("home/.claude/.claudius/customizations");
        std::fs::create_dir_all(&root).unwrap();
        let w = World {
            store: Store::new(root.to_str().unwrap()),
            tmp,
        };
        let mut base = serde_json::Map::new();
        for (path, text) in files {
            write(&w.live(path), text);
            write(&w.mirror(path), text);
            base.insert((*path).into(), json!(sha1_hex(text.as_bytes())));
        }
        w.manifest(&json!({"version": 1, "createdAt": 5, "files": base}));
        let index =
            json!({"version": 1, "customizations": [{"id": ID, "name": "n"}], "publishes": []});
        write(&root.join("index.json"), &index.to_string());
        w
    }

    fn live(&self, rel: &str) -> PathBuf {
        self.tmp.path().join("live").join(rel)
    }

    fn mirror(&self, rel: &str) -> PathBuf {
        Path::new(&self.store.customization_src_dir(ID)).join(rel)
    }

    fn manifest_file(&self) -> PathBuf {
        Path::new(self.store.root())
            .join(ID)
            .join("base-manifest.json")
    }

    fn manifest(&self, v: &Value) {
        write(&self.manifest_file(), &v.to_string());
    }

    fn dir(&self) -> String {
        self.live("").to_str().unwrap().trim_end_matches('/').into()
    }

    fn publish(&self) -> anyhow::Result<Value> {
        publish_customization(&self.store, &self.dir(), ID)
    }

    fn active(&self) -> Vec<Value> {
        self.store.active_publishes_ordered().unwrap()
    }
}

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

fn refusal(r: anyhow::Result<impl std::fmt::Debug>) -> String {
    let e = r.unwrap_err();
    assert!(e.downcast_ref::<Refused>().is_some(), "{e}");
    e.to_string()
}

#[test]
fn a_publish_writes_only_what_was_edited() {
    let w = World::new(&[("edited", "1"), ("newer", "1"), ("same", "1")]);
    write(&w.mirror("edited"), "mine");
    write(&w.mirror("new"), "mine");
    write(&w.mirror(".claude/worktrees/w/a"), "old");
    write(&w.mirror(".claudius/claudiusd.state"), "old");
    write(&w.live("newer"), "2");
    let diff = plan(&w.store, &w.dir(), ID).unwrap().to_diff();
    assert_eq!(
        (&diff["changedFiles"], &diff["addedFiles"]),
        (&json!(1), &json!(1))
    );
    let record = w.publish().unwrap();
    assert_eq!(record["files"].as_array().unwrap().len(), 2);
    assert_eq!(record.get("inProgress"), None);
    assert_eq!(read(&w.live("edited")), "mine");
    assert_eq!(read(&w.live("new")), "mine");
    assert_eq!(read(&w.live("newer")), "2", "not edited here");
    assert!(!w.live(".claude").exists() && !w.live(".claudius").exists());

    // A link is refused before anything is written.
    write(&w.mirror("link"), "mine");
    std::os::unix::fs::symlink(w.live("same"), w.live("link")).unwrap();
    assert!(refusal(w.publish()).contains("link"));
    assert_eq!((w.active().len(), read(&w.live("same"))), (1, "1".into()));
    std::fs::remove_file(w.live("link")).unwrap();
    std::fs::remove_file(w.mirror("link")).unwrap();

    // Its own earlier publish is no conflict.
    write(&w.mirror("edited"), "mine 2");
    w.publish().unwrap();
    assert_eq!(read(&w.live("edited")), "mine 2");
}

#[test]
fn a_conflict_refuses_the_publish_until_it_was_looked_at() {
    let w = World::new(&[("a", "1"), ("both", "1")]);
    write(&w.mirror("a"), "mine");
    write(&w.mirror("both"), "mine");
    write(&w.live("both"), "theirs");
    assert!(refusal(w.publish()).contains("both"));
    assert_eq!(
        (read(&w.live("a")), read(&w.live("both"))),
        ("1".into(), "theirs".into())
    );
    assert!(w.active().is_empty());

    // "Auto-fix" got it, and merged it.
    reviewed(w.store.root(), ID, "both", Some(&sha1_hex(b"theirs")));
    write(&w.mirror("both"), "theirs and mine");
    write(&w.live("both"), "theirs 2");
    refusal(w.publish());
    write(&w.live("both"), "theirs");
    w.publish().unwrap();
    assert_eq!(read(&w.live("both")), "theirs and mine");
}

#[test]
fn a_publish_that_stops_half_way_can_be_reverted() {
    let w = World::new(&[("a", "1"), ("dir/b", "1")]);
    write(&w.mirror("a"), "mine");
    write(&w.mirror("dir/b"), "mine");
    let lock = |mode| {
        std::fs::set_permissions(w.live("dir"), std::fs::Permissions::from_mode(mode)).unwrap();
    };
    lock(0o555);
    let e = w.publish();
    lock(0o755);
    if e.is_ok() {
        return; // root writes anywhere
    }
    assert_eq!(read(&w.live("a")), "mine");
    let active = w.active();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["files"].as_array().unwrap().len(), 2);
    let snapshot = Path::new(active[0]["snapshotDir"].as_str().unwrap());
    assert_eq!(
        (read(&snapshot.join("a")), read(&snapshot.join("dir/b"))),
        ("1".into(), "1".into())
    );
    assert!(refusal(w.publish()).contains("Revert it"));
    assert_eq!(
        prepare_revert(&w.store, &w.dir(), &active[0]).unwrap(),
        None
    );
}

#[tokio::test]
async fn a_restart_leaves_a_publish_and_later_edits() {
    let w = World::new(&[("a", "1"), ("other", "1")]);
    write(&w.mirror("a"), "mine");
    let id = w.publish().unwrap()["id"].clone();
    write(&w.live("other"), "2");
    let check = || async {
        run_customizations_upgrade_check(&w.store, &w.dir(), "/nonexistent/node")
            .await
            .unwrap();
        w.active().len()
    };
    assert_eq!(check().await, 1, "another file changed");
    write(&w.live("a"), "mine, edited");
    assert_eq!(check().await, 1);
    assert_eq!(read(&w.live("a")), "mine, edited");
    // Somebody else put the original back.
    write(&w.live("a"), "1");
    assert_eq!(check().await, 0);
    let p = w.store.list_publishes(Some(ID)).unwrap();
    assert_eq!(
        (&p[0]["id"], &p[0]["revertReason"]),
        (&id, &json!("stale_at_upgrade"))
    );
}

#[test]
fn a_revert_keeps_later_edits_and_newer_publishes() {
    let w = World::new(&[("a", "1")]);
    write(&w.mirror("a"), "mine");
    let first = w.publish().unwrap();
    write(&w.live("a"), "mine, edited");
    let kept = prepare_revert(&w.store, &w.dir(), &first).unwrap().unwrap();
    assert_eq!(read(&Path::new(&kept).join("a")), "mine, edited");
    assert!(
        !kept.starts_with(&w.store.customization_dir(ID)),
        "a delete would take it"
    );

    write(&w.live("a"), "mine");
    write(&w.mirror("a"), "mine 2");
    let second = w.publish().unwrap();
    let why = refusal(prepare_revert(&w.store, &w.dir(), &first));
    assert!(why.contains(second["id"].as_str().unwrap()), "{why}");
    assert_eq!(prepare_revert(&w.store, &w.dir(), &second).unwrap(), None);

    let snapshot = Path::new(second["snapshotDir"].as_str().unwrap()).join("a");
    std::fs::remove_file(snapshot).unwrap();
    refusal(prepare_revert(&w.store, &w.dir(), &second));
}

/// GF987: the script deletes each live file before it copies the original
/// back, so an original that is missing, unreadable or another one is found
/// before it runs: the refusal names it, and nothing has changed.
#[test]
fn a_missing_original_stops_a_revert_before_any_file() {
    let w = World::new(&[("a", "1"), ("b", "1")]);
    write(&w.mirror("a"), "mine");
    write(&w.mirror("b"), "mine");
    let p = w.publish().unwrap();
    let snapshot = Path::new(p["snapshotDir"].as_str().unwrap()).join("b");
    let aside = w.tmp.path().join("aside");
    let refused = |what: &str| {
        let why = refusal(prepare_revert(&w.store, &w.dir(), &p));
        assert!(why.contains(" b "), "{what}: {why}");
        assert!(why.contains("Nothing was changed"), "{what}: {why}");
        assert_eq!(
            (read(&w.live("a")), read(&w.live("b"))),
            ("mine".into(), "mine".into())
        );
        assert_eq!(w.active()[0]["id"], p["id"], "{what}");
    };
    std::fs::rename(&snapshot, &aside).unwrap();
    refused("missing");
    std::fs::create_dir(&snapshot).unwrap();
    refused("not a file");
    std::fs::remove_dir(&snapshot).unwrap();
    write(&snapshot, "another");
    refused("damaged");
    std::fs::rename(&aside, &snapshot).unwrap();
    assert_eq!(prepare_revert(&w.store, &w.dir(), &p).unwrap(), None);
}

/// The real script reads the records this writes.
#[tokio::test]
async fn the_ts_script_reverts_a_publish_made_here() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bin/claudius-revert");
    let home = tempfile::tempdir().unwrap();
    // It finds the index by HOME alone.
    let node = home.path().join("node");
    let w = World::new(&[("a", "1")]);
    std::fs::write(
        &node,
        format!(
            "#!/bin/sh\nHOME='{}' exec node \"$@\"\n",
            w.tmp.path().join("home").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(w.live("bin")).unwrap();
    std::fs::copy(&script, w.live("bin/claudius-revert")).unwrap();
    write(&w.mirror("a"), "mine");
    write(&w.mirror("new"), "mine");
    let id = w.publish().unwrap()["id"].as_str().unwrap().to_owned();
    let out = revert_publish(node.to_str().unwrap(), &w.dir(), &id).await;
    if let Err(e) = &out
        && e.message.contains("not found")
    {
        eprintln!("skipped: no node");
        return;
    }
    assert!(out.is_ok(), "{out:?}");
    assert_eq!(read(&w.live("a")), "1");
    assert!(!w.live("new").exists());
    assert!(w.active().is_empty());
}

#[test]
fn without_a_manifest_nothing_counts_as_unedited() {
    let w = World::new(&[("a", "1"), ("b", "1")]);
    write(&w.mirror("a"), "mine");
    write(&w.mirror("own"), "mine");
    write(&w.live("a"), "2");
    for manifest in [None, Some(r#"{"version":2,"files":{"a":"x"}}"#)] {
        match manifest {
            None => std::fs::remove_file(w.manifest_file()).unwrap(),
            Some(text) => write(&w.manifest_file(), text),
        }
        let on_disk = std::fs::read_to_string(w.manifest_file()).ok();
        let status = compute_sync_status(&w.store, &w.dir(), ID).unwrap();
        assert!(status.entries.iter().all(|e| !e.verdict.is_safe()));
        assert_eq!(std::fs::read_to_string(w.manifest_file()).ok(), on_disk);
        assert!(refusal(w.publish()).contains('a'));
        apply_safe_sync(&w.store, &w.dir(), ID).unwrap();
        assert_eq!(
            (read(&w.mirror("a")), read(&w.mirror("own"))),
            ("mine".into(), "mine".into())
        );
        if manifest.is_some() {
            assert_eq!(std::fs::read_to_string(w.manifest_file()).ok(), on_disk);
        }
    }
}

/// Published, synced, reverted, synced again: the edit is still there.
#[test]
fn a_reverted_publish_stays_an_edit() {
    let w = World::new(&[("a", "1")]);
    write(&w.mirror("a"), "mine");
    write(&w.mirror("new"), "mine");
    let id = w.publish().unwrap()["id"].as_str().unwrap().to_owned();
    apply_safe_sync(&w.store, &w.dir(), ID).unwrap();
    write(&w.live("a"), "1");
    std::fs::remove_file(w.live("new")).unwrap();
    w.store.mark_publish_reverted(&id, None).unwrap();
    apply_safe_sync(&w.store, &w.dir(), ID).unwrap();
    assert_eq!(read(&w.mirror("a")), "mine");
    assert_eq!(read(&w.mirror("new")), "mine");
    assert_eq!(plan(&w.store, &w.dir(), ID).unwrap().write.len(), 2);
}

/// A file that couldn't be synced isn't the user's edit afterwards.
#[test]
fn a_failed_sync_doesnt_look_like_an_edit() {
    let w = World::new(&[("dir/a", "1")]);
    write(&w.live("dir/a"), "2");
    let lock = |mode| {
        std::fs::set_permissions(w.mirror("dir"), std::fs::Permissions::from_mode(mode)).unwrap();
    };
    lock(0o555);
    let applied = apply_safe_sync(&w.store, &w.dir(), ID);
    lock(0o755);
    applied.unwrap();
    if read(&w.mirror("dir/a")) == "2" {
        return; // root writes anywhere
    }
    let plan = plan(&w.store, &w.dir(), ID).unwrap();
    assert!(
        plan.write.is_empty() && plan.conflicts.is_empty(),
        "{plan:?}"
    );
}

#[test]
fn an_old_copy_loses_its_hold_on_the_real_checkout() {
    let w = World::new(&[("a", "1")]);
    write(&w.live(".git"), "gitdir: /x");
    write(&w.mirror(".git"), "gitdir: /x");
    write(&w.live(".claudius/claudiusd.state"), "pid 1");
    write(&w.mirror(".claudius/claudiusd.state"), "pid 2");
    let src = w.store.customization_src_dir(ID);
    drop_live_handles(&w.dir(), &src);
    assert!(!w.mirror(".git").exists());
    assert_eq!(
        read(&w.mirror(".claudius/claudiusd.state")),
        "pid 2",
        "its own daemon's"
    );
    write(&w.mirror(".claudius/claudiusd.state"), "pid 1");
    let own = [
        ".claudius/access-token",
        ".claudius/sdk-updater/env",
        ".env",
        ".env.local",
    ];
    for rel in own {
        write(&w.live(rel), "marker");
        write(&w.mirror(rel), "marker");
    }
    for rel in [".env.test", ".env.example"] {
        write(&w.live(rel), "the checkout's");
    }
    write(&w.mirror(".env.test"), "the copy's");
    write(&w.mirror(".env.example"), "the checkout's");
    drop_live_handles(&w.dir(), &src);
    for rel in own {
        assert!(!w.mirror(rel).exists(), "{rel}");
        assert!(w.live(rel).exists(), "{rel}");
    }
    assert!(w.mirror(".env.test").exists() && w.mirror(".env.example").exists());
    assert!(!w.mirror(".claudius/claudiusd.state").exists());
    assert!(w.live(".claudius/claudiusd.state").exists());
}

#[test]
fn a_mirror_behind_a_link_is_a_mirror() {
    let w = World::new(&[("a", "1")]);
    let home = w.tmp.path().join("home");
    let real = w.tmp.path().join("elsewhere");
    std::fs::rename(home.join(".claude"), &real).unwrap();
    std::os::unix::fs::symlink(&real, home.join(".claude")).unwrap();
    let cwd = std::fs::canonicalize(w.mirror("")).unwrap();
    let inside = |live: &Path| {
        is_running_inside_customization_mirror_for(live.to_str().unwrap(), w.store.root())
    };
    assert!(inside(&cwd));
    assert!(!inside(&w.live("")));
}

#[test]
fn one_change_at_a_time() {
    let first = change("publish").unwrap();
    assert!(change("revert").err().unwrap().0.contains("publish"));
    drop(first);
    assert!(change("revert").is_ok());
}
