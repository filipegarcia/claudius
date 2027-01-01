//! `GIT_OPTIONAL_LOCKS` on the git calls the D07 / D08 / D09 goldens log
//! (CC 2.1.314). Their git wrappers append `env GIT_OPTIONAL_LOCKS=<value>`
//! (`unset` when it isn't) to each call: `lib/server/git.ts` sets it on every
//! `git()` run and `diffNoIndex`, and its `execFileP` probes pass no `env`;
//! nor do the other modules' own git runs (`pr-status.ts`' branch read; the
//! pr-status route's `getBaseDivergence`, CC 2.1.348, is `git.ts`, so its
//! own branch read has it).

/// A list of logged calls without `git --version`, to compare two lists by:
/// the TS asks it before each status, Rust only without a repository (GP41).
#[allow(dead_code)] // each replay uses some
pub fn without_version(calls: &serde_json::Value) -> serde_json::Value {
    let mut calls = calls.clone();
    if let Some(list) = calls.as_array_mut() {
        list.retain(|c| {
            let mut args = c.as_array().into_iter().flatten();
            !args.any(|a| a == "--version")
        });
    }
    calls
}

/// The entry a `git()` / `diffNoIndex` run logs.
pub const SET: &str = "env GIT_OPTIONAL_LOCKS=0";
/// The entry a probe logs.
pub const UNSET: &str = "env GIT_OPTIONAL_LOCKS=unset";

/// The options of the commands that read, and of the question for the
/// filters of a repository.
pub const READING: &[&str] = &[
    "--no-ext-diff",
    "-z",
    "--show-scope",
    "--includes",
    "--get-regexp",
];

/// `pr-status.ts`' `currentBranch`: its own `execFileP`, so no env, where
/// `gitRemote`'s run of the same argv (the push fallback) has it.
pub const PR_STATUS_BRANCH: &[&str] = &["rev-parse", "--abbrev-ref", "HEAD"];

fn is(argv: &[String], want: &[&str]) -> bool {
    argv.len() == want.len() && argv.iter().zip(want).all(|(a, w)| a == w)
}

/// `isGitInstalled`, `getRepoRoot`, `getOriginRemoteUrl` and `refExists`:
/// `execFileP` without an `env`.
pub fn is_probe(argv: &[String]) -> bool {
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    matches!(
        argv.as_slice(),
        ["--version"]
            | ["rev-parse", "--show-toplevel"]
            | ["config", "--get", "remote.origin.url"]
            | ["show-ref", "--verify", "--quiet", _]
    )
}

/// Who ran a call, as far as the replay knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // each replay uses some
pub enum Caller {
    /// Only `lib/server/git.ts` (a D07 / D08 request, a D09 git route).
    GitTs,
    /// A D09 `pr-status` request's `getPrStatus` calls: its branch read has
    /// no env. (Its `getBaseDivergence` calls are [`Caller::GitTs`].)
    PrStatus,
    /// A `par` step mixing routes: the branch read may be either.
    Mixed,
}

/// A logged call's argv (verb first) without its env entry, which must be
/// [`UNSET`] for a probe (and for `caller`'s own runs) and [`SET`] for
/// everything else.
pub fn checked_argv(argv_and_env: &[String], caller: Caller) -> &[String] {
    let (env, argv) = argv_and_env
        .split_last()
        .unwrap_or_else(|| panic!("a call with no env entry: {argv_and_env:?}"));
    let branch_read = is(argv, PR_STATUS_BRANCH);
    let no_env = is_probe(argv)
        || (branch_read && caller == Caller::PrStatus)
        // a mixed step's branch read may be either module's run
        || (branch_read && caller == Caller::Mixed && env == UNSET);
    let want = if no_env { UNSET } else { SET };
    assert_eq!(env, want, "GIT_OPTIONAL_LOCKS on git {argv:?} ({caller:?})");
    argv
}

/// How many of `calls` (each argv + env, with its caller) ran with the
/// variable set, and how many without; each call is checked.
pub fn tally<'a>(calls: impl IntoIterator<Item = (&'a [String], Caller)>) -> (usize, usize) {
    let (mut set, mut unset) = (0, 0);
    for (call, caller) in calls {
        checked_argv(call, caller);
        if call.last().is_some_and(|e| e == SET) {
            set += 1;
        } else {
            unset += 1;
        }
    }
    (set, unset)
}
