//! Private files that an interrupted save or an abandoned import left, removed
//! at the start of the server.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::{accounts, node_path, settings_import};

/// A save or a login's two writes take moments: an older file is nobody's.
const TEMP_AGE: Duration = Duration::from_secs(60 * 60);
/// An import waits for its questions to be answered.
const IMPORT_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Removes what is left in this user's folders.
pub fn sweep() {
    let now = SystemTime::now();
    sweep_accounts(&accounts::accounts_dir(), now);
    sweep_imports(&settings_import::imports_dir(), now);
}

fn names(dir: &str) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

/// Whether the plain file at `path` wasn't written for `age`.
fn is_old(path: &str, now: SystemTime, age: Duration) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| {
        m.is_file()
            && m.modified()
                .is_ok_and(|at| now.duration_since(at).is_ok_and(|d| d > age))
    })
}

/// `<file>.<pid>.<hex or ms>.tmp`.
fn is_temp_of(name: &str, file: &str) -> bool {
    let middle = name
        .strip_prefix(file)
        .and_then(|r| r.strip_prefix('.'))
        .and_then(|r| r.strip_suffix(".tmp"));
    middle
        .and_then(|m| m.split_once('.'))
        .is_some_and(|(pid, n)| {
            !pid.is_empty()
                && pid.bytes().all(|b| b.is_ascii_digit())
                && !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

fn remove(path: &str) {
    if std::fs::remove_file(Path::new(path)).is_ok() {
        tracing::info!("removed {path}: nothing uses it any more");
    }
}

/// The accounts' temp files, and the credentials of accounts that are gone.
/// Their folders stay: they can hold chats.
fn sweep_accounts(dir: &str, now: SystemTime) {
    for name in names(dir) {
        let path = node_path::join(&[dir, &name]);
        if is_temp_of(&name, "accounts.json") && is_old(&path, now, TEMP_AGE) {
            remove(&path);
        }
    }
    let profiles = node_path::join(&[dir, "profiles"]);
    // Before the accounts are read: one added meanwhile isn't among these.
    let folders = names(&profiles);
    let known = known_ids(&node_path::join(&[dir, "accounts.json"]));
    for id in folders {
        let folder = node_path::join(&[&profiles, &id]);
        for name in names(&folder) {
            let path = node_path::join(&[&folder, &name]);
            let left = is_temp_of(&name, ".credentials.json") && is_old(&path, now, TEMP_AGE);
            let gone = name == ".credentials.json"
                && id.starts_with("acc_")
                && known.as_ref().is_some_and(|k| !k.contains(&id))
                && is_old(&path, now, TEMP_AGE);
            if left || gone {
                remove(&path);
            }
        }
    }
}

/// The ids in the accounts file; `None` unless every entry says its own.
fn known_ids(file: &str) -> Option<HashSet<String>> {
    let text = std::fs::read_to_string(file).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let ids = v.get("profiles")?.as_array()?.iter();
    ids.map(|p| Some(p.get("id")?.as_str()?.to_owned()))
        .collect()
}

/// The backups of imports that were never finished.
fn sweep_imports(dir: &str, now: SystemTime) {
    for name in names(dir) {
        let path = node_path::join(&[dir, &name]);
        let ours = name.starts_with("imp_") && (name.ends_with(".json") || name.ends_with(".tmp"));
        if ours && is_old(&path, now, IMPORT_AGE) {
            remove(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn only_what_nobody_uses_goes() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, at) = (tmp.path(), tmp.path().to_str().unwrap());
        let accounts = r#"{"profiles":[{"id":"acc_1"}]}"#;
        put(dir, "accounts.json", accounts);
        put(dir, "accounts.json.12.0a1b2c3d4e5f.tmp", "x");
        put(dir, "accounts.json.bak.tmp", "x");
        for id in ["acc_1", "acc_2", "other"] {
            put(dir, &format!("profiles/{id}/.credentials.json"), "x");
            put(dir, &format!("profiles/{id}/projects/chat.jsonl"), "x");
        }
        put(
            dir,
            "profiles/acc_1/.credentials.json.12.0a1b2c3d4e5f.tmp",
            "x",
        );
        let has = |rel: &str| dir.join(rel).exists();

        // A save that is running now.
        let now = SystemTime::now() + Duration::from_secs(1);
        sweep_accounts(at, now);
        assert!(has("accounts.json.12.0a1b2c3d4e5f.tmp"));
        assert!(has("profiles/acc_1/.credentials.json.12.0a1b2c3d4e5f.tmp"));
        // An account whose entry isn't written yet.
        assert!(has("profiles/acc_2/.credentials.json"));

        // A list that isn't there or can't be read doesn't say who is gone.
        let late = now + TEMP_AGE;
        std::fs::remove_file(dir.join("accounts.json")).unwrap();
        sweep_accounts(at, late);
        assert!(has("profiles/acc_2/.credentials.json"));
        for unclear in ["", "{}", r#"{"profiles":[{"id":1}]}"#] {
            put(dir, "accounts.json", unclear);
            sweep_accounts(at, late);
            assert!(has("profiles/acc_2/.credentials.json"), "{unclear}");
        }
        put(dir, "accounts.json", accounts);

        sweep_accounts(at, late);
        assert!(!has("accounts.json.12.0a1b2c3d4e5f.tmp"));
        assert!(!has("profiles/acc_1/.credentials.json.12.0a1b2c3d4e5f.tmp"));
        assert!(!has("profiles/acc_2/.credentials.json"));
        for kept in [
            "accounts.json",
            "accounts.json.bak.tmp",
            "profiles/acc_1/.credentials.json",
            "profiles/acc_2/projects/chat.jsonl",
            "profiles/other/.credentials.json",
        ] {
            assert!(has(kept), "{kept}");
        }
    }

    #[test]
    fn an_import_has_a_day() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, at) = (tmp.path(), tmp.path().to_str().unwrap());
        for name in ["imp_1.json", "imp_1.json.9.123.tmp", "mine.json"] {
            put(dir, name, "x");
        }
        let now = SystemTime::now();
        sweep_imports(at, now + Duration::from_secs(60 * 60 * 23));
        assert_eq!(names(at).len(), 3);
        sweep_imports(at, now + Duration::from_secs(60 * 60 * 25));
        assert_eq!(names(at), ["mine.json"]);
    }
}
