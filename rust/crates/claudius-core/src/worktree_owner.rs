//! Whose chats run in a git worktree (GF510). The TS goes by a chat's own
//! folder alone, so a chat in a worktree belongs to no workspace: its tab
//! isn't saved, and the lists that are kept to a workspace leave it out. Here
//! it belongs to the workspace the worktree was made from.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use claudius_agent::folder;
use serde_json::{Map, Value};

use crate::same_folder::Spellings;
use crate::{fork_worktrees, node_path, workspaces};

/// The folders that worktrees were made from.
pub(crate) struct Sources {
    forks: Value,
}

impl Sources {
    pub(crate) fn read() -> Sources {
        Sources {
            forks: fork_worktrees::read_index().unwrap_or_default(),
        }
    }

    /// The folder the worktree `dir` was made from.
    pub(crate) fn of(&self, dir: &str) -> Option<String> {
        self.forked(dir).or_else(|| linked(dir))
    }

    /// A fork's index names the repository its source was in, which for a
    /// fork of a fork is another worktree.
    fn forked(&self, dir: &str) -> Option<String> {
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let mut entries = self.forks.as_object()?.values();
        let entry = entries.find(|f| text(f, "cwd").is_some_and(|c| c == dir))?;
        text(entry, "sourceCwd").filter(|source| source != dir)
    }
}

/// A worktree's `.git` is a file: `gitdir: <repository>/.git/worktrees/<name>`.
fn linked(dir: &str) -> Option<String> {
    let link = std::fs::read_to_string(format!("{dir}/.git")).ok()?;
    let git = node_path::resolve(&[dir, link.trim().strip_prefix("gitdir:")?.trim()]);
    let (repo, _) = git.rsplit_once("/.git/worktrees/")?;
    Some(repo.to_owned())
}

/// Whether `a` is `b` or a folder in it.
pub(crate) fn below(a: &str, b: &str) -> bool {
    a == b || a.starts_with(&format!("{b}/"))
}

/// The workspace of each worktree, asked for once per folder.
pub struct Owners<'a> {
    spellings: &'a Spellings,
    roots: Vec<String>,
    sources: Sources,
    known: RefCell<HashMap<String, Option<String>>>,
    /// A folder didn't answer: no other is asked.
    silent: Cell<bool>,
}

impl<'a> Owners<'a> {
    pub fn read(spellings: &'a Spellings) -> Owners<'a> {
        let roots = workspaces::list().unwrap_or_default().into_iter();
        Owners {
            spellings,
            roots: roots
                .map(|w| w.root_path)
                .filter(|r| !r.is_empty())
                .collect(),
            sources: Sources::read(),
            known: RefCell::default(),
            silent: Cell::new(false),
        }
    }

    /// The root of the workspace whose worktree `cwd` is, as it is stored.
    /// `None` for a workspace's own folder and for any other. It can block,
    /// 5 s at most for a folder that doesn't answer.
    pub fn of(&self, cwd: &str) -> Option<String> {
        if self.roots.iter().any(|r| r == cwd) || !cwd.starts_with('/') {
            return None;
        }
        if let Some(known) = self.known.borrow().get(cwd) {
            return known.clone();
        }
        let found = self.find(&node_path::resolve(&[cwd]));
        self.known
            .borrow_mut()
            .insert(cwd.to_owned(), found.clone());
        found
    }

    fn find(&self, dir: &str) -> Option<String> {
        let is_root = |at: &str| self.roots.iter().find(|r| *r == self.spellings.of(at));
        if is_root(dir).is_some() {
            return None;
        }
        let mut at = dir.to_owned();
        for _ in 0..16 {
            let Some(source) = self.source(&at) else {
                break;
            };
            at = source;
            if let Some(root) = is_root(&at) {
                return Some(root.clone());
            }
        }
        if at == dir {
            // Claude Code's own, once it is deleted.
            let made_in = |r: &&String| below(dir, &format!("{r}/.claude/worktrees"));
            return self.roots.iter().find(made_in).cloned();
        }
        // The workspace can be around the repository, or a folder of it, if
        // there is only one.
        let around = self.roots.iter().filter(|r| below(&at, r));
        let mut inside = self.roots.iter().filter(|r| below(r, &at));
        let only = inside.next().filter(|_| inside.next().is_none());
        around.max_by_key(|r| r.len()).or(only).cloned()
    }

    fn source(&self, dir: &str) -> Option<String> {
        if let Some(source) = self.sources.forked(dir) {
            return Some(source);
        }
        if self.silent.get() {
            return None;
        }
        match folder::ask(dir.as_ref(), folder::ALIAS) {
            Ok(_) => linked(dir),
            Err(e) => {
                self.silent.set(folder::is_silent(&e));
                None
            }
        }
    }

    /// Adds `workspaceRoot` and the worktree's name to the row of a chat in
    /// `cwd`, when it runs in one. Its `cwd` stays: it is where it runs.
    pub fn mark(&self, row: &mut Map<String, Value>, cwd: &str) {
        let Some(root) = self.of(cwd) else {
            return;
        };
        let name = cwd.trim_end_matches('/').rsplit('/').next();
        row.insert("workspaceRoot".into(), root.into());
        row.insert("worktree".into(), name.unwrap_or(cwd).into());
    }
}
