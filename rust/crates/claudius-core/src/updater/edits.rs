//! The user's local edits during an update (GF251, GF650, GF962).
//!
//! The TS stashes them as `claudius-updater-stash`, restores `stash@{0}` and
//! folds in every older entry of that name, whoever made it. Here the updater
//! touches only its own entry. It has a name of its own (which the TS doesn't
//! match), its commit is written down in [`Unfinished`], and it is dropped
//! only once everything in it is back. Until then the update isn't finished,
//! and the status names the entry.
//!
//! [`put_back`] applies the tracked edits with `git stash apply --index`, so
//! what was staged is staged again, and then writes the untracked files that
//! are missing. It never writes over a file: one that the update brought too
//! gets conflict markers, or stays in the entry.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use crate::exec_file::ExecFileOutput;
use crate::updater::git::{self, UpdaterGitError, git_with_env};
use crate::updater::lock::lock_dir;
use crate::updater::unfinished::{Edits, Stage, Unfinished};
use claudius_agent::js;

/// A stash that is ended half way leaves a half-emptied tree, so it gets
/// long.
const STASH_TIMEOUT_MS: u64 = 10 * 60_000;
/// Another git may hold the index for a moment: how often to try again.
const LOCKED_TRIES: u32 = 10;

const NAME: &str = "claudius update";
/// A path is a name, not a pattern.
const LITERAL: (&str, &str) = ("GIT_LITERAL_PATHSPECS", "1");

impl Edits {
    /// Where they are and how to get them.
    pub fn place(&self, root: &str) -> String {
        let Some(sha) = &self.sha else {
            return format!(
                "an update was cut off while it put your local edits aside. If some are missing, look for \"{}\" in `git stash list` in {root}. Retry looks for it too",
                self.label
            );
        };
        let short = &sha[..sha.len().min(12)];
        let when = format!(
            "Then drop the entry named \"{}\" (`git stash list`) and press Retry",
            self.label
        );
        if self.kept.is_empty() {
            return format!(
                "your local edits are in the git stash. In {root}, run `git stash apply --index {short}` to get them back. {when}"
            );
        }
        let shown = self.kept.iter().take(5);
        let show: Vec<String> = shown
            .map(|p| format!("`git show \"{short}^3:{p}\"`"))
            .collect();
        format!(
            "the update brought files that you had under the same name, so yours are only in the git stash ({} in all). In {root}, see them with {}. {when}",
            self.kept.len(),
            show.join(", ")
        )
    }
}

fn text_of(e: &UpdaterGitError) -> String {
    let stderr = js::trim(&e.stderr);
    if stderr.is_empty() {
        js::trim(&e.message).to_owned()
    } else {
        stderr.to_owned()
    }
}

