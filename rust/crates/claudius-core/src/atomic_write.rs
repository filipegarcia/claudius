//! The temp + rename save the TS config writers share step for step:
//! `writeSettings` (`settings.ts`), `mcp.ts` `writeJson` and
//! `writeKeybindings` (the last two from main's `d2955de1`, CC 2.1.319:
//! "settings and edited files ending up empty or cut off when the disk fills
//! during a save"). A plain `fs.writeFile` truncates the file before
//! writing it, so a full disk or a kill mid-write left it empty or cut off,
//! and a reader racing the write could see it half written.
//!
//! [`save`] runs the steps; each writer passes its own per-process counter
//! for the temp names (TS has a `writeSeq` per module). Only
//! [`crate::mcp_config`] calls it so far; `settings::write_settings_value`
//! runs the same steps inline.
//!
//! [`replace`] is the plainer save CC 2.1.335's store fix (f5c5aa40) gave
//! the updater settings (`writeUpdaterFile`) and the fork worktree index
//! (`writeIndex`): a random temp name, no symlink or mode handling.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::node_fs::{self, FsError, NodeError};

/// `` `${path}.${process.pid}.${randomBytes(4).toString("hex")}.tmp` ``.
pub fn random_temp_path(path: &str) -> String {
    let mut bytes = [0u8; 4];
    if getrandom::fill(&mut bytes).is_err() {
        // Only the name's uniqueness rides on it.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        bytes = nanos.to_be_bytes();
    }
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{path}.{}.{hex}.tmp", std::process::id())
}

/// `writeUpdaterFile` / `writeIndex`'s save, after their own `mkdir`:
/// `fs.writeFile(tmp, text, "utf8")` to [`random_temp_path`], then
/// `fs.rename(tmp, path)`; when either fails, `fs.unlink(tmp)` (its own
/// failure ignored) and that step's error. A symlink at `path` is replaced,
/// not written through, and the file takes the umask's mode.
pub fn replace(path: &str, text: &str) -> Result<(), FsError> {
    replace_if(path, text, || true).map(drop)
}

/// [`replace`], unless `still` says no once the new text is written, right
/// before it would take the old one's place. Whether it did.
pub fn replace_if(path: &str, text: &str, still: impl FnOnce() -> bool) -> Result<bool, FsError> {
    let tmp = random_temp_path(path);
    let done = node_fs::write_file(&tmp, text, 0o666).and_then(|()| {
        let go = still();
        if go {
            node_fs::rename(&tmp, path)?;
        }
        Ok(go)
    });
    if !matches!(done, Ok(true)) {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// `assertWithin(dir, `.${basename(path)}.tmp-${process.pid}-${seq++}`)`:
/// the temp file next to `path`, each call taking the next `n`.
pub fn temp_path(path: &Path, seq: &AtomicU64) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new("/"));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    dir.join(format!(
        ".{name}.tmp-{}-{}",
        std::process::id(),
        seq.fetch_add(1, Ordering::Relaxed)
    ))
}

/// The mode a temp file is created with: never more open than the file it
/// replaces (`old`), and writable. A new file has the umask's.
pub(crate) fn temp_mode(old: Option<&std::fs::Metadata>) -> u32 {
    #[cfg(unix)]
    if let Some(old) = old {
        use std::os::unix::fs::PermissionsExt;
        return old.permissions().mode() & 0o777 | 0o200;
    }
    let _ = old;
    0o666
}

