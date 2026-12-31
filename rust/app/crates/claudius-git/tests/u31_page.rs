//! U31's `GitPage` steps without GPUI: the `/git/file` route's page
//! (`app/[workspaceId]/git/file/page.tsx` → `GitFileWindow`) when its
//! `?path=` is missing, unknown or changes on the same workspace, and the
//! status poll it runs only while it has a path (`useGitStatus(path ? wsId
//! : null)`).

use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::page::{GitPage, Out, Reply, Req, Scope};
use claudius_git::poll::StatusPoll;
use claudius_git::types::{GitFileChange, GitStatusPayload};

const WINDOW: &str = "components/git/GitFileWindow.tsx";
const HOOK: &str = "lib/client/useGitStatus.ts";

fn scope() -> Scope {
    Scope {
        id: "wks_1".into(),
        name: "demo".into(),
        root_path: "/tmp/demo".into(),
        commit_prefix: None,
    }
}

fn status(files: Vec<GitFileChange>) -> GitStatusPayload {
    GitStatusPayload {
        is_repo: true,
        repo_root: Some("/tmp/demo".into()),
        branch: Some("main".into()),
        head: Some("abc1234".into()),
        ahead: Some(0.),
        behind: Some(0.),
        operation: None,
        more: Default::default(),
        files,
    }
}

fn files() -> Vec<GitFileChange> {
    vec![
        GitFileChange::new("a.ts", "M", "M"),
        GitFileChange::new("b.ts", " ", "M"),
        GitFileChange::untracked("c.txt"),
    ]
}

fn sends(outs: &[Out]) -> Vec<(u64, Req)> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Send(t, r) => Some((*t, r.clone())),
            _ => None,
        })
        .collect()
}

fn reqs(outs: &[Out]) -> Vec<Req> {
    sends(outs).into_iter().map(|(_, r)| r).collect()
}

fn status_ticket(outs: &[Out]) -> u64 {
    let found: Vec<u64> = sends(outs)
        .into_iter()
        .filter(|(_, r)| *r == Req::Status)
        .map(|(t, _)| t)
        .collect();
    assert_eq!(found.len(), 1, "one status request in {outs:?}");
    found[0]
}

fn arm(outs: &[Out]) -> Option<u64> {
    outs.iter().find_map(|o| match o {
        Out::Arm { timer, .. } => Some(*timer),
        _ => None,
    })
}

/// The file page for `path`, its first status answered with `files()`.
fn loaded(path: &str, mode: Option<DiffMode>) -> (GitPage, Vec<Out>) {
    let (mut w, outs) = GitPage::new_window(scope(), path, mode);
    let t = status_ticket(&outs);
    let outs = w.reply(t, Reply::Status(Ok(status(files())), 5.));
    (w, outs)
}

#[test]
fn a_missing_path_polls_nothing() {
    // {WINDOW}:35 `useGitStatus(path ? wsId : null)`: no fetch at all.
    let (mut w, outs) = GitPage::new_window(scope(), "", Some(DiffMode::Staged));
    assert!(outs.is_empty(), "{WINDOW}: no status for no path: {outs:?}");
    assert!(w.window_data().is_none());
    assert!(w.window_target().is_none());
    // The window coming back doesn't start one either (no listener).
    assert!(w.became_visible().is_empty());
    // Refresh: `setLoading(true)` then `runRef.current?.(true)` with no
    // poller ({HOOK}:131): the spinner, and nothing sent.
    assert!(w.refresh().is_empty());
    assert!(w.status_loading, "{HOOK}: refresh sets loading");
}

#[test]
fn an_unknown_path_shows_no_file() {
    let (w, _) = loaded("nope.md", None);
    assert!(w.is_repo());
    assert!(w.window_target().is_none(), "{WINDOW}:41 `file` undefined");
    assert!(w.selected.is_none());
    assert!(w.window_data().is_some(), "the header still has the status");
}

#[test]
fn the_url_mode_is_kept_when_it_applies_else_the_files_group() {
    // {WINDOW}:43: the preferred mode if `modeApplies`, else `defaultDiffMode`.
    let (w, outs) = loaded("a.ts", Some(DiffMode::Staged));
    assert_eq!(
        w.selected,
        Some(DiffSelection::new("a.ts", DiffMode::Staged))
    );
    assert!(reqs(&outs).contains(&Req::Diff {
        path: "a.ts".into(),
        mode: DiffMode::Staged
    }));
    let (w, _) = loaded("a.ts", None);
    assert_eq!(
        w.selected.as_ref().map(|s| s.mode),
        Some(DiffMode::Staged),
        "no ?mode=: the natural group (Staged first)"
    );
    let (w, _) = loaded("b.ts", Some(DiffMode::Untracked));
    assert_eq!(
        w.selected.as_ref().map(|s| s.mode),
        Some(DiffMode::Worktree)
    );
    let (w, _) = loaded("c.txt", Some(DiffMode::Worktree));
    assert_eq!(
        w.selected.as_ref().map(|s| s.mode),
        Some(DiffMode::Untracked)
    );
}