/// Git in English, whatever the user's language: some answers are told apart
/// by their text.
async fn run(
    root: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<ExecFileOutput, UpdaterGitError> {
    let mut all = vec![("LC_ALL", "C")];
    all.extend_from_slice(env);
    git_with_env(args, root, STASH_TIMEOUT_MS, &all).await
}

async fn line(root: &str, args: &[&str]) -> Result<String, String> {
    let out = run(root, args, &[]).await.map_err(|e| text_of(&e))?;
    Ok(js::trim(&out.stdout).to_owned())
}

/// The paths a `-z` command prints.
async fn paths(root: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let out = run(root, args, env).await.map_err(|e| text_of(&e))?;
    let names = out.stdout.split('\0').filter(|p| !p.is_empty());
    Ok(names.map(str::to_owned).collect())
}

/// The stash, newest first: `(commit, message)`.
async fn entries(root: &str) -> Result<Vec<(String, String)>, String> {
    let out = run(root, &["stash", "list", "--format=%H %gs"], &[]).await;
    let out = out.map_err(|e| text_of(&e))?;
    let rows = out.stdout.lines().filter_map(|l| l.split_once(' '));
    Ok(rows.map(|(a, b)| (a.to_owned(), b.to_owned())).collect())
}

async fn find(root: &str, label: &str) -> Result<Option<String>, String> {
    let rows = entries(root).await?;
    Ok(rows
        .into_iter()
        .find(|(_, m)| m.ends_with(label))
        .map(|(sha, _)| sha))
}

/// Stash the local edits, untracked files too: whether there were any. Git
/// can't stash everything (a repository inside this one), so a tree that is
/// still dirty says nothing. After an `Err` the edits are where they were, or
/// `u` says where.
pub async fn set_aside(root: &str, u: &mut Unfinished) -> Result<bool, String> {
    if !git::is_dirty(root).await.map_err(|e| text_of(&e))? {
        return Ok(false);
    }
    // `git stash` would take its changes and forget that it is a merge.
    if git::merge_in_progress(root).await {
        return Err(format!(
            "a merge is in progress in {root}. Commit it or abort it, then try again"
        ));
    }
    let label = format!("{NAME} {}", uuid::Uuid::new_v4());
    u.edits = Some(Edits {
        label: label.clone(),
        sha: None,
        stage: Stage::Aside,
        kept: Vec::new(),
    });
    // First on record, then in the stash.
    u.save(root)?;
    let pushed = run(root, &["stash", "push", "-u", "-m", &label], &[]).await;
    // It can fail, or be ended, after it made the entry.
    let sha = match find(root, &label).await {
        Ok(sha) => sha,
        Err(e) => return Err(format!("{e}\n{}", place(root, u))),
    };
    let stashed = sha.is_some();
    match (&mut u.edits, sha) {
        (Some(edits), Some(sha)) => edits.sha = Some(sha),
        (edits, _) => *edits = None,
    }
    let saved = u.save(root);
    let why = match (pushed, saved) {
        (Ok(_), Ok(())) => return Ok(stashed),
        (Err(e), _) => text_of(&e),
        (_, Err(e)) => e,
    };
    if stashed && let Back::Kept(place) = put_back(root, u).await {
        return Err(format!("{place}\n{why}"));
    }
    Err(why)
}

fn place(root: &str, u: &Unfinished) -> String {
    u.edits.as_ref().map(|e| e.place(root)).unwrap_or_default()
}

/// How [`put_back`] came out.
#[derive(Debug, PartialEq, Eq)]
pub enum Back {
    /// All back and the entry dropped, or there was none.
    Yes,
    /// Back, with markers; the entry stays until they are resolved.
    Conflicts(String),
    /// Some are only in the entry: where, and git's reason.
    Kept(String),
}

/// Put the edits `u` names back. Also what an earlier run left: it looks at
/// what is there already, and never applies a second time over markers.
pub async fn put_back(root: &str, u: &mut Unfinished) -> Back {
    let Some(mut edits) = u.edits.clone() else {
        return Back::Yes;
    };
    let kept = |edits: &Edits, why: &str| {
        let why = if why.is_empty() {
            String::new()
        } else {
            format!("\n{why}")
        };
        Back::Kept(format!("{}{why}", edits.place(root)))
    };
    let known = match entries(root).await {
        Ok(rows) => rows,
        Err(e) => return kept(&edits, &e),
    };
    let ours = |(sha, m): &&(String, String)| match &edits.sha {
        Some(ours) => ours == sha,
        None => m.ends_with(&edits.label),
    };
    let Some(sha) = known.iter().find(ours).map(|(sha, _)| sha.clone()) else {
        // The user dropped it, or the stash never got that far.
        u.edits = None;
        let _ = u.save(root);
        return Back::Yes;
    };
    edits.sha = Some(sha.clone());
    let mut conflicts = None;
    if edits.stage == Stage::Aside {
        match tracked(root, &sha).await {
            Ok(found) => conflicts = found,
            Err(why) => {
                u.edits = Some(edits.clone());
                let _ = u.save(root);
                return kept(&edits, &why);
            }
        }
        // Never a second time, whatever happens next.
        edits.stage = Stage::Untracked;
        u.edits = Some(edits.clone());
        let _ = u.save(root);
    } else if git::has_conflicts(root).await {
        conflicts = Some("conflict markers are left".to_owned());
    }
    if edits.stage != Stage::Conflicts {
        match untracked(root, &sha).await {
            Ok((marked, left)) => {
                if !marked.is_empty() {
                    let text = format!("both added: {}", marked.join(", "));
                    conflicts = Some(match conflicts {
                        Some(c) => format!("{c}\n{text}"),
                        None => text,
                    });
                }
                edits.kept = left;
            }
            Err(why) => {
                u.edits = Some(edits.clone());
                let _ = u.save(root);
                return kept(&edits, &why);
            }
        }
    }
    if let Some(output) = conflicts {
        edits.stage = Stage::Conflicts;
        u.edits = Some(edits);
        let _ = u.save(root);
        return Back::Conflicts(output);
    }
    if !edits.kept.is_empty() {
        // The rest is back, so only these are left to look at.
        edits.stage = Stage::Conflicts;
        u.edits = Some(edits.clone());
        let _ = u.save(root);
        return kept(&edits, "");
    }
    // They are back, so an entry that can't be dropped is only a copy.
    let log = match drop_entry(root, &sha).await {
        Ok(()) => format!("your edits are back (they were the stash entry {sha})\n"),
        Err(e) => format!("your edits are back; the stash entry {sha} stays: {e}\n"),
    };
    super::apply::append_log(root, &log);
    u.edits = None;
    let _ = u.save(root);
    Back::Yes
}

/// The tracked edits of `sha`: `Some` is git's text about conflicts, `Err`
/// why nothing was changed.
async fn tracked(root: &str, sha: &str) -> Result<Option<String>, String> {
    let (base, index) = (format!("{sha}^1"), format!("{sha}^2"));
    let diff = ["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff"];
    let changed = paths(root, &[&diff[..], &[&base, sha, "--"]].concat(), &[]).await?;
    let staged = paths(root, &[&diff[..], &[&base, &index, "--"]].concat(), &[]).await?;
    if changed.is_empty() && staged.is_empty() {
        return Ok(None);
    }
    // What differs from HEAD now: files that git always shows as changed, the
    // rest of a stash that was cut off, or somebody's new work.
    let now: HashSet<String> = paths(root, &[&diff[..], &["HEAD", "--"]].concat(), &[])
        .await?
        .into_iter()
        .collect();
    let there: Vec<&String> = changed.iter().filter(|p| now.contains(*p)).collect();
    let (mut tree, mut index_tree) = (format!("{sha}^{{tree}}"), format!("{index}^{{tree}}"));
    if !there.is_empty() {
        let differs = paths(root, &[&diff[..], &[sha, "--"]].concat(), &[]).await?;
        let new: Vec<&str> = there
            .iter()
            .filter(|p| differs.contains(p))
            .map(|p| p.as_str())
            .collect();
        if !new.is_empty() {
            return Err(format!("changed meanwhile: {}", new.join(", ")));
        }
        // Back already: leave them out.
        tree = without(root, sha, &base, &there).await?;
        index_tree = without(root, &index, &base, &there).await?;
    }
    // Without the untracked files, which git would restore all or none.
    let index = commit(root, &index_tree, &[&base]).await?;
    let edits = commit(root, &tree, &[&base, &index]).await?;
    let mut with_index = true;
    let mut tries = 0;
    loop {
        let args: &[&str] = if with_index {
            &["stash", "apply", "--index", &edits]
        } else {
            &["stash", "apply", &edits]
        };
        let e = match run(root, args, &[]).await {
            Ok(_) => return Ok(None),
            Err(e) => e,
        };
        if git::has_unmerged_files(root).await.unwrap_or(false) {
            return Ok(Some(text_of(&e)));
        }
        if with_index && e.stderr.contains("Try without --index") {
            // Upstream changed the same lines. The working copy has the edit.
            super::apply::append_log(
                root,
                &format!("what was staged can't be staged again; it is {sha}^2\n"),
            );
            with_index = false;
        } else if e.stderr.contains(".lock'") && tries < LOCKED_TRIES {
            tries += 1;
            tokio::time::sleep(Duration::from_secs(1)).await;
        } else {
            return Err(text_of(&e));
        }
    }
}

/// `commit`'s tree with `skip` as they are in `base`.
async fn without(root: &str, commit: &str, base: &str, skip: &[&String]) -> Result<String, String> {
    let index = TempIndex::new(root);
    let env = [("GIT_INDEX_FILE", index.0.as_str()), LITERAL];
    let git = |args: Vec<String>| async move {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run(root, &args, &env).await.map_err(|e| text_of(&e))
    };
    let s = |v: &[&str]| v.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
    git(s(&["read-tree", commit])).await?;
    for chunk in skip.chunks(200) {
        let mut args = s(&["reset", "-q", base, "--"]);
        args.extend(chunk.iter().map(|p| (*p).clone()));
        git(args).await?;
    }
    let out = git(s(&["write-tree"])).await?;
    Ok(js::trim(&out.stdout).to_owned())
}

async fn commit(root: &str, tree: &str, parents: &[&str]) -> Result<String, String> {
    let who = [
        "-c",
        "user.name=Claudius",
        "-c",
        "user.email=claudius@localhost",
    ];
    let mut args = who.to_vec();
    args.extend(["commit-tree", tree, "-m", NAME]);
    for p in parents {
        args.extend(["-p", p]);
    }
    line(root, &args).await
}

/// An index file of our own, deleted when dropped.
struct TempIndex(String);

impl TempIndex {
    fn new(root: &str) -> TempIndex {
        let name = format!("{}.index", uuid::Uuid::new_v4());
        TempIndex(lock_dir(root).join(name).to_string_lossy().into_owned())
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The untracked files of `sha`: the ones that got conflict markers, and the
/// ones that are only in the entry.
async fn untracked(root: &str, sha: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let files = format!("{sha}^3");
    if line(root, &["rev-parse", "--verify", "--quiet", &files])
        .await
        .is_err()
    {
        return Ok((Vec::new(), Vec::new()));
    }
    let index = TempIndex::new(root);
    let env = [("GIT_INDEX_FILE", index.0.as_str())];
    let git = |args: &'static [&'static str]| run(root, args, &env);
    run(root, &["read-tree", &files], &env)
        .await
        .map_err(|e| text_of(&e))?;
    // Writes the missing ones and exits 1 when a name is taken.
    let _ = git(&["checkout-index", "-q", "-a"]).await;
    let _ = git(&["update-index", "-q", "--refresh"]).await;
    let left = paths(root, &["diff-files", "--name-only", "-z"], &env).await?;
    let (mut marked, mut kept) = (Vec::new(), Vec::new());
    for path in left {
        if both_added(root, &path, &env).await {
            marked.push(path);
        } else {
            kept.push(path);
        }
    }
    Ok((marked, kept))
}

/// Write both versions of `path`, a text file the update brought, with
/// conflict markers. `false`: nothing was written.
async fn both_added(root: &str, path: &str, env: &[(&str, &str)]) -> bool {
    let live = Path::new(root).join(path);
    let is_file = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file());
    // Only over what the update wrote, not over somebody's new work.
    let known = ["ls-files", "--error-unmatch", "--", path];
    let same = ["diff", "--quiet", "HEAD", "--", path];
    if !is_file(&live)
        || run(root, &known, &[LITERAL]).await.is_err()
        || run(root, &same, &[LITERAL]).await.is_err()
    {
        return false;
    }
    let Ok(dir) = tempfile::tempdir_in(lock_dir(root)) else {
        return false;
    };
    let prefix = format!("--prefix={}/", dir.path().display());
    let ours = dir.path().join(path);
    let none = dir.path().join(".claudius-none");
    if run(root, &["checkout-index", "-q", &prefix, "--", path], env)
        .await
        .is_err()
        || !is_file(&ours)
        || std::fs::write(&none, "").is_err()
    {
        return false;
    }
    let (ours, none) = (ours.to_string_lossy(), none.to_string_lossy());
    let live = live.to_string_lossy();
    let args = [
        "merge-file",
        "-L",
        "Updated upstream",
        "-L",
        "base",
        "-L",
        "Stashed changes",
        &live,
        &none,
        &ours,
    ];
    // Its exit status is the number of conflicts; from 128 on nothing was
    // written (a binary file).
    match run(root, &args, &[]).await {
        Ok(_) => true,
        Err(e) => e.exit_code.is_some_and(|c| (1..128).contains(&c)),
    }
}

/// Drop the entry `sha`. Git takes only a position, and another worktree's
/// session can move that between the look and the drop: one dropped by
/// mistake is stored again.
async fn drop_entry(root: &str, sha: &str) -> Result<(), String> {
    for _ in 0..5 {
        let rows = entries(root).await?;
        let Some(at) = rows.iter().position(|(s, _)| s == sha) else {
            return Ok(());
        };
        let out = line(root, &["stash", "drop", &format!("stash@{{{at}}}")]).await?;
        // "Dropped stash@{0} (<commit>)"
        let gone = out.rsplit_once('(').map(|(_, r)| r.trim_end_matches(')'));
        match gone {
            Some(gone) if gone != sha => {
                let message = line(root, &["log", "-1", "--format=%s", gone]).await?;
                line(root, &["stash", "store", "-m", &message, gone]).await?;
            }
            _ => return Ok(()),
        }
    }
    Err("other sessions keep changing the stash".to_owned())
}
