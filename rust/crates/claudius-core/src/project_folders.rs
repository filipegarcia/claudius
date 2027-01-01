//! The folders under `projects` that hold what belongs to a workspace.
//!
//! The TS names a workspace's folder by its path as it is stored
//! (`encodeProjectDir`) and looks nowhere else. Claude Code goes by the real
//! path, composed, and cuts a long name; its memory goes by the repository.
//! For a workspace opened through a link, or with a decomposed accent, these
//! are two folders (GF506, GF953). Here both are looked in, and what is new
//! is written where Claude Code reads it.

use std::path::Path;

use crate::same_folder::same_entry;
use crate::sessions_list::{self, ListEnv};
use crate::settings::{self, Scope};
use crate::{js_string, managed_settings, node_path, paths};

/// A folder of a workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// The resolved `projects` folder it is in.
    pub base: String,
    pub dir: String,
}

/// `root` with its links followed and composed, as Claude Code takes it.
pub(crate) fn real_path(root: &str) -> String {
    sessions_list::resolved(&js_string::lossy(root))
}

/// Where the chats of `root` can be, each folder once: first the one that
/// `encodeProjectDir` names, in `base`, there or not; then Claude Code's,
/// there or not, in `base` and in its own `projects` folder. `None` when the
/// first isn't inside `base`. It asks the disk for `root`.
pub fn of(base: &str, root: &str) -> Option<Vec<Folder>> {
    let own = node_path::resolve(&[base, &paths::encode_project_dir(root)]);
    if !own.starts_with(&format!("{base}/")) {
        return None;
    }
    let mut found = vec![Folder {
        base: base.to_owned(),
        dir: own,
    }];
    let sdk = ListEnv::from_process();
    let sdk_base = node_path::resolve(&[&sdk.projects.to_string_lossy()]);
    let real = real_path(root);
    for base in [base.to_owned(), sdk_base] {
        let env = ListEnv {
            projects: base.clone().into(),
            ..sdk.clone()
        };
        // The first by name too: `project_dirs` leaves out what it can't read.
        let mut dirs = vec![env.dir_for(&real)];
        dirs.extend(sessions_list::project_dirs(&real, &env));
        for dir in dirs {
            let dir = node_path::resolve(&[&dir.to_string_lossy()]);
            let known = |f: &Folder| f.dir == dir || same_entry(&f.dir, &dir);
            if dir.starts_with(&format!("{base}/")) && !found.iter().any(known) {
                found.push(Folder {
                    base: base.clone(),
                    dir,
                });
            }
        }
    }
    Some(found)
}

/// The folder Claude Code keeps the memories of a chat in `cwd` in:
/// `autoMemoryDirectory` when it is set, else `<config>/projects/<name>/
/// memory`, named by the repository, which its worktrees and subfolders
/// share, or by the folder outside of one. `home` is `homedir()`.
pub fn memory_dir(home: &str, cwd: &str) -> String {
    if let Some(dir) = memory_setting(home, cwd) {
        return dir;
    }
    let env = ListEnv::from_process();
    // `home` is another one than Claude Code's with `CLAUDIUS_STATE_HOME`.
    let set = std::env::var_os("CLAUDE_CONFIG_DIR").is_some_and(|v| !v.is_empty());
    let projects = if set {
        env.projects.to_string_lossy().into_owned()
    } else {
        node_path::join(&[home, ".claude", "projects"])
    };
    let real = real_path(cwd);
    let root = shared_root(&real).unwrap_or(real);
    node_path::join(&[&projects, &env.name_for(&root), "memory"])
}

/// A usable `autoMemoryDirectory`: the managed settings', else the local
/// file's, else the user's. Not the project file's: the SDK ignores that one,
/// since a checked-in file could name any folder.
fn memory_setting(home: &str, cwd: &str) -> Option<String> {
    const KEY: &str = "autoMemoryDirectory";
    let read = |scope| settings::read_settings(scope, cwd).ok();
    let text = |m: Option<serde_json::Map<String, serde_json::Value>>| {
        let dir = m?.get(KEY)?.as_str()?.trim().to_owned();
        (!dir.is_empty()).then_some(dir)
    };
    let dir = text(managed_settings::resolve_managed_raw())
        .or_else(|| text(read(Scope::Local)))
        .or_else(|| text(read(Scope::User)))?;
    let dir = match dir.strip_prefix("~/") {
        Some(rest) => {
            let dir = node_path::resolve(&[home, rest]);
            // Not the home folder itself, nor above it.
            dir.starts_with(&format!("{}/", node_path::resolve(&[home])))
                .then_some(dir)?
        }
        None if dir.starts_with('/') && !dir.starts_with("//") => node_path::resolve(&[&dir]),
        None => return None,
    };
    (dir.len() > 2 && !dir.contains('\0')).then_some(dir)
}

/// The main checkout of the repository that `real` is in. A `.git` file that
/// names another repository counts only if that one has it as its worktree.
fn shared_root(real: &str) -> Option<String> {
    let top = Path::new(real)
        .ancestors()
        .find(|p| p.join(".git").exists())?;
    let text = |p: &Path| sessions_list::ke(&p.to_string_lossy());
    let own = Some(text(top));
    let dot = top.join(".git");
    let Ok(link) = std::fs::read_to_string(&dot) else {
        return own; // the usual folder
    };
    let worktree = || {
        let git_dir = top.join(link.trim().strip_prefix("gitdir:")?.trim());
        let git_dir = git_dir.canonicalize().ok()?;
        // A submodule has none.
        let common = std::fs::read_to_string(git_dir.join("commondir")).ok()?;
        let common = git_dir.join(common.trim()).canonicalize().ok()?;
        let back = std::fs::read_to_string(git_dir.join("gitdir")).ok()?;
        let back = git_dir.join(back.trim()).canonicalize().ok()?;
        if git_dir.parent()? != common.join("worktrees") || back != dot.canonicalize().ok()? {
            return None;
        }
        // A bare repository is its own.
        let bare = common.file_name()? != ".git";
        Some(text(if bare { &common } else { common.parent()? }))
    };
    worktree().or(own)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn worktrees_share_the_main_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let put = |p: &str, text: &str| {
            let p = root.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let at = |p: &str| root.join(p).display().to_string();
        std::fs::create_dir_all(root.join("main/sub")).unwrap();
        put("main/.git/worktrees/wt/commondir", "../..\n");
        put("main/.git/worktrees/wt/gitdir", &at("wt/.git"));
        put(
            "wt/.git",
            &format!("gitdir: {}\n", at("main/.git/worktrees/wt")),
        );
        // It only says that it is a worktree of `main`.
        put(
            "other/.git",
            &format!("gitdir: {}\n", at("main/.git/worktrees/wt")),
        );
        put("main/.git/modules/m/HEAD", "");
        put("main/m/.git", "gitdir: ../.git/modules/m\n");
        std::fs::create_dir_all(root.join("plain")).unwrap();
        for (dir, want) in [
            ("main/sub", Some("main")),
            ("wt", Some("main")),
            ("other", Some("other")),
            ("main/m", Some("main/m")),
            ("plain", None),
        ] {
            assert_eq!(shared_root(&at(dir)), want.map(at), "{dir}");
        }
    }
}
