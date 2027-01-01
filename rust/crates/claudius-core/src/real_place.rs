//! Where a file really is, with every link on the way followed. What someone
//! changes in a project stays in it: a link there that leads somewhere else
//! can be read, and removed itself, but what it leads to isn't written,
//! created, renamed or deleted from the project's pages.

use std::path::{Path, PathBuf};

use crate::node_path;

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
    let path = Path::new(target);
    let real = match change {
        Change::Content => of(path, HOPS),
        Change::Entry => path
            .parent()
            .and_then(|p| of(p, HOPS))
            .zip(path.file_name())
            .map(|(p, name)| p.join(name)),
    };
    let real = real.filter(|real| !roots.iter().any(|r| real.starts_with(r)))?;
    Some(format!(
        "{} is at {}, outside this project: a link leads there. Nothing was changed.",
        node_path::basename(target),
        real.display()
    ))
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
