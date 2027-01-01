//! The build being served, kept while an update builds over it (GF404).
//!
//! `next build` empties `.next` first, so a build that fails leaves nothing to
//! serve or to start from; the TS leaves it at that. Here a copy is put back.
//! On APFS it takes no space (`std::fs::copy` clones). `distDir` is part of
//! the build, so building elsewhere and renaming isn't possible.

use std::io;
use std::path::{Path, PathBuf};

use crate::updater::lock::{lock_dir, make_lock_dir};

/// What `next build` keeps or only it reads, at the top of `.next`.
const NOT_SERVED: [&str; 6] = [
    "cache",
    "dev",
    "diagnostics",
    "lock",
    "trace",
    "trace-build",
];
/// A complete build has it (`claudiusd` looks for it too).
const COMPLETE: &str = "prerender-manifest.json";

fn live(root: &str) -> PathBuf {
    Path::new(root).join(".next")
}

fn kept(root: &str) -> PathBuf {
    lock_dir(root).join("built-next")
}

/// Keep a copy of the build, if there is one.
pub(super) fn keep(root: &str) -> io::Result<()> {
    let from = live(root);
    if !from.join(COMPLETE).exists() {
        return Ok(());
    }
    if !make_lock_dir(root) {
        return Err(io::Error::other("its folder can't be written"));
    }
    // Under its name only once it is whole.
    let half = lock_dir(root).join("built-next.tmp");
    remove(&half)?;
    remove(&kept(root))?;
    let copied = copy_served(&from, &half)
        .and_then(|()| copy(&from.join(COMPLETE), &half.join(COMPLETE)))
        .and_then(|()| std::fs::rename(&half, kept(root)));
    if copied.is_err() {
        let _ = remove(&half);
    }
    copied
}

/// Put the kept build back, if there is one: the update failed. Can be done again after it was cut off itself.
pub(super) fn put_back(root: &str) -> io::Result<()> {
    let from = kept(root);
    if !from.exists() {
        return Ok(());
    }
    let to = live(root);
    // First gone and last back, so [`recover`] sees one that was cut off.
    remove(&to.join(COMPLETE))?;
    if to.exists() {
        for entry in std::fs::read_dir(&to)? {
            let entry = entry?;
            if served(&entry) {
                remove(&entry.path())?;
            }
        }
    }
    copy_served(&from, &to)?;
    copy(&from.join(COMPLETE), &to.join(COMPLETE))?;
    remove(&from)
}

/// An earlier update was cut off: its copy goes back, unless the app was built
/// since.
pub(super) fn recover(root: &str) -> io::Result<()> {
    if live(root).join(COMPLETE).exists() {
        return remove(&kept(root));
    }
    put_back(root)
}

/// The update is through: the new build is the one.
pub(super) fn forget(root: &str) {
    let _ = remove(&kept(root));
}

fn served(entry: &std::fs::DirEntry) -> bool {
    !NOT_SERVED.iter().any(|n| entry.file_name() == *n)
}

/// All of it but [`COMPLETE`].
fn copy_served(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if served(&entry) && entry.file_name() != COMPLETE {
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let kind = std::fs::symlink_metadata(from)?.file_type();
    if kind.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    #[cfg(unix)]
    if kind.is_symlink() {
        // `.next/node_modules` links to the packages, relatively.
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
    }
    std::fs::copy(from, to).map(|_| ())
}

fn remove(path: &Path) -> io::Result<()> {
    let done = match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) => Err(e),
    };
    match done {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_put_back_that_was_cut_off_is_done_again() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let (live, kept) = (live(root), kept(root));
        for dir in [&live, &kept] {
            std::fs::create_dir_all(dir.join("z")).unwrap();
            std::fs::write(dir.join(COMPLETE), "x").unwrap();
        }
        std::fs::write(kept.join("z/page"), "old").unwrap();
        let mode = |m| {
            let m = std::fs::Permissions::from_mode(m);
            std::fs::set_permissions(kept.join("z/page"), m).unwrap();
        };
        mode(0o000);
        if std::fs::read(kept.join("z/page")).is_ok() {
            return; // root reads everything
        }
        assert!(put_back(root).is_err());
        mode(0o644);
        recover(root).unwrap();
        assert_eq!(std::fs::read(live.join("z/page")).unwrap(), b"old");
        assert!(live.join(COMPLETE).exists() && !kept.exists());
    }
}
