//! What git is given of this process's environment when it lists the
//! worktrees. One test: it changes the process's own environment.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use claudius_core::worktrees::list_worktrees;

#[test]
fn git_lists_worktrees_without_the_account_variables() {
    let tmp = tempfile::tempdir().unwrap();
    let git = tmp.path().join("git");
    // Each name's value, or `-` without one.
    let names = ["ANTHROPIC_T", "AWS_T", "CLAUDE_T", "OTEL_T", "KEPT_T"];
    let values: String = names.iter().map(|n| format!("${{{n}--}}")).collect();
    std::fs::write(&git, format!("#!/bin/sh\necho \"worktree /{values}\"\n")).unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: no other thread runs yet.
    unsafe {
        std::env::set_var("PATH", tmp.path());
        names.iter().for_each(|n| std::env::set_var(n, "x"));
    }
    let run = tokio::runtime::Runtime::new().unwrap();
    let list = run.block_on(list_worktrees(&tmp.path().display().to_string()));
    assert_eq!(list[0]["path"], "/----x");
}