#[test]
fn the_mode_toggle_sets_the_preferred_mode() {
    // `onModeChange={setPreferredMode}`.
    let (mut w, _) = loaded("a.ts", Some(DiffMode::Staged));
    let outs = w.set_diff_mode(DiffMode::Worktree);
    assert_eq!(
        w.selected,
        Some(DiffSelection::new("a.ts", DiffMode::Worktree))
    );
    assert!(reqs(&outs).contains(&Req::Diff {
        path: "a.ts".into(),
        mode: DiffMode::Worktree
    }));
    // Once the file has no unstaged side, the natural group again; the
    // pick stays, so it comes back when the side does.
    let t = status_ticket(&w.refresh());
    w.reply(
        t,
        Reply::Status(Ok(status(vec![GitFileChange::new("a.ts", "M", " ")])), 5.),
    );
    assert_eq!(w.selected.as_ref().map(|s| s.mode), Some(DiffMode::Staged));
    let t = status_ticket(&w.refresh());
    w.reply(t, Reply::Status(Ok(status(files())), 5.));
    assert_eq!(
        w.selected.as_ref().map(|s| s.mode),
        Some(DiffMode::Worktree)
    );
}

#[test]
fn another_path_on_the_same_workspace_keeps_the_page() {
    // Next keeps the page across a search-param change: the loaded status
    // shows the new file at once, nothing is re-polled, and the preferred
    // mode stays (`useState(initialMode)`).
    let (mut w, _) = loaded("a.ts", Some(DiffMode::Worktree));
    let outs = w.set_window_path("b.ts");
    assert!(!reqs(&outs).contains(&Req::Status), "{outs:?}");
    assert_eq!(
        w.selected,
        Some(DiffSelection::new("b.ts", DiffMode::Worktree))
    );
    assert!(reqs(&outs).contains(&Req::Diff {
        path: "b.ts".into(),
        mode: DiffMode::Worktree
    }));
    // Back to `a.ts`: still the Worktree pick (a new `?mode=` is ignored).
    w.set_window_path("a.ts");
    assert_eq!(
        w.selected,
        Some(DiffSelection::new("a.ts", DiffMode::Worktree))
    );
    // The same path is no step.
    assert!(w.set_window_path("a.ts").is_empty());
    // An unknown one: nothing to show.
    w.set_window_path("gone.md");
    assert!(w.selected.is_none());
    assert!(w.window_target().is_none());
}

#[test]
fn losing_the_path_stops_the_poll_and_a_new_one_restarts_it() {
    let (mut w, outs) = loaded("a.ts", None);
    let timer = arm(&outs).expect("the next tick is armed");
    // No path: the effect's cleanup. The armed tick and an answer in
    // flight are dropped; no status shows.
    let outs = w.set_window_path("");
    assert!(reqs(&outs).is_empty(), "{outs:?}");
    assert!(w.selected.is_none());
    assert!(w.window_data().is_none(), "{HOOK}:139 data is null");
    assert!(
        w.timer_fired(timer, true).is_empty(),
        "the tick was cleared"
    );
    assert!(w.became_visible().is_empty());
    assert!(w.refresh().is_empty());
    // A path again: the effect runs, `run(false)`: a status request, and
    // the loaded status (kept, as `stored` is) shows the file at once.
    let outs = w.set_window_path("b.ts");
    let t = status_ticket(&outs);
    assert_eq!(w.selected.as_ref().map(|s| s.path.as_str()), Some("b.ts"));
    assert!(w.window_data().is_some());
    // Its answer counts, and arms the next tick.
    let outs = w.reply(t, Reply::Status(Ok(status(files())), 5.));
    assert!(arm(&outs).is_some());
    assert!(!w.status_loading);
}

#[test]
fn an_answer_from_before_the_path_was_lost_is_dropped() {
    let (mut w, _) = loaded("a.ts", None);
    let stale = status_ticket(&w.refresh());
    w.set_window_path("");
    let outs = w.set_window_path("b.ts");
    let fresh = status_ticket(&outs);
    // The old request answers late with an empty repo: ignored.
    let outs = w.reply(stale, Reply::Status(Ok(status(Vec::new())), 5.));
    assert!(arm(&outs).is_none());
    assert_eq!(w.selected.as_ref().map(|s| s.path.as_str()), Some("b.ts"));
    w.reply(fresh, Reply::Status(Ok(status(Vec::new())), 5.));
    assert!(w.selected.is_none(), "the current answer counts");
}

#[test]
fn a_path_after_none_starts_the_poll() {
    let (mut w, outs) = GitPage::new_window(scope(), "", None);
    assert!(outs.is_empty());
    let outs = w.set_window_path("a.ts");
    let t = status_ticket(&outs);
    assert!(w.window_target().is_none(), "nothing loaded yet");
    w.reply(t, Reply::Status(Ok(status(files())), 5.));
    assert_eq!(w.selected.as_ref().map(|s| s.path.as_str()), Some("a.ts"));
}

#[test]
fn the_git_page_has_no_path_to_set() {
    let (mut p, _) = GitPage::new(scope());
    assert!(p.set_window_path("a.ts").is_empty());
    assert!(p.window.is_none());
    // And its refresh always polls.
    assert_eq!(reqs(&p.refresh()), [Req::Status]);
}

#[test]
fn a_stopped_poll_restarts_with_new_ids() {
    let mut poll = StatusPoll::new(4000.);
    let first = poll.run(false).unwrap();
    poll.stop();
    assert!(!poll.is_current(first));
    assert_eq!(poll.in_flight(), None);
    assert_eq!(poll.armed(), None);
    let second = poll.run(false).unwrap();
    assert!(second > first, "the ids go on");
    assert!(poll.is_current(second));
    let (timer, _) = poll.settled(second, 5.).unwrap();
    poll.stop();
    assert_eq!(poll.tick(timer, true), None);
    // Unlike `dispose`, a stopped poll runs again.
    assert!(poll.run(false).is_some());
}
