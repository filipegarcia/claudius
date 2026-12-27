//! `lib/server/transcript-dir-check.ts` (CC 2.1.354 parity): "Fixed the late
//! or missing warning when a broken link or a file in ~/.claude/projects
//! stops a conversation from being saved: it now shows at the first failed
//! save and names the folder."
//!
//! The SDK's only save-failure frame (`system/session_writes_lost`) covers a
//! full disk, arrives as the CLI exits and names no path, so a broken link or
//! a file where the project's transcript folder should be gave no warning.
//! [`find_transcript_dir_problem`] runs at session start and finds those
//! causes before the first save fails.

use std::path::Path;

/// Why the transcript folder can't be written (`TranscriptDirProblem.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    /// `"dangling_link"`: a symlink whose target is gone.
    DanglingLink,
    /// `"not_a_directory"`: a file, or a link to one.
    NotADirectory,
}

/// `TranscriptDirProblem`: the first entry on the chain that would make the
/// write fail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptDirProblem {
    pub path: String,
    pub kind: ProblemKind,
}

/// `dirname` on a normalized `/`-separated path (`projectRoot` resolves
/// it), as Node's `path.dirname` reads one: `/a/b` → `/a`, `/a` → `/`,
/// `/` → `/`. Trailing slashes are ignored.
fn dirname(p: &str) -> &str {
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() {
        return if p.starts_with('/') { "/" } else { "." };
    }
    match trimmed.rfind('/') {
        Some(0) => "/",
        Some(i) => &trimmed[..i],
        None => ".",
    }
}

/// `findTranscriptDirProblem(projectDir, stopAt)`: walks from `stop_at`
/// (`~/.claude`) down to `project_dir` (`projectRoot(cwd)`). A missing entry
/// is fine (the engine creates it on first write, and everything below it is
/// missing too), as is a symlink to a directory (a per-profile mirror of
/// `projects/`). Returns the first entry that would make the write fail.
pub fn find_transcript_dir_problem(
    project_dir: &str,
    stop_at: &str,
) -> Option<TranscriptDirProblem> {
    let mut chain: Vec<&str> = Vec::new();
    let mut p = project_dir;
    loop {
        chain.insert(0, p);
        if p == stop_at || dirname(p) == p {
            break;
        }
        p = dirname(p);
    }
    for path in chain {
        // `lstat`; a missing entry (or any lstat failure) ends the walk.
        let Ok(st) = std::fs::symlink_metadata(Path::new(path)) else {
            return None;
        };
        let kind = if st.file_type().is_symlink() {
            match std::fs::metadata(Path::new(path)) {
                Ok(target) if target.is_dir() => continue,
                Ok(_) => ProblemKind::NotADirectory,
                Err(_) => ProblemKind::DanglingLink,
            }
        } else if st.is_dir() {
            continue;
        } else {
            ProblemKind::NotADirectory
        };
        return Some(TranscriptDirProblem {
            path: path.to_owned(),
            kind,
        });
    }
    None
}

/// `transcriptDirProblemNotice(p)`: the warning line, naming the folder.
pub fn transcript_dir_problem_notice(p: &TranscriptDirProblem) -> String {
    let why = match p.kind {
        ProblemKind::DanglingLink => "is a broken link",
        ProblemKind::NotADirectory => "is a file, not a folder",
    };
    format!(
        "This conversation can't be saved: {} {why}. Fix or remove it, or resuming this session later will miss the conversation.",
        p.path
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    /// `tests/unit/cc-parity-2.1.354-transcript-dir.test.ts`'s layout: a
    /// temp root holding `.claude/projects/-Users-me-app`.
    struct Layout {
        _tmp: tempfile::TempDir,
        root: String,
        claude: String,
        projects: String,
        project: String,
    }

    fn layout() -> Layout {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_string_lossy().into_owned();
        let claude = format!("{root}/.claude");
        let projects = format!("{claude}/projects");
        let project = format!("{projects}/-Users-me-app");
        Layout {
            _tmp: tmp,
            root,
            claude,
            projects,
            project,
        }
    }

    #[test]
    fn dirname_follows_node() {
        assert_eq!(dirname("/a/b"), "/a");
        assert_eq!(dirname("/a/b/"), "/a");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("/"), "/");
        assert_eq!(dirname("a"), ".");
    }

    #[test]
    fn missing_folders_are_fine() {
        let l = layout();
        assert_eq!(find_transcript_dir_problem(&l.project, &l.claude), None);
        fs::create_dir_all(&l.projects).unwrap();
        assert_eq!(find_transcript_dir_problem(&l.project, &l.claude), None);
    }

    #[test]
    fn healthy_folder_and_a_link_to_a_folder_are_fine() {
        let l = layout();
        fs::create_dir_all(&l.project).unwrap();
        assert_eq!(find_transcript_dir_problem(&l.project, &l.claude), None);
        fs::remove_dir_all(&l.project).unwrap();
        let real = format!("{}/elsewhere", l.root);
        fs::create_dir(&real).unwrap();
        symlink(&real, &l.project).unwrap();
        assert_eq!(find_transcript_dir_problem(&l.project, &l.claude), None);
    }

    #[test]
    fn a_broken_link_is_named() {
        let l = layout();
        fs::create_dir_all(&l.projects).unwrap();
        symlink(format!("{}/gone", l.root), &l.project).unwrap();
        assert_eq!(
            find_transcript_dir_problem(&l.project, &l.claude),
            Some(TranscriptDirProblem {
                path: l.project.clone(),
                kind: ProblemKind::DanglingLink
            })
        );
    }

    #[test]
    fn a_file_where_projects_should_be_is_named() {
        let l = layout();
        fs::create_dir_all(&l.claude).unwrap();
        fs::write(&l.projects, "oops").unwrap();
        let p = find_transcript_dir_problem(&l.project, &l.claude).unwrap();
        assert_eq!(
            p,
            TranscriptDirProblem {
                path: l.projects.clone(),
                kind: ProblemKind::NotADirectory
            }
        );
        assert!(
            transcript_dir_problem_notice(&p)
                .contains(&format!("{} is a file, not a folder", l.projects))
        );
    }

    #[test]
    fn a_link_to_a_file_is_not_a_folder() {
        let l = layout();
        fs::create_dir_all(&l.projects).unwrap();
        let f = format!("{}/file", l.root);
        fs::write(&f, "x").unwrap();
        symlink(&f, &l.project).unwrap();
        assert_eq!(
            find_transcript_dir_problem(&l.project, &l.claude),
            Some(TranscriptDirProblem {
                path: l.project.clone(),
                kind: ProblemKind::NotADirectory
            })
        );
    }

    #[test]
    fn notice_text_matches_the_ts() {
        let p = TranscriptDirProblem {
            path: "/h/.claude/projects/-x".into(),
            kind: ProblemKind::DanglingLink,
        };
        assert_eq!(
            transcript_dir_problem_notice(&p),
            "This conversation can't be saved: /h/.claude/projects/-x is a broken link. Fix or remove it, or resuming this session later will miss the conversation."
        );
    }
}
