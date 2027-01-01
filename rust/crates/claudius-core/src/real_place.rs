//! Where a file really is, with every link on the way followed. What someone
//! changes in a project stays in it: a link there that leads somewhere else
//! can be read, and removed itself, but what it leads to isn't written,
//! created, renamed or deleted from the project's pages.

use std::path::{Path, PathBuf};

use crate::{node_path, sessions_list};

/// How many links in a row are followed: more than any system does.
const HOPS: u8 = 64;

/// `path` with its links followed. What doesn't exist yet stays as it is
/// named, below the folder that does. `None`: links without an end, which a
/// change can't follow either.
fn of(path: &Path, hops: u8) -> Option<PathBuf> {
    if let Ok(real) = std::fs::canonicalize(path) {
        return Some(real);
    }
    let parent = path.parent()?;
    // A link to something that isn't there: a write would create it.
    if let Ok(to) = std::fs::read_link(path) {
        let to = node_path::resolve(&[&of(parent, hops)?.to_string_lossy(), &to.to_string_lossy()]);
        return of(Path::new(&to), hops.checked_sub(1)?);
    }
    Some(of(parent, hops)?.join(path.file_name()?))
}

/// What a change reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// The entry itself: it is made, renamed or removed, and a link there
    /// isn't followed.
    Entry,
    /// The content, through a link too.
    Content,
}

/// Where a change to `target` happens.
fn reached(target: &str, change: Change) -> Option<PathBuf> {
    let path = Path::new(target);
    match change {
        Change::Content => of(path, HOPS),
        Change::Entry => Some(of(path.parent()?, HOPS)?.join(path.file_name()?)),
    }
}

/// Why a change to `target`, a resolved path under one of `roots`, isn't
/// made: it would happen outside all of them. `None` when it stays inside,
/// and when none of the roots exists.
pub fn outside(roots: &[&str], target: &str, change: Change) -> Option<String> {
    let roots: Vec<PathBuf> = roots
        .iter()
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .collect();
    if roots.is_empty() {
        return None;
    }
    let real = reached(target, change)?;
    if roots.iter().any(|r| real.starts_with(r)) {
        return None;
    }
    Some(format!(
        "{} is at {}, outside this project: a link leads there. Nothing was changed.",
        node_path::basename(target),
        real.display()
    ))
}

/// [`outside`], for what the pages change of the project at `cwd`. When that
/// is a worktree, the repository's main checkout is the project's too: its
/// `.claude` or `CLAUDE.md` can be a link into it. Git is asked only about
/// what the folder alone refuses, so it can take a moment.
pub fn outside_project(cwd: &str, target: &str, change: Change) -> Option<String> {
    let why = outside(&[cwd], target, change)?;
    let shared = main_checkout(cwd).is_some_and(|main| {
        // What git keeps there isn't part of the checkout.
        reached(target, change)
            .and_then(|real| real.strip_prefix(main).map(Path::to_path_buf).ok())
            .is_some_and(|rel| !rel.iter().any(|part| part.eq_ignore_ascii_case(".git")))
    });
    (!shared).then_some(why)
}

/// The main checkout of the worktree at `cwd`, by git's list, which has it
/// first. None for any other folder, and for a repository without one.
fn main_checkout(cwd: &str) -> Option<PathBuf> {
    let listed = sessions_list::worktrees_as_listed(cwd).ok()?;
    let (main, linked) = listed.split_first()?;
    let real = std::fs::canonicalize(cwd).ok()?;
    let is_linked = linked
        .iter()
        .any(|w| std::fs::canonicalize(w).is_ok_and(|w| w == real));
    let main = std::fs::canonicalize(main).ok()?;
    (is_linked && main.join(".git").is_dir()).then_some(main)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn links_are_followed_to_where_they_lead() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for dir in ["w/a", "other/b"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("other/f"), "").unwrap();
        symlink(root.join("w"), root.join("linked")).unwrap();
        for (name, to) in [
            ("out", "../other"),
            ("file", "../other/f"),
            ("new", "../other/new"),
            ("in", "a"),
            ("loop", "loop"),
            ("up", "out/../w/a"),
        ] {
            symlink(to, root.join("w").join(name)).unwrap();
        }
        let at = |root_name: &str, rel: &str, change| {
            let root = root.join(root_name).display().to_string();
            outside(&[&root], &format!("{root}/{rel}"), change).is_none()
        };
        use Change::{Content, Entry};
        for base in ["w", "linked"] {
            for (rel, entry, content) in [
                ("plain", true, true),
                ("a/b/c/d", true, true),
                ("in/x", true, true),
                ("up/x", true, true),
                ("out", true, false),
                ("out/b", false, false),
                ("out/b/new/er", false, false),
                ("file", true, false),
                ("new", true, false),
                ("loop", true, true),
            ] {
                assert_eq!(at(base, rel, Entry), entry, "{base}/{rel}");
                assert_eq!(at(base, rel, Content), content, "{base}/{rel}");
            }
        }
        // A folder that is another root of the same workspace.
        let (w, other) = (root.join("w"), root.join("other"));
        let roots = [w.to_str().unwrap(), other.to_str().unwrap()];
        let target = format!("{}/out/b", roots[0]);
        assert_eq!(outside(&roots, &target, Content), None);
        let why = outside(&roots[..1], &target, Content).unwrap();
        assert!(why.contains(other.join("b").to_str().unwrap()), "{why}");
    }
}