/// Save `body` as `path` (an absolute, resolved path):
/// 1. `fs.mkdir(dirname(path), { recursive: true })`;
/// 2. `fs.lstat(path)`, any failure meaning there is no file;
/// 3. a symlink is written through in place (`fs.writeFile(path)`): a
///    rename would replace a dotfiles link with a plain file, so this one
///    case gives up atomicity;
/// 4. otherwise the body goes to [`temp_path`], which takes the old file's
///    `mode & 0o777` ([`temp_mode`], then a `chmod`, only when there was a
///    file), and is renamed over `path`;
/// 5. a failed write, chmod or rename removes the temp (`fs.rm(tmp,
///    { force: true })`, whose own failure is ignored: a directory there
///    stays, as `rm` without `recursive` refuses it) and fails with that
///    step's error.
///
/// Every error is Node's (`EACCES: permission denied, open '<tmp>'`).
pub fn save(path: &Path, body: &[u8], seq: &AtomicU64) -> Result<(), NodeError> {
    let dir = path.parent().unwrap_or(Path::new("/"));
    node_fs::sys::mkdir_recursive(dir)?;
    let meta = node_fs::sys::lstat(path).ok();
    if meta.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
        return node_fs::sys::write_file(path, body);
    }
    let tmp = temp_path(path, seq);
    let replaced = (|| {
        node_fs::sys::write_file_mode(&tmp, body, temp_mode(meta.as_ref()))?;
        #[cfg(unix)]
        if let Some(m) = &meta {
            use std::os::unix::fs::PermissionsExt;
            node_fs::sys::chmod(&tmp, m.permissions().mode() & 0o777)?;
        }
        node_fs::sys::rename(&tmp, path)
    })();
    if replaced.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    replaced
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut n: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        n.sort();
        n
    }

    fn mode(p: &Path) -> u32 {
        std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn temp_names_count_per_counter() {
        let seq = AtomicU64::new(7);
        let pid = std::process::id();
        assert_eq!(
            temp_path(Path::new("/w/p/.mcp.json"), &seq),
            PathBuf::from(format!("/w/p/..mcp.json.tmp-{pid}-7"))
        );
        assert_eq!(
            temp_path(Path::new("/w/settings.json"), &seq),
            PathBuf::from(format!("/w/.settings.json.tmp-{pid}-8"))
        );
    }

    #[test]
    fn a_file_that_changed_meanwhile_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f.json");
        let path = file.to_str().unwrap();
        std::fs::write(&file, "mine").unwrap();
        let mine = || std::fs::read_to_string(&file).unwrap() == "mine";
        let taken = || {
            std::fs::write(&file, "theirs").unwrap();
            mine()
        };
        assert!(!replace_if(path, "new", taken).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs");
        assert_eq!(names(tmp.path()), ["f.json"]);
        assert!(replace_if(path, "new", || true).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
    }

    #[test]
    fn a_new_file_is_created_and_the_folder_made() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a/b");
        let file = dir.join("f.json");
        save(&file, b"{}\n", &AtomicU64::new(0)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"{}\n");
        // umask decides a new file's mode, as `fs.writeFile` leaves it.
        assert_eq!(names(&dir), ["f.json"]);
    }

    #[test]
    fn a_replaced_file_keeps_its_mode_and_gets_a_new_inode() {
        use std::os::unix::fs::MetadataExt;
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f.json");
        for m in [0o600, 0o444, 0o751] {
            std::fs::write(&file, "old").ok();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m)).unwrap();
            let ino = std::fs::metadata(&file).unwrap().ino();
            save(&file, b"new", &AtomicU64::new(0)).unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), b"new");
            assert_eq!(mode(&file), m);
            assert_ne!(std::fs::metadata(&file).unwrap().ino(), ino, "renamed over");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            std::fs::remove_file(&file).unwrap();
        }
    }

    #[test]
    fn a_temp_file_is_no_more_open_than_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f.json");
        std::fs::write(&file, "old").unwrap();
        for m in [0o600, 0o640, 0o400] {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m)).unwrap();
            let meta = std::fs::symlink_metadata(&file).unwrap();
            let at = tmp.path().join(format!("t{m:o}"));
            node_fs::sys::write_file_mode(&at, b"x", temp_mode(Some(&meta))).unwrap();
            assert_eq!(mode(&at) & !(m | 0o200), 0, "{m:o}");
        }
        assert_eq!(temp_mode(None), 0o666);
    }

    #[test]
    fn a_symlink_is_written_through() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real.json");
        let link = tmp.path().join("f.json");
        std::fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink("real.json", &link).unwrap();
        save(&link, b"new", &AtomicU64::new(0)).unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        // A dangling link creates its target.
        std::fs::remove_file(&real).unwrap();
        save(&link, b"again", &AtomicU64::new(0)).unwrap();
        assert_eq!(std::fs::read(&real).unwrap(), b"again");
        assert_eq!(names(tmp.path()), ["f.json", "real.json"]);
    }

    #[test]
    fn a_failed_rename_removes_the_temp_and_names_both_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let file = dir.join("f.json");
        std::fs::create_dir(&file).unwrap();
        std::fs::write(file.join("inside"), "x").unwrap();
        let seq = AtomicU64::new(3);
        let e = save(&file, b"new", &seq).unwrap_err();
        let pid = std::process::id();
        let d = dir.display();
        // rename(2) refuses a file over a folder, empty or not (node 22
        // says the same on macOS).
        assert_eq!(
            e.message,
            format!(
                "EISDIR: illegal operation on a directory, rename '{d}/.f.json.tmp-{pid}-3' -> '{d}/f.json'"
            )
        );
        assert_eq!(names(&dir), ["f.json"], "no temp left");
        assert_eq!(names(&file), ["inside"]);
    }

    #[test]
    fn a_read_only_folder_fails_at_the_temp_and_leaves_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let file = dir.join("f.json");
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let e = save(&file, b"new", &AtomicU64::new(0)).unwrap_err();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let pid = std::process::id();
        assert_eq!(
            e.message,
            format!(
                "EACCES: permission denied, open '{}/.f.json.tmp-{pid}-0'",
                dir.display()
            )
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        assert_eq!(names(&dir), ["f.json"]);
    }

    #[test]
    fn a_stale_temp_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f.json");
        let stale = tmp.path().join(".f.json.tmp-1-0");
        std::fs::write(&stale, "stale").unwrap();
        save(&file, b"new", &AtomicU64::new(0)).unwrap();
        assert_eq!(std::fs::read(&stale).unwrap(), b"stale");
        assert_eq!(names(tmp.path()), [".f.json.tmp-1-0", "f.json"]);
    }

    #[test]
    fn random_temp_names_sit_beside_the_file() {
        let a = random_temp_path("/w/updater.json");
        let prefix = format!("/w/updater.json.{}.", std::process::id());
        let hex = a
            .strip_prefix(&prefix)
            .and_then(|r| r.strip_suffix(".tmp"))
            .unwrap();
        assert_eq!(hex.len(), 8);
        assert!(
            hex.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }

    /// `writeUpdaterFile` / `writeIndex`: a new inode with the umask's mode,
    /// a symlink replaced, and no temp left, on success or failure.
    #[test]
    fn replace_renames_a_temp_over_the_file() {
        use std::os::unix::fs::MetadataExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let file = dir.join("f.json");
        let path = file.to_str().unwrap();
        replace(path, "one").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"one");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let ino = std::fs::metadata(&file).unwrap().ino();
        replace(path, "two").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_ne!(std::fs::metadata(&file).unwrap().ino(), ino);
        assert_ne!(mode(&file), 0o600, "the old mode isn't kept");
        assert_eq!(names(&dir), ["f.json"]);

        std::fs::remove_file(&file).unwrap();
        std::fs::write(dir.join("real.json"), "old").unwrap();
        std::os::unix::fs::symlink("real.json", &file).unwrap();
        replace(path, "three").unwrap();
        assert!(
            !std::fs::symlink_metadata(&file)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(dir.join("real.json")).unwrap(), b"old");

        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        std::fs::write(file.join("inside"), "x").unwrap();
        let e = replace(path, "four").unwrap_err();
        assert_eq!(e.code.as_deref(), Some("EISDIR"));
        assert!(
            e.message.ends_with(&format!(".tmp' -> '{path}'")),
            "{}",
            e.message
        );
        assert_eq!(names(&dir), ["f.json", "real.json"], "no temp left");
    }
}
