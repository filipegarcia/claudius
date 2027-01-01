//! Whether two paths name one folder.
//!
//! The TS compares the texts, so a workspace opened through a link, in
//! another letter case or with a decomposed accent isn't the folder its own
//! chats record (GF250, GF803). Here the disk says it, by device and inode;
//! only for a path that isn't there do the texts decide, links in the part
//! that is there followed.

use std::path::Path;
use std::sync::OnceLock;

use claudius_agent::folder;

use crate::{js_string, node_path, sessions_list, workspaces};

/// The device and inode `path` leads to.
#[cfg(unix)]
fn identity(path: &str) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(js_string::lossy(path).as_ref()).ok()?;
    Some((m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn identity(path: &str) -> Option<std::path::PathBuf> {
    std::fs::canonicalize(js_string::lossy(path).as_ref()).ok()
}

/// Whether both are there and are one file or folder.
pub fn same_entry(a: &str, b: &str) -> bool {
    identity(a).is_some_and(|x| identity(b) == Some(x))
}

/// The registered workspace folders, as they are stored and with their real
/// paths. A chat opened through a link records the real path, and belongs to
/// the workspace all the same (GF803).
pub struct Spellings {
    roots: Vec<String>,
    /// Asked for once a folder isn't in `roots`.
    real: OnceLock<Vec<Option<String>>>,
}

impl Spellings {
    pub fn read() -> Spellings {
        let all = workspaces::list().unwrap_or_default().into_iter();
        Spellings {
            roots: all.map(|w| w.root_path).filter(|r| !r.is_empty()).collect(),
            real: OnceLock::new(),
        }
    }

    /// The workspace folder that `cwd` is, as it is stored; else `cwd`. It
    /// can block, 5 s at most for a workspace folder that doesn't answer.
    pub fn of<'a>(&'a self, cwd: &'a str) -> &'a str {
        if self.roots.iter().any(|root| root == cwd) {
            return cwd;
        }
        let real = self.real.get_or_init(|| {
            let asked = || folder::real_paths(&self.roots, folder::ALIAS);
            let real = crate::blocking::wait(asked).into_iter();
            real.map(|r| r.ok().map(|p| sessions_list::ke(&p.to_string_lossy())))
                .collect()
        });
        let wanted = Some(sessions_list::ke(cwd));
        let at = real.iter().position(|r| *r == wanted);
        at.map_or(cwd, |i| &self.roots[i])
    }
}

/// `path` with the links of its longest part that exists followed.
pub(crate) fn canonical(path: &str) -> String {
    let abs = node_path::resolve(&[path]);
    let text = js_string::lossy(&abs).into_owned();
    let mut rest = Vec::new();
    let mut at = Path::new(&text);
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            let real = rest.iter().rev().fold(real, |p, name| p.join(name));
            return sessions_list::ke(&real.to_string_lossy());
        }
        let (Some(name), Some(up)) = (at.file_name(), at.parent()) else {
            return sessions_list::ke(&abs);
        };
        rest.push(name.to_owned());
        at = up;
    }
}

/// Whether `a` and `b` name the same folder.
pub fn same_folder(a: &str, b: &str) -> bool {
    let ci = cfg!(any(target_os = "macos", target_os = "windows"));
    same_folder_with(a, b, ci)
}

/// [`same_folder`]; `ci`: names that only differ in letter case are one,
/// where the disk can't be asked.
pub(crate) fn same_folder_with(a: &str, b: &str, ci: bool) -> bool {
    if a == b || node_path::resolve(&[a]) == node_path::resolve(&[b]) {
        return true;
    }
    match (identity(a), identity(b)) {
        (Some(x), Some(y)) => return x == y,
        // One is there and the other isn't.
        (Some(_), None) | (None, Some(_)) => return false,
        (None, None) => {}
    }
    let (a, b) = (canonical(a), canonical(b));
    a == b || ci && a.to_lowercase() == b.to_lowercase()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_disk_decides_and_then_the_text() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().display().to_string();
        let at = |n: &str| format!("{root}/{n}");
        std::fs::create_dir_all(at("App/sub")).unwrap();
        std::fs::create_dir_all(at("Other")).unwrap();
        std::os::unix::fs::symlink(at("App"), at("link")).unwrap();
        assert!(same_folder(&at("App"), &at("link")));
        assert!(same_folder(&at("App/sub/.."), &at("App")));
        assert!(!same_folder(&at("App"), &at("Other")));
        assert!(!same_folder(&at("App"), &at("gone")));
        // In a folder that is there, through its link.
        assert!(same_folder_with(&at("App/gone"), &at("link/gone"), false));
        assert!(!same_folder_with(&at("App/gone"), &at("App/Gone"), false));
        assert!(same_folder_with(&at("App/gone"), &at("App/Gone"), true));
        // Whatever this disk makes of letter case.
        let one = std::fs::metadata(at("app")).is_ok();
        assert_eq!(same_folder(&at("App"), &at("app")), one);
        // The same accent, composed and not.
        std::fs::create_dir(at("caf\u{e9}")).unwrap();
        let one = std::fs::metadata(at("cafe\u{301}")).is_ok();
        assert_eq!(same_folder(&at("caf\u{e9}"), &at("cafe\u{301}")), one);
    }
}
